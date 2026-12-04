//! Streams: long audio (music) played while it's decoded, a little ahead, on a worker thread,
//! so memory stays small and the audio thread never touches a file.
//!
//! A [`Stream`] is a handle; play it with `Audio::play_stream`. Frames flow through a
//! lock-free ring (interleaved stereo at the mixer's rate). If the worker falls behind, the
//! voice plays silence for the missing frames (an underrun, counted) rather than garbage.

use std::fmt;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use rtrb::{Consumer, Producer, RingBuffer};

/// What a stream's producer and the mixer share.
pub(crate) struct Shared {
    /// The audio thread's end, taken once when the stream starts playing.
    pub(crate) reader: Mutex<Option<Consumer<f32>>>,
    /// No more frames will come.
    pub(crate) finished: AtomicBool,
    /// Frames written and read (stereo frames).
    pub(crate) written: AtomicU64,
    pub(crate) read: AtomicU64,
    /// Frames the mixer wanted but weren't there.
    pub(crate) underruns: AtomicU64,
    /// Ask the worker to stop.
    pub(crate) stop: AtomicBool,
    pub(crate) error: Mutex<Option<String>>,
    pub(crate) rate: u32,
}

/// A stream of stereo audio at a fixed rate. Cheap to clone (a handle); play it once.
#[derive(Clone)]
pub struct Stream {
    pub(crate) shared: Arc<Shared>,
    name: &'static str,
}

impl fmt::Debug for Stream {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Stream")
            .field("name", &self.name)
            .field("buffered", &self.buffered())
            .field("finished", &self.shared.finished.load(Ordering::Relaxed))
            .finish()
    }
}

impl PartialEq for Stream {
    fn eq(&self, other: &Stream) -> bool {
        Arc::ptr_eq(&self.shared, &other.shared)
    }
}

/// The writing end of a [`Stream::manual`] stream.
pub struct Feeder {
    writer: Producer<f32>,
    shared: Arc<Shared>,
}

impl fmt::Debug for Feeder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Feeder")
            .field("free", &self.free())
            .finish()
    }
}

impl Feeder {
    /// Room for this many more stereo frames.
    pub fn free(&self) -> usize {
        self.writer.slots() / 2
    }

    /// Push interleaved stereo frames; returns how many frames fit.
    pub fn push(&mut self, stereo: &[f32]) -> usize {
        let frames = (stereo.len() / 2).min(self.free());
        if frames == 0 {
            return 0;
        }
        if let Ok(chunk) = self.writer.write_chunk_uninit(frames * 2) {
            chunk.fill_from_iter(stereo[..frames * 2].iter().copied());
        }
        self.shared
            .written
            .fetch_add(frames as u64, Ordering::Release);
        frames
    }

    /// No more frames: the voice ends once it has played what's buffered.
    pub fn finish(self) {
        self.shared.finished.store(true, Ordering::Release);
    }

    /// The mixer stopped playing this stream (its voice ended or was stopped).
    pub fn abandoned(&self) -> bool {
        self.writer.is_abandoned()
    }
}

impl Drop for Feeder {
    fn drop(&mut self) {
        self.shared.finished.store(true, Ordering::Release);
    }
}

fn shared(rate: u32, frames: usize) -> (Arc<Shared>, Producer<f32>) {
    let (p, c) = RingBuffer::new(frames.max(64) * 2);
    (
        Arc::new(Shared {
            reader: Mutex::new(Some(c)),
            finished: AtomicBool::new(false),
            written: AtomicU64::new(0),
            read: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
            stop: AtomicBool::new(false),
            error: Mutex::new(None),
            rate,
        }),
        p,
    )
}

impl Stream {
    /// A stream you feed yourself (generated audio, network audio): stereo at `rate`, with
    /// room for `buffer_frames` frames ahead.
    pub fn manual(rate: u32, buffer_frames: usize) -> (Stream, Feeder) {
        let (shared, writer) = shared(rate, buffer_frames);
        (
            Stream {
                shared: shared.clone(),
                name: "",
            },
            Feeder { writer, shared },
        )
    }

    /// This stream with a name (for logs).
    pub fn named(mut self, name: &'static str) -> Stream {
        self.name = name;
        self
    }

    /// Its name.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The rate its frames are at (the mixer must run at it).
    pub fn rate(&self) -> u32 {
        self.shared.rate
    }

    /// Frames decoded but not yet played.
    pub fn buffered(&self) -> u64 {
        self.shared
            .written
            .load(Ordering::Acquire)
            .saturating_sub(self.shared.read.load(Ordering::Acquire))
    }

    /// Frames played so far.
    pub fn played(&self) -> u64 {
        self.shared.read.load(Ordering::Acquire)
    }

    /// Frames the mixer needed that weren't ready yet (played as silence).
    pub fn underruns(&self) -> u64 {
        self.shared.underruns.load(Ordering::Acquire)
    }

    /// Whether the producer is done (and nothing more will arrive).
    pub fn finished(&self) -> bool {
        self.shared.finished.load(Ordering::Acquire)
    }

    /// The worker's error, if decoding failed part-way.
    pub fn error(&self) -> Option<String> {
        self.shared.error.lock().ok().and_then(|e| e.clone())
    }

    /// Wait until `frames` are buffered or the stream finished (for a clean start, or tests).
    pub fn wait_buffered(&self, frames: u64, timeout: Duration) -> bool {
        let until = Instant::now() + timeout;
        while self.buffered() < frames && !self.finished() {
            if Instant::now() >= until {
                return false;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        true
    }
}

#[cfg(feature = "decode")]
mod file {
    use super::*;
    use crate::decode::{DecodeError, FileDecoder};
    use std::path::Path;

    /// Turns frames at one rate into frames at another as they arrive (cubic Hermite).
    struct Resampler {
        step: f64,
        pos: f64,
        input: Vec<[f32; 2]>,
    }

    impl Resampler {
        fn new(from: u32, to: u32) -> Resampler {
            Resampler {
                step: f64::from(from) / f64::from(to),
                pos: 1.0,
                // one frame of history before the first real frame
                input: vec![[0.0; 2]],
            }
        }

        fn identity(&self) -> bool {
            self.step == 1.0
        }

        fn push(&mut self, stereo: &[f32], out: &mut Vec<f32>) {
            self.input
                .extend(stereo.chunks_exact(2).map(|f| [f[0], f[1]]));
            // need samples at i-1, i, i+1, i+2
            while self.pos + 2.0 < self.input.len() as f64 {
                let i = self.pos.floor() as usize;
                let t = (self.pos - i as f64) as f32;
                for c in 0..2 {
                    let (y0, y1, y2, y3) = (
                        self.input[i - 1][c],
                        self.input[i][c],
                        self.input[i + 1][c],
                        self.input[i + 2][c],
                    );
                    let a = -0.5 * y0 + 1.5 * y1 - 1.5 * y2 + 0.5 * y3;
                    let b = y0 - 2.5 * y1 + 2.0 * y2 - 0.5 * y3;
                    let cc = -0.5 * y0 + 0.5 * y2;
                    out.push(((a * t + b) * t + cc) * t + y1);
                }
                self.pos += self.step;
            }
            // drop what's no longer needed, keeping one frame of history
            let keep_from = (self.pos.floor() as usize).saturating_sub(1);
            if keep_from > 0 {
                self.input.drain(..keep_from);
                self.pos -= keep_from as f64;
            }
        }
    }

    impl Stream {
        /// Stream a file at the mixer's `rate`, decoding about `ahead` seconds ahead on a
        /// worker thread. `loop_from`: when it ends, continue from this many seconds in
        /// (`Some(0.0)` loops the whole file); `None` plays it once. The file is opened (and
        /// checked) now, so a missing or unreadable file is an error here, not silence later.
        pub fn file(
            path: impl AsRef<Path>,
            rate: u32,
            loop_from: Option<f32>,
            ahead: f32,
        ) -> Result<Stream, DecodeError> {
            let path = path.as_ref();
            let err = |msg| DecodeError {
                path: Some(path.to_path_buf()),
                msg,
            };
            let decoder = FileDecoder::open_path(path).map_err(err)?;
            let frames = (ahead.clamp(0.05, 30.0) * rate as f32) as usize;
            let (shared, writer) = shared(rate, frames);
            let worker_shared = shared.clone();
            let name = path.display().to_string();
            std::thread::Builder::new()
                .name(format!("termarc-audio stream {name}"))
                .spawn(move || worker(decoder, writer, worker_shared, rate, loop_from))
                .map_err(|e| DecodeError {
                    path: Some(path.to_path_buf()),
                    msg: format!("worker thread: {e}"),
                })?;
            Ok(Stream { shared, name: "" })
        }
    }

    fn worker(
        mut d: FileDecoder,
        mut writer: Producer<f32>,
        shared: Arc<Shared>,
        rate: u32,
        loop_from: Option<f32>,
    ) {
        let mut rs = Resampler::new(d.rate, rate);
        let mut raw = Vec::new();
        let mut out = Vec::new();
        let mut at = 0usize;
        let mut decoded_any = false;
        let fail = |msg: String| {
            if let Ok(mut e) = shared.error.lock() {
                *e = Some(msg);
            }
            shared.finished.store(true, Ordering::Release);
        };
        loop {
            if shared.stop.load(Ordering::Acquire) || writer.is_abandoned() {
                break;
            }
            // write what's pending
            if at < out.len() {
                let n = (out.len() - at).min(writer.slots()) & !1;
                if n == 0 {
                    std::thread::sleep(Duration::from_millis(2));
                    continue;
                }
                if let Ok(chunk) = writer.write_chunk_uninit(n) {
                    chunk.fill_from_iter(out[at..at + n].iter().copied());
                }
                at += n;
                shared.written.fetch_add((n / 2) as u64, Ordering::Release);
                continue;
            }
            out.clear();
            at = 0;
            raw.clear();
            match d.next(&mut raw) {
                Ok(true) => {
                    decoded_any = true;
                    // to stereo
                    let stereo: Vec<f32> = if d.channels == 1 {
                        raw.iter().flat_map(|&s| [s, s]).collect()
                    } else {
                        std::mem::take(&mut raw)
                    };
                    if rs.identity() {
                        out.extend_from_slice(&stereo);
                    } else {
                        rs.push(&stereo, &mut out);
                    }
                }
                Ok(false) => match loop_from {
                    Some(secs) if decoded_any => {
                        let frame = (secs.max(0.0) * d.rate as f32) as u64;
                        if let Err(e) = d.seek(frame) {
                            fail(format!("loop: {e}"));
                            break;
                        }
                    }
                    _ => {
                        shared.finished.store(true, Ordering::Release);
                        break;
                    }
                },
                Err(e) => {
                    fail(e);
                    break;
                }
            }
        }
    }
}
