//! Decoding audio files (WAV, FLAC, OGG Vorbis, MP3, AIFF) with symphonia, a pure-Rust
//! decoder. [`load`] decodes a whole file into a [`Sound`] (for effects); [`crate::Stream`]
//! decodes a long file a little at a time on a worker thread (for music).
//!
//! Malformed input is an error, never a panic: corrupt packets are skipped, and a panic deep
//! in a decoder is caught and reported.

use std::fmt;
use std::fs::File;
use std::io::Cursor;
use std::path::{Path, PathBuf};

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{CODEC_TYPE_NULL, Decoder, DecoderOptions};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::sound::Sound;

/// Why a file couldn't be decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeError {
    /// The file, if it came from one.
    pub path: Option<PathBuf>,
    /// What went wrong.
    pub msg: String,
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.path {
            Some(p) => write!(f, "{}: {}", p.display(), self.msg),
            None => f.write_str(&self.msg),
        }
    }
}

impl std::error::Error for DecodeError {}

/// An open file being decoded packet by packet into interleaved mono or stereo `f32`.
pub(crate) struct FileDecoder {
    format: Box<dyn FormatReader>,
    decoder: Box<dyn Decoder>,
    track_id: u32,
    /// Sample rate.
    pub rate: u32,
    /// 1 or 2 (more channels are folded to stereo).
    pub channels: usize,
    source_channels: usize,
    buf: Option<SampleBuffer<f32>>,
    /// Frames still to drop after a seek that landed early.
    skip: u64,
}

fn sym_err(e: SymError) -> String {
    match e {
        SymError::Unsupported(what) => format!("unsupported: {what}"),
        SymError::DecodeError(what) => format!("malformed: {what}"),
        SymError::IoError(e) => format!("read error: {e}"),
        other => other.to_string(),
    }
}

/// Run `f`, turning a panic into an error.
fn guarded<T>(f: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f))
        .unwrap_or_else(|_| Err("the decoder failed on malformed data".into()))
}

impl FileDecoder {
    /// Open `source`; `ext` (like "ogg") helps pick the format.
    pub(crate) fn open(
        source: Box<dyn MediaSource>,
        ext: Option<&str>,
    ) -> Result<FileDecoder, String> {
        guarded(|| {
            let mss = MediaSourceStream::new(source, Default::default());
            let mut hint = Hint::new();
            if let Some(e) = ext {
                hint.with_extension(e);
            }
            let probed = symphonia::default::get_probe()
                .format(
                    &hint,
                    mss,
                    &FormatOptions::default(),
                    &MetadataOptions::default(),
                )
                .map_err(sym_err)?;
            let format = probed.format;
            let track = format
                .tracks()
                .iter()
                .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
                .ok_or("no audio track")?;
            let rate = track
                .codec_params
                .sample_rate
                .filter(|r| *r > 0)
                .ok_or("unknown sample rate")?;
            let source_channels = track.codec_params.channels.map_or(0, |c| c.count());
            let decoder = symphonia::default::get_codecs()
                .make(&track.codec_params, &DecoderOptions::default())
                .map_err(sym_err)?;
            let track_id = track.id;
            Ok(FileDecoder {
                format,
                decoder,
                track_id,
                rate,
                channels: if source_channels == 1 { 1 } else { 2 },
                source_channels,
                buf: None,
                skip: 0,
            })
        })
    }

    /// Open a file.
    pub(crate) fn open_path(path: &Path) -> Result<FileDecoder, String> {
        let file = File::open(path).map_err(|e| e.to_string())?;
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(str::to_lowercase);
        FileDecoder::open(Box::new(file), ext.as_deref())
    }

    /// Decode the next packet, appending its frames to `out` (interleaved, `channels` wide).
    /// `Ok(false)` at the end.
    pub(crate) fn next(&mut self, out: &mut Vec<f32>) -> Result<bool, String> {
        guarded(|| {
            loop {
                let packet = match self.format.next_packet() {
                    Ok(p) => p,
                    Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                        return Ok(false);
                    }
                    Err(SymError::ResetRequired) => {
                        self.decoder.reset();
                        continue;
                    }
                    Err(e) => return Err(sym_err(e)),
                };
                if packet.track_id() != self.track_id {
                    continue;
                }
                let decoded = match self.decoder.decode(&packet) {
                    Ok(d) => d,
                    // a damaged packet: skip it, keep going
                    Err(SymError::DecodeError(_)) => continue,
                    Err(e) => return Err(sym_err(e)),
                };
                let spec = *decoded.spec();
                let frames = decoded.frames();
                if frames == 0 {
                    continue;
                }
                let buf = match &mut self.buf {
                    Some(b) if b.capacity() >= decoded.capacity() * spec.channels.count() => b,
                    _ => self
                        .buf
                        .insert(SampleBuffer::new(decoded.capacity() as u64, spec)),
                };
                buf.copy_interleaved_ref(decoded);
                let ch = spec.channels.count().max(1);
                let samples = buf.samples();
                let mut start = 0usize;
                if self.skip > 0 {
                    let drop = (self.skip as usize).min(frames);
                    self.skip -= drop as u64;
                    start = drop;
                }
                for f in start..frames {
                    let frame = &samples[f * ch..f * ch + ch];
                    let clean = |v: f32| {
                        if v.is_finite() {
                            v.clamp(-1.0, 1.0)
                        } else {
                            0.0
                        }
                    };
                    if self.channels == 1 {
                        out.push(clean(frame[0]));
                    } else if ch == 1 {
                        out.push(clean(frame[0]));
                        out.push(clean(frame[0]));
                    } else {
                        out.push(clean(frame[0]));
                        out.push(clean(frame[1]));
                    }
                }
                if self.source_channels == 0 {
                    self.source_channels = ch;
                }
                return Ok(true);
            }
        })
    }

    /// Go back to `frame` (for looping).
    pub(crate) fn seek(&mut self, frame: u64) -> Result<(), String> {
        guarded(|| {
            let to = self
                .format
                .seek(
                    SeekMode::Accurate,
                    SeekTo::TimeStamp {
                        ts: frame,
                        track_id: self.track_id,
                    },
                )
                .map_err(sym_err)?;
            self.decoder.reset();
            self.skip = to.required_ts.saturating_sub(to.actual_ts);
            Ok(())
        })
    }
}

fn decode_all(mut d: FileDecoder) -> Result<Sound, String> {
    let mut out = Vec::new();
    while d.next(&mut out)? {}
    if out.is_empty() {
        return Err("no audio in the file".into());
    }
    Ok(if d.channels == 1 {
        Sound::mono(out, d.rate)
    } else {
        Sound::stereo(out, d.rate)
    })
}

/// Decode a whole file into a [`Sound`] at the file's own sample rate.
pub fn load(path: impl AsRef<Path>) -> Result<Sound, DecodeError> {
    let path = path.as_ref();
    FileDecoder::open_path(path)
        .and_then(decode_all)
        .map_err(|msg| DecodeError {
            path: Some(path.to_path_buf()),
            msg,
        })
}

/// Decode a whole file and resample it to `rate` (the mixer's rate: see `Audio::rate`).
pub fn load_at(path: impl AsRef<Path>, rate: u32) -> Result<Sound, DecodeError> {
    load(path).map(|s| s.resampled(rate))
}

/// Decode audio held in memory; `ext` (like "flac") helps pick the format.
pub fn decode(bytes: Vec<u8>, ext: Option<&str>) -> Result<Sound, DecodeError> {
    FileDecoder::open(Box::new(Cursor::new(bytes)), ext)
        .and_then(decode_all)
        .map_err(|msg| DecodeError { path: None, msg })
}
