//! Sounds: samples plus their format.

use std::sync::Arc;

/// Where a looping sound loops: frames `start..end` repeat after the first pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoopRange {
    /// First frame of the loop.
    pub start: usize,
    /// One past the last frame of the loop.
    pub end: usize,
}

/// Audio samples: mono or interleaved stereo `f32` in `-1..=1`, at a sample rate. Cloning
/// is cheap (the samples are shared).
#[derive(Clone, Debug, PartialEq)]
pub struct Sound {
    data: Arc<[f32]>,
    channels: u8,
    rate: u32,
    loop_range: Option<LoopRange>,
    name: &'static str,
}

impl Sound {
    /// A mono sound.
    pub fn mono(samples: impl Into<Arc<[f32]>>, rate: u32) -> Sound {
        Sound::new(samples, 1, rate)
    }

    /// An interleaved stereo sound (`L R L R ...`).
    pub fn stereo(samples: impl Into<Arc<[f32]>>, rate: u32) -> Sound {
        Sound::new(samples, 2, rate)
    }

    fn new(samples: impl Into<Arc<[f32]>>, channels: u8, rate: u32) -> Sound {
        let data = samples.into();
        assert!(rate > 0, "a sound needs a sample rate");
        assert!(
            data.len() % usize::from(channels) == 0,
            "stereo data must have an even number of samples"
        );
        Sound {
            data,
            channels,
            rate,
            loop_range: None,
            name: "",
        }
    }

    /// This sound with a name (shown in captured event logs and debug output).
    pub fn named(mut self, name: &'static str) -> Sound {
        self.name = name;
        self
    }

    /// Its name ("" if none).
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// A mono sound of `seconds` from `f(t)`, `t` in seconds.
    pub fn from_fn(rate: u32, seconds: f32, mut f: impl FnMut(f32) -> f32) -> Sound {
        let n = (seconds * rate as f32).round() as usize;
        let samples: Vec<f32> = (0..n).map(|i| f(i as f32 / rate as f32)).collect();
        Sound::mono(samples, rate)
    }

    /// Silence.
    pub fn silence(rate: u32, seconds: f32) -> Sound {
        Sound::from_fn(rate, seconds, |_| 0.0)
    }

    /// This sound with a loop region (when played looped, it repeats `range` after the first
    /// pass; without one the whole sound repeats).
    pub fn with_loop(mut self, range: LoopRange) -> Sound {
        assert!(
            range.start < range.end && range.end <= self.frames(),
            "loop {range:?} outside a {}-frame sound",
            self.frames()
        );
        self.loop_range = Some(range);
        self
    }

    /// The samples (interleaved if stereo).
    pub fn samples(&self) -> &[f32] {
        &self.data
    }

    /// 1 (mono) or 2 (stereo).
    pub fn channels(&self) -> u8 {
        self.channels
    }

    /// Sample rate.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Length in frames (one sample per channel).
    pub fn frames(&self) -> usize {
        self.data.len() / usize::from(self.channels)
    }

    /// Length in seconds.
    pub fn duration(&self) -> f32 {
        self.frames() as f32 / self.rate as f32
    }

    /// The loop region used when looping.
    pub fn loop_range(&self) -> LoopRange {
        self.loop_range.unwrap_or(LoopRange {
            start: 0,
            end: self.frames(),
        })
    }

    /// Frame `i` as (left, right); mono plays in both. Out of range is silence.
    #[inline]
    pub fn frame(&self, i: usize) -> (f32, f32) {
        if self.channels == 1 {
            let s = self.data.get(i).copied().unwrap_or(0.0);
            (s, s)
        } else {
            match self.data.get(i * 2..i * 2 + 2) {
                Some(f) => (f[0], f[1]),
                None => (0.0, 0.0),
            }
        }
    }

    /// Peak absolute sample.
    pub fn peak(&self) -> f32 {
        self.data.iter().fold(0.0f32, |m, s| m.max(s.abs()))
    }

    /// Root-mean-square level.
    pub fn rms(&self) -> f32 {
        if self.data.is_empty() {
            return 0.0;
        }
        (self.data.iter().map(|s| s * s).sum::<f32>() / self.data.len() as f32).sqrt()
    }

    /// The sound at another sample rate, by windowed-sinc interpolation (good quality; done
    /// once, when a sound is loaded, so playback can use cheap linear interpolation for
    /// pitch). The loop region is scaled with it.
    pub fn resampled(&self, rate: u32) -> Sound {
        if rate == self.rate || self.frames() == 0 {
            return Sound {
                rate,
                ..self.clone()
            };
        }
        let ratio = rate as f64 / self.rate as f64;
        let out_frames = ((self.frames() as f64) * ratio).round().max(1.0) as usize;
        let ch = usize::from(self.channels);
        // low-pass at the lower of the two Nyquists to avoid aliasing when downsampling
        let cutoff = ratio.min(1.0);
        const HALF: isize = 16; // taps on each side
        let mut out = vec![0.0f32; out_frames * ch];
        for o in 0..out_frames {
            let src = o as f64 / ratio;
            let centre = src.floor() as isize;
            let reach = (HALF as f64 / cutoff).ceil() as isize;
            let mut acc = [0.0f64; 2];
            let mut wsum = 0.0f64;
            for k in centre - reach + 1..=centre + reach {
                if k < 0 || k as usize >= self.frames() {
                    continue;
                }
                let x = (src - k as f64) * cutoff;
                let sinc = if x.abs() < 1e-9 {
                    1.0
                } else {
                    (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
                };
                // Blackman window over [-HALF, HALF]
                let t = (x / HALF as f64).clamp(-1.0, 1.0);
                let w = 0.42
                    + 0.5 * (std::f64::consts::PI * t).cos()
                    + 0.08 * (2.0 * std::f64::consts::PI * t).cos();
                let g = sinc * w;
                wsum += g;
                let frame = &self.data[k as usize * ch..k as usize * ch + ch];
                for (a, &v) in acc.iter_mut().zip(frame) {
                    *a += g * f64::from(v);
                }
            }
            // normalise so DC passes at unity (edges have fewer taps)
            let norm = if wsum.abs() > 1e-9 { 1.0 / wsum } else { 0.0 };
            for c in 0..ch {
                out[o * ch + c] = (acc[c] * norm) as f32;
            }
        }
        let loop_range = self.loop_range.map(|l| LoopRange {
            start: ((l.start as f64) * ratio).round() as usize,
            end: (((l.end as f64) * ratio).round() as usize).min(out_frames),
        });
        Sound {
            data: out.into(),
            channels: self.channels,
            rate,
            loop_range,
            name: self.name,
        }
    }
}
