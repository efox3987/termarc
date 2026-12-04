//! Mix effects: reverb, delay, filters, ducking and the master limiter. All buffers are
//! allocated up front (when the mixer is made), so processing never allocates.

use crate::synth::{FilterKind, Svf};

/// A feedback comb filter with damping (one of Freeverb's eight).
struct Comb {
    buf: Vec<f32>,
    pos: usize,
    store: f32,
}

impl Comb {
    fn new(len: usize) -> Comb {
        Comb {
            buf: vec![0.0; len.max(1)],
            pos: 0,
            store: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, x: f32, feedback: f32, damp: f32) -> f32 {
        let out = self.buf[self.pos];
        self.store = out * (1.0 - damp) + self.store * damp;
        self.buf[self.pos] = x + self.store * feedback;
        self.pos += 1;
        if self.pos == self.buf.len() {
            self.pos = 0;
        }
        out
    }
}

/// An all-pass diffuser.
struct AllPass {
    buf: Vec<f32>,
    pos: usize,
}

impl AllPass {
    fn new(len: usize) -> AllPass {
        AllPass {
            buf: vec![0.0; len.max(1)],
            pos: 0,
        }
    }

    #[inline]
    fn process(&mut self, x: f32) -> f32 {
        let b = self.buf[self.pos];
        let out = b - x;
        self.buf[self.pos] = x + b * 0.5;
        self.pos += 1;
        if self.pos == self.buf.len() {
            self.pos = 0;
        }
        out
    }
}

/// Reverb settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReverbSettings {
    /// Room size 0..1 (tail length).
    pub room: f32,
    /// High-frequency damping 0..1 (darker tails).
    pub damping: f32,
    /// Output level of the reverb.
    pub level: f32,
}

impl Default for ReverbSettings {
    fn default() -> ReverbSettings {
        ReverbSettings {
            room: 0.75,
            damping: 0.4,
            level: 0.8,
        }
    }
}

/// A Freeverb-style stereo reverb (Schroeder–Moorer: parallel damped combs into series
/// all-passes), tuned for 44.1 kHz and scaled to the mixer's rate.
pub(crate) struct Reverb {
    combs: [Vec<Comb>; 2],
    allpasses: [Vec<AllPass>; 2],
    pub(crate) settings: ReverbSettings,
}

const COMB_TUNING: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASS_TUNING: [usize; 4] = [556, 441, 341, 225];
const STEREO_SPREAD: usize = 23;

impl Reverb {
    pub(crate) fn new(rate: u32) -> Reverb {
        let scale = |n: usize| (n as f64 * f64::from(rate) / 44_100.0).round() as usize;
        let side = |spread: usize| {
            (
                COMB_TUNING
                    .iter()
                    .map(|&n| Comb::new(scale(n + spread)))
                    .collect(),
                ALLPASS_TUNING
                    .iter()
                    .map(|&n| AllPass::new(scale(n + spread)))
                    .collect(),
            )
        };
        let (cl, al) = side(0);
        let (cr, ar) = side(STEREO_SPREAD);
        Reverb {
            combs: [cl, cr],
            allpasses: [al, ar],
            settings: ReverbSettings::default(),
        }
    }

    /// Process one frame of the send; returns the wet stereo signal.
    #[inline]
    pub(crate) fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let s = self.settings;
        let feedback = 0.7 + 0.28 * s.room.clamp(0.0, 1.0);
        let damp = 0.4 * s.damping.clamp(0.0, 1.0);
        let input = (l + r) * 0.015;
        let mut out = [0.0f32; 2];
        for (c, o) in out.iter_mut().enumerate() {
            let mut acc = 0.0;
            for comb in &mut self.combs[c] {
                acc += comb.process(input, feedback, damp);
            }
            for ap in &mut self.allpasses[c] {
                acc = ap.process(acc);
            }
            *o = acc * s.level;
        }
        (out[0], out[1])
    }
}

/// A stereo feedback delay (echo) with up to a second of time.
pub(crate) struct Delay {
    buf: Vec<[f32; 2]>,
    pos: usize,
    /// Echo time, frames (0 = off).
    pub(crate) time: usize,
    pub(crate) feedback: f32,
    pub(crate) mix: f32,
}

impl Delay {
    pub(crate) fn new(rate: u32) -> Delay {
        Delay {
            buf: vec![[0.0; 2]; rate as usize],
            pos: 0,
            time: 0,
            feedback: 0.0,
            mix: 0.0,
        }
    }

    #[inline]
    pub(crate) fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        if self.time == 0 || self.mix == 0.0 {
            return (l, r);
        }
        let len = self.buf.len();
        let read = (self.pos + len - self.time.min(len - 1)) % len;
        let [dl, dr] = self.buf[read];
        let fb = self.feedback.clamp(0.0, 0.95);
        self.buf[self.pos] = [l + dl * fb, r + dr * fb];
        self.pos = (self.pos + 1) % len;
        (l + dl * self.mix, r + dr * self.mix)
    }
}

/// A stereo low-pass whose cutoff glides (for "muffled" buses: pause menus, underwater).
pub(crate) struct BusFilter {
    f: [Svf; 2],
    pub(crate) cutoff: f32,
    pub(crate) target: f32,
    step: f32,
}

/// Cutoff at or above which a bus filter is bypassed.
pub(crate) const FILTER_OPEN: f32 = 20_000.0;

impl BusFilter {
    pub(crate) fn new(rate: u32) -> BusFilter {
        BusFilter {
            f: [
                Svf::new(FilterKind::LowPass, rate),
                Svf::new(FilterKind::LowPass, rate),
            ],
            cutoff: FILTER_OPEN,
            target: FILTER_OPEN,
            step: 1.0,
        }
    }

    /// Glide to `hz` over `frames` (geometrically: even in pitch).
    pub(crate) fn to(&mut self, hz: f32, frames: u32) {
        self.target = hz.clamp(20.0, FILTER_OPEN);
        self.step = (self.target / self.cutoff).powf(1.0 / frames.max(1) as f32);
    }

    #[inline]
    pub(crate) fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        if self.cutoff != self.target {
            self.cutoff *= self.step;
            if (self.step > 1.0 && self.cutoff >= self.target)
                || (self.step < 1.0 && self.cutoff <= self.target)
                || self.step == 1.0
            {
                self.cutoff = self.target;
            }
        }
        if self.cutoff >= FILTER_OPEN {
            return (l, r);
        }
        (
            self.f[0].next(l, self.cutoff, 0.707),
            self.f[1].next(r, self.cutoff, 0.707),
        )
    }
}

/// Ducking settings: the music bus turns down while effects are loud.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DuckSettings {
    /// Most the music is turned down (0 = off, 0.5 = to half).
    pub amount: f32,
    /// Effects level at which ducking starts.
    pub threshold: f32,
    /// Seconds to duck.
    pub attack: f32,
    /// Seconds to come back.
    pub release: f32,
}

impl Default for DuckSettings {
    fn default() -> DuckSettings {
        DuckSettings {
            amount: 0.0,
            threshold: 0.1,
            attack: 0.01,
            release: 0.4,
        }
    }
}

/// Follows the effects level and computes the music's gain.
pub(crate) struct Ducker {
    pub(crate) settings: DuckSettings,
    env: f32,
    rate: f32,
}

impl Ducker {
    pub(crate) fn new(rate: u32) -> Ducker {
        Ducker {
            settings: DuckSettings::default(),
            env: 0.0,
            rate: rate as f32,
        }
    }

    /// Feed one frame of the effects bus; the music gain for it.
    #[inline]
    pub(crate) fn gain(&mut self, level: f32) -> f32 {
        let s = self.settings;
        if s.amount <= 0.0 {
            return 1.0;
        }
        let coef = |secs: f32| 1.0 - (-1.0 / (secs.max(0.0005) * self.rate)).exp();
        let k = if level > self.env {
            coef(s.attack)
        } else {
            coef(s.release)
        };
        self.env += (level - self.env) * k;
        let over = ((self.env - s.threshold) / s.threshold.max(1e-4)).clamp(0.0, 1.0);
        1.0 - s.amount.clamp(0.0, 1.0) * over
    }
}

/// A look-ahead peak limiter: output never exceeds the ceiling. It delays the signal by its
/// look-ahead (about 1.5 ms), sees each peak coming and turns down in time, then recovers
/// smoothly.
pub(crate) struct Limiter {
    pub(crate) ceiling: f32,
    buf: Vec<[f32; 2]>,
    peaks: Vec<f32>,
    pos: usize,
    gain: f32,
    attack: f32,
    release: f32,
}

impl Limiter {
    pub(crate) fn new(rate: u32, ceiling: f32) -> Limiter {
        let n = ((rate as f32 * 0.0015) as usize).max(1);
        Limiter {
            ceiling,
            buf: vec![[0.0; 2]; n],
            peaks: vec![0.0; n],
            pos: 0,
            gain: 1.0,
            // reach a coming peak's gain within about a third of the look-ahead
            attack: 1.0 - (-3.0 / n as f32).exp(),
            release: 1.0 - (-1.0 / (0.15 * rate as f32)).exp(),
        }
    }

    /// The delay it adds, in frames.
    pub(crate) fn latency(&self) -> usize {
        self.buf.len()
    }

    #[inline]
    pub(crate) fn process(&mut self, l: f32, r: f32) -> (f32, f32) {
        let [ol, or] = self.buf[self.pos];
        self.buf[self.pos] = [l, r];
        self.peaks[self.pos] = l.abs().max(r.abs());
        self.pos = (self.pos + 1) % self.buf.len();
        // the loudest sample within the look-ahead (including the one leaving now)
        let peak = self
            .peaks
            .iter()
            .fold(ol.abs().max(or.abs()), |m, p| m.max(*p));
        let needed = if peak > self.ceiling {
            self.ceiling / peak
        } else {
            1.0
        };
        // glide down toward what the coming peaks need (so turning down doesn't click),
        // recover slowly
        let k = if needed < self.gain {
            self.attack
        } else {
            self.release
        };
        self.gain += (needed - self.gain) * k;
        // and whatever the glide, the sample leaving now never exceeds the ceiling
        let here = ol.abs().max(or.abs());
        let g = if here * self.gain > self.ceiling {
            self.ceiling / here
        } else {
            self.gain
        };
        (ol * g, or * g)
    }
}
