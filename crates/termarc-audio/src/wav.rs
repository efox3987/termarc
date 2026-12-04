//! Minimal WAV writing and reading: 32-bit float or 16-bit PCM, mono or stereo. Handy for
//! listening to offline renders and for round-trip tests; full decoding (OGG, FLAC, MP3 and
//! every WAV variant) is in `decode`.

use std::io::{self, Read, Write};
use std::path::Path;

use crate::sound::Sound;

/// Sample encoding for [`write()`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Encoding {
    /// IEEE float, exact.
    Float32,
    /// 16-bit integers (dithered by rounding; clipped to -1..=1).
    Pcm16,
}

/// Encode interleaved samples as a WAV file.
pub fn encode(samples: &[f32], channels: u16, rate: u32, enc: Encoding) -> Vec<u8> {
    let (format, bits): (u16, u16) = match enc {
        Encoding::Float32 => (3, 32),
        Encoding::Pcm16 => (1, 16),
    };
    let block = channels * bits / 8;
    let data_len = samples.len() as u32 * u32::from(bits / 8);
    let mut out = Vec::with_capacity(44 + data_len as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&format.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * u32::from(block)).to_le_bytes());
    out.extend_from_slice(&block.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for &s in samples {
        match enc {
            Encoding::Float32 => out.extend_from_slice(&s.to_le_bytes()),
            Encoding::Pcm16 => {
                let v = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
    }
    out
}

/// Write interleaved samples to a WAV file.
pub fn write(
    path: impl AsRef<Path>,
    samples: &[f32],
    channels: u16,
    rate: u32,
    enc: Encoding,
) -> io::Result<()> {
    let mut f = std::fs::File::create(path)?;
    f.write_all(&encode(samples, channels, rate, enc))
}

/// Write a [`Sound`].
pub fn write_sound(path: impl AsRef<Path>, sound: &Sound, enc: Encoding) -> io::Result<()> {
    write(
        path,
        sound.samples(),
        u16::from(sound.channels()),
        sound.rate(),
        enc,
    )
}

fn bad(msg: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg.into())
}

/// Decode a WAV file (PCM 8/16/24/32-bit or 32-bit float, mono or stereo).
pub fn decode(bytes: &[u8]) -> io::Result<Sound> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(bad("not a RIFF/WAVE file"));
    }
    let mut at = 12;
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let len = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().expect("4 bytes")) as usize;
        let body = at + 8;
        let end = body
            .checked_add(len)
            .filter(|&e| e <= bytes.len())
            .ok_or_else(|| bad("chunk runs past the end of the file"))?;
        match id {
            b"fmt " => {
                if len < 16 {
                    return Err(bad("short fmt chunk"));
                }
                let b = &bytes[body..end];
                let u16_at = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
                let mut format = u16_at(0);
                let channels = u16_at(2);
                let rate = u32::from_le_bytes(b[4..8].try_into().expect("4 bytes"));
                let bits = u16_at(14);
                if format == 0xFFFE && len >= 26 {
                    format = u16_at(24); // WAVE_FORMAT_EXTENSIBLE: the subformat
                }
                fmt = Some((format, channels, rate, bits));
            }
            b"data" => {
                let (format, channels, rate, bits) = fmt.ok_or_else(|| bad("data before fmt"))?;
                if !(1..=2).contains(&channels) {
                    return Err(bad(format!("{channels} channels (mono or stereo only)")));
                }
                if rate == 0 {
                    return Err(bad("sample rate 0"));
                }
                let data = &bytes[body..end];
                let samples: Vec<f32> = match (format, bits) {
                    (3, 32) => data
                        .chunks_exact(4)
                        .map(|c| f32::from_le_bytes(c.try_into().expect("4 bytes")))
                        .map(|s| if s.is_finite() { s } else { 0.0 })
                        .collect(),
                    (1, 8) => data
                        .iter()
                        .map(|&b| (f32::from(b) - 128.0) / 128.0)
                        .collect(),
                    (1, 16) => data
                        .chunks_exact(2)
                        .map(|c| f32::from(i16::from_le_bytes([c[0], c[1]])) / 32768.0)
                        .collect(),
                    (1, 24) => data
                        .chunks_exact(3)
                        .map(|c| {
                            let v = i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8;
                            v as f32 / 8_388_608.0
                        })
                        .collect(),
                    (1, 32) => data
                        .chunks_exact(4)
                        .map(|c| {
                            i32::from_le_bytes(c.try_into().expect("4 bytes")) as f32
                                / 2_147_483_648.0
                        })
                        .collect(),
                    _ => return Err(bad(format!("unsupported WAV format {format}/{bits}-bit"))),
                };
                let whole = samples.len() - samples.len() % usize::from(channels);
                let samples = samples[..whole].to_vec();
                return Ok(if channels == 1 {
                    Sound::mono(samples, rate)
                } else {
                    Sound::stereo(samples, rate)
                });
            }
            _ => {}
        }
        at = end + (len & 1); // chunks are word-aligned
    }
    Err(bad("no data chunk"))
}

/// Read a WAV file.
pub fn read(path: impl AsRef<Path>) -> io::Result<Sound> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?.read_to_end(&mut bytes)?;
    decode(&bytes)
}
