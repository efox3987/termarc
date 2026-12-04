//! Synthesis building blocks: oscillators, envelopes, filters and noise. Used to render
//! sound effects ([`crate::Sfx`]) and, by the music sequencer, to play notes.
//!
//! Everything is sample-by-sample and deterministic (noise comes from a seeded generator).

use std::f32::consts::TAU;

/// An oscillator's waveform.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Wave {
    /// Pure tone.
    #[default]
    Sine,
    /// Square / pulse (see [`Osc::duty`]); band-limited.
    Square,
    /// Rising sawtooth; band-limited.
    Saw,
    /// Triangle.
    Triangle,
    /// White noise (flat spectrum).
    Noise,
    /// Pink noise (-3 dB per octave: softer, like wind or rumble).
    Pink,
}

impl Wave {
    /// Every waveform.
    pub const ALL: [Wave; 6] = [
        Wave::Sine,
        Wave::Square,
        Wave::Saw,
        Wave::Triangle,
        Wave::Noise,
        Wave::Pink,
    ];

    /// Its name in the text form.
    pub fn name(self) -> &'static str {
        match self {
            Wave::Sine => "sine",
            Wave::Square => "square",
            Wave::Saw => "saw",
            Wave::Triangle => "triangle",
            Wave::Noise => "noise",
            Wave::Pink => "pink",
        }
    }

    /// Parse a name.
    pub fn from_name(s: &str) -> Option<Wave> {
        Wave::ALL.into_iter().find(|w| w.name() == s)
    }
}

/// A small, fast, seeded generator for noise (xorshift32).
#[derive(Clone, Copy, Debug)]
pub struct Noise {
    state: u32,
    pink: [f32; 7],
}

impl Noise {
    /// Noise from `seed`.
    pub fn new(seed: u64) -> Noise {
        let mixed = (seed ^ (seed >> 32)) as u32 ^ 0x9E37_79B9;
        Noise {
            state: mixed.max(1),
            pink: [0.0; 7],
        }
    }

    /// The next uniform value in -1..1.
    #[inline]
    pub fn white(&mut self) -> f32 {
        let mut x = self.state;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.state = x;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    }

    /// The next pink-noise value (Paul Kellet's filter), roughly -1..1.
    #[inline]
    pub fn pink(&mut self) -> f32 {
        let w = self.white();
        let b = &mut self.pink;
        b[0] = 0.99886 * b[0] + w * 0.055_517_9;
        b[1] = 0.99332 * b[1] + w * 0.075_075_9;
        b[2] = 0.96900 * b[2] + w * 0.153_852;
        b[3] = 0.86650 * b[3] + w * 0.310_485_6;
        b[4] = 0.55000 * b[4] + w * 0.532_952_4;
        b[5] = -0.7616 * b[5] - w * 0.016_898;
        let out = b.iter().sum::<f32>() + w * 0.5362;
        b[6] = w * 0.115_926;
        out * 0.11
    }
}

/// PolyBLEP: smooths the jump of a naive waveform so it doesn't alias.
#[inline]
fn poly_blep(t: f32, dt: f32) -> f32 {
    if t < dt {
        let t = t / dt;
        t + t - t * t - 1.0
    } else if t > 1.0 - dt {
        let t = (t - 1.0) / dt;
        t * t + t + t + 1.0
    } else {
        0.0
    }
}

/// An oscillator: call [`Osc::next`] once per sample with the current frequency.
#[derive(Clone, Copy, Debug)]
pub struct Osc {
    /// Waveform.
    pub wave: Wave,
    /// Pulse width for [`Wave::Square`] (0.5 = square).
    pub duty: f32,
    phase: f32,
    noise: Noise,
    /// Noise holds each value for a while so pitch still means something (lower = rougher).
    held: f32,
    rate: f32,
}

impl Osc {
    /// An oscillator at sample rate `rate`; noise is seeded by `seed`.
    pub fn new(wave: Wave, rate: u32, seed: u64) -> Osc {
        Osc {
            wave,
            duty: 0.5,
            phase: 0.0,
            noise: Noise::new(seed),
            held: 0.0,
            rate: rate as f32,
        }
    }

    /// The phase, 0..1.
    pub fn phase(&self) -> f32 {
        self.phase
    }

    /// The next sample (-1..1) at `freq` Hz.
    #[inline]
    pub fn next(&mut self, freq: f32) -> f32 {
        let dt = (freq / self.rate).clamp(0.0, 0.5);
        let t = self.phase;
        let out = match self.wave {
            Wave::Sine => (TAU * t).sin(),
            Wave::Square => {
                let d = self.duty.clamp(0.01, 0.99);
                let mut v = if t < d { 1.0 } else { -1.0 };
                v += poly_blep(t, dt);
                v -= poly_blep((t + 1.0 - d) % 1.0, dt);
                v
            }
            Wave::Saw => 2.0 * t - 1.0 - poly_blep(t, dt),
            Wave::Triangle => 1.0 - 4.0 * (t - 0.5).abs(),
            Wave::Noise | Wave::Pink => {
                // a new random value each time the phase wraps: pitch sets the "grain"
                if t + dt >= 1.0 || self.held == 0.0 {
                    self.held = if self.wave == Wave::Noise {
                        self.noise.white()
                    } else {
                        self.noise.pink()
                    };
                    if self.held == 0.0 {
                        self.held = f32::MIN_POSITIVE;
                    }
                }
                self.held
            }
        };
        self.phase += dt;
        if self.phase >= 1.0 {
            self.phase -= 1.0;
        }
        out
    }
}

/// Attack-decay-sustain-release envelope stages (seconds; sustain is a level).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Adsr {
    /// Rise from 0 to 1.
    pub attack: f32,
    /// Fall from 1 to `sustain`.
    pub decay: f32,
    /// Level held while the gate is open (0..1).
    pub sustain: f32,
    /// Fall from the current level to 0 after the gate closes.
    pub release: f32,
}

impl Default for Adsr {
    fn default() -> Adsr {
        Adsr {
            attack: 0.005,
            decay: 0.1,
            sustain: 0.7,
            release: 0.2,
        }
    }
}

/// A running [`Adsr`]: open the gate (note on), close it (note off), read a level per sample.
#[derive(Clone, Copy, Debug)]
pub struct Envelope {
    adsr: Adsr,
    rate: f32,
    level: f32,
    stage: Stage,
    release_step: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stage {
    Attack,
    Decay,
    Sustain,
    Release,
    Done,
}

impl Envelope {
    /// A gated envelope (gate open from the start).
    pub fn new(adsr: Adsr, rate: u32) -> Envelope {
        Envelope {
            adsr,
            rate: rate as f32,
            level: 0.0,
            stage: Stage::Attack,
            release_step: 0.0,
        }
    }

    /// Close the gate: release from wherever it is.
    pub fn release(&mut self) {
        if self.stage != Stage::Done && self.stage != Stage::Release {
            self.stage = Stage::Release;
            let frames = (self.adsr.release * self.rate).max(1.0);
            self.release_step = self.level / frames;
        }
    }

    /// Finished (released down to 0).
    pub fn done(&self) -> bool {
        self.stage == Stage::Done
    }

    /// The current level.
    pub fn level(&self) -> f32 {
        self.level
    }

    /// Advance one sample; the new level (0..1).
    #[inline]
    pub fn tick(&mut self) -> f32 {
        match self.stage {
            Stage::Attack => {
                let frames = (self.adsr.attack * self.rate).max(1.0);
                self.level += 1.0 / frames;
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay => {
                let s = self.adsr.sustain.clamp(0.0, 1.0);
                let frames = (self.adsr.decay * self.rate).max(1.0);
                self.level -= (1.0 - s) / frames;
                if self.level <= s {
                    self.level = s;
                    self.stage = Stage::Sustain;
                }
            }
            Stage::Sustain => {}
            Stage::Release => {
                self.level -= self.release_step;
                if self.level <= 0.0 {
                    self.level = 0.0;
                    self.stage = Stage::Done;
                }
            }
            Stage::Done => {}
        }
        self.level
    }
}

/// A filter's response.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FilterKind {
    /// No filtering.
    #[default]
    Off,
    /// Keep the lows (muffle).
    LowPass,
    /// Keep the highs (thin).
    HighPass,
    /// Keep a band around the cutoff.
    BandPass,
}

impl FilterKind {
    /// Its name in the text form.
    pub fn name(self) -> &'static str {
        match self {
            FilterKind::Off => "off",
            FilterKind::LowPass => "lowpass",
            FilterKind::HighPass => "highpass",
            FilterKind::BandPass => "bandpass",
        }
    }

    /// Parse a name.
    pub fn from_name(s: &str) -> Option<FilterKind> {
        [
            FilterKind::Off,
            FilterKind::LowPass,
            FilterKind::HighPass,
            FilterKind::BandPass,
        ]
        .into_iter()
        .find(|k| k.name() == s)
    }
}

/// A state-variable filter (topology-preserving transform: stable under fast cutoff sweeps).
#[derive(Clone, Copy, Debug)]
pub struct Svf {
    /// Response.
    pub kind: FilterKind,
    rate: f32,
    ic1: f32,
    ic2: f32,
    /// The coefficients for the last (cutoff, q): recomputed only when they change, so a
    /// steady filter costs no `tan` per sample.
    last: (f32, f32),
    coef: [f32; 4],
}

impl Svf {
    /// A filter at sample rate `rate`.
    pub fn new(kind: FilterKind, rate: u32) -> Svf {
        Svf {
            kind,
            rate: rate as f32,
            ic1: 0.0,
            ic2: 0.0,
            last: (f32::NAN, f32::NAN),
            coef: [0.0; 4],
        }
    }

    /// Filter one sample with cutoff `freq` Hz and resonance `q` (0.5 = gentle, 0.707 =
    /// flat, higher rings).
    #[inline]
    pub fn next(&mut self, x: f32, freq: f32, q: f32) -> f32 {
        if self.kind == FilterKind::Off {
            return x;
        }
        if (freq, q) != self.last {
            let f = freq.clamp(10.0, self.rate * 0.49);
            let g = (std::f32::consts::PI * f / self.rate).tan();
            let k = 1.0 / q.clamp(0.1, 50.0);
            let a1 = 1.0 / (1.0 + g * (g + k));
            let a2 = g * a1;
            self.coef = [k, a1, a2, g * a2];
            self.last = (freq, q);
        }
        let [k, a1, a2, a3] = self.coef;
        let v3 = x - self.ic2;
        let v1 = a1 * self.ic1 + a2 * v3;
        let v2 = self.ic2 + a2 * self.ic1 + a3 * v3;
        self.ic1 = 2.0 * v1 - self.ic1;
        self.ic2 = 2.0 * v2 - self.ic2;
        match self.kind {
            FilterKind::LowPass => v2,
            FilterKind::BandPass => v1,
            FilterKind::HighPass => x - k * v1 - v2,
            FilterKind::Off => x,
        }
    }
}

/// Frequency of a MIDI note number (69 = A4 = 440 Hz).
pub fn midi_to_hz(note: f32) -> f32 {
    440.0 * 2f32.powf((note - 69.0) / 12.0)
}

/// `freq` moved by `semitones`.
pub fn transpose(freq: f32, semitones: f32) -> f32 {
    freq * 2f32.powf(semitones / 12.0)
}
