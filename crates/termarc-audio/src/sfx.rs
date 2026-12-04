//! Sound-effect recipes: a handful of parameters rendered to a [`Sound`].
//!
//! A recipe describes one synthesized voice: a waveform whose pitch can slide, wobble and
//! jump, shaped by an attack-hold-release envelope, a sweeping filter, ring modulation and a
//! bit crusher. A seed adds small variations, so repeated sounds (ten gunshots, footsteps)
//! don't sound identical, while the same seed always gives the same samples.
//!
//! Recipes also have a text form (`key=value` pairs; `#` comments) for tuning without
//! recompiling:
//!
//! ```text
//! wave=square freq=880 slide=-3 attack=0 hold=0.04 release=0.12 volume=0.6
//! ```

use std::fmt;

use crate::sound::{LoopRange, Sound};
use crate::synth::{FilterKind, Noise, Osc, Svf, Wave};

/// A sound-effect recipe. See the module docs.
#[derive(Clone, Debug, PartialEq)]
pub struct Sfx {
    /// Waveform.
    pub wave: Wave,
    /// Pulse width for square waves (0.5 = square).
    pub duty: f32,
    /// Pulse-width change per second.
    pub duty_sweep: f32,
    /// Starting pitch, Hz.
    pub freq: f32,
    /// Pitch slide, octaves per second (negative falls).
    pub slide: f32,
    /// Change of the slide, octaves per second².
    pub slide_accel: f32,
    /// Vibrato depth, semitones.
    pub vibrato: f32,
    /// Vibrato speed, Hz.
    pub vibrato_rate: f32,
    /// A pitch jump, semitones (0 = none)...
    pub arp: f32,
    /// ...this many seconds in.
    pub arp_at: f32,
    /// Seconds to rise to full level.
    pub attack: f32,
    /// Seconds at full level.
    pub hold: f32,
    /// Seconds to fade out.
    pub release: f32,
    /// Extra level at the start of the hold, fading over it (0..1): a percussive punch.
    pub punch: f32,
    /// Filter response.
    pub filter: FilterKind,
    /// Filter cutoff, Hz.
    pub cutoff: f32,
    /// Filter resonance (0.707 = flat).
    pub resonance: f32,
    /// Cutoff sweep, octaves per second.
    pub sweep: f32,
    /// Ring modulation frequency, Hz (0 = off): metallic, robotic.
    pub ring: f32,
    /// Bit depth for crushing (0 = off; 2..16).
    pub crush: u8,
    /// Keep every n-th sample (1 = off): lo-fi grit.
    pub downsample: u8,
    /// Output gain.
    pub volume: f32,
    /// How much a seed varies pitch, length and tone (0 = never).
    pub variation: f32,
    /// Make a seamless loop (the hold repeats; no release).
    pub looping: bool,
}

impl Default for Sfx {
    fn default() -> Sfx {
        Sfx {
            wave: Wave::Square,
            duty: 0.5,
            duty_sweep: 0.0,
            freq: 440.0,
            slide: 0.0,
            slide_accel: 0.0,
            vibrato: 0.0,
            vibrato_rate: 6.0,
            arp: 0.0,
            arp_at: 0.0,
            attack: 0.0,
            hold: 0.1,
            release: 0.1,
            punch: 0.0,
            filter: FilterKind::Off,
            cutoff: 2000.0,
            resonance: 0.707,
            sweep: 0.0,
            ring: 0.0,
            crush: 0,
            downsample: 1,
            volume: 0.5,
            variation: 0.0,
            looping: false,
        }
    }
}

/// Length of the crossfade that closes a loop.
const LOOP_XFADE: f32 = 0.01;

impl Sfx {
    /// Seconds from start to silence (or one loop pass).
    pub fn duration(&self) -> f32 {
        let a = self.attack.max(0.0);
        let h = self.hold.max(0.0);
        if self.looping {
            a + h
        } else {
            a + h + self.release.max(0.0)
        }
    }

    /// This recipe as varied by `seed` (identity when `variation` is 0).
    pub fn varied(&self, seed: u64) -> Sfx {
        let v = self.variation.clamp(0.0, 1.0);
        if v == 0.0 {
            return self.clone();
        }
        let mut n = Noise::new(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15).wrapping_add(1));
        let mut s = self.clone();
        s.freq *= 2f32.powf(n.white() * v * 0.15);
        let len = 1.0 + n.white() * v * 0.2;
        s.hold *= len;
        s.release *= len;
        s.cutoff *= 2f32.powf(n.white() * v * 0.25);
        s.slide *= 1.0 + n.white() * v * 0.2;
        s
    }

    /// Render at `rate` Hz; `seed` picks the variation and the noise.
    pub fn render(&self, rate: u32, seed: u64) -> Sound {
        let s = self.varied(seed);
        let r = rate as f32;
        let attack = s.attack.max(0.0);
        let hold = s.hold.max(0.0);
        let release = if s.looping { 0.0 } else { s.release.max(0.0) };
        let total = attack + hold + release;
        // a loop renders a little past its end, to crossfade the seam
        let extra = if s.looping {
            LOOP_XFADE.min(hold * 0.5)
        } else {
            0.0
        };
        let n = ((total + extra) * r).round() as usize;
        let mut osc = Osc::new(s.wave, rate, seed ^ 0x5EED);
        osc.duty = s.duty;
        let mut filter = Svf::new(s.filter, rate);
        let mut out = Vec::with_capacity(n);
        let mut held = 0.0f32;
        let crush = if s.crush >= 2 {
            Some(2f32.powi(i32::from(s.crush.min(16)) - 1))
        } else {
            None
        };
        let step = usize::from(s.downsample.max(1));
        for i in 0..n {
            let t = i as f32 / r;
            // pitch
            let mut oct = s.slide * t + 0.5 * s.slide_accel * t * t;
            if s.vibrato != 0.0 {
                oct += s.vibrato / 12.0 * (std::f32::consts::TAU * s.vibrato_rate * t).sin();
            }
            if s.arp != 0.0 && t >= s.arp_at {
                oct += s.arp / 12.0;
            }
            let freq = (s.freq * 2f32.powf(oct)).clamp(1.0, r * 0.45);
            osc.duty = (s.duty + s.duty_sweep * t).clamp(0.02, 0.98);
            let mut x = osc.next(freq);
            if s.ring > 0.0 {
                x *= (std::f32::consts::TAU * s.ring * t).sin();
            }
            if s.filter != FilterKind::Off {
                let cut = s.cutoff * 2f32.powf(s.sweep * t);
                x = filter.next(x, cut, s.resonance);
            }
            // envelope: linear attack, hold with a decaying punch, curved release
            let env = if t < attack {
                t / attack
            } else if t < attack + hold || s.looping {
                let into = if hold > 0.0 {
                    ((t - attack) / hold).min(1.0)
                } else {
                    1.0
                };
                1.0 + s.punch * (1.0 - into)
            } else if release > 0.0 {
                let k = 1.0 - ((t - attack - hold) / release).min(1.0);
                k * k
            } else {
                0.0
            };
            x *= env * s.volume;
            if let Some(levels) = crush {
                x = (x * levels).round() / levels;
            }
            if i % step == 0 {
                held = x;
            }
            out.push(held.clamp(-1.0, 1.0));
        }
        let main = (total * r).round() as usize;
        if s.looping && main > 0 && out.len() > main {
            // blend the overhang into the start so the loop point is seamless
            let x = out.len() - main;
            for k in 0..x {
                let a = k as f32 / x as f32;
                out[k] = out[k] * a + out[main + k] * (1.0 - a);
            }
            out.truncate(main);
            let frames = out.len();
            return Sound::mono(out, rate).with_loop(LoopRange {
                start: 0,
                end: frames,
            });
        }
        Sound::mono(out, rate)
    }

    /// Parse the text form. Unknown keys and bad values are errors with a line and column.
    pub fn parse(text: &str) -> Result<Sfx, SfxError> {
        let mut s = Sfx::default();
        for (ln, line) in text.lines().enumerate() {
            let line_no = ln + 1;
            let code = line.split('#').next().unwrap_or("");
            let mut col = 0;
            for tok in code.split_whitespace() {
                // column of this token (1-based)
                let at = code[col..].find(tok).map_or(col, |p| col + p);
                col = at + tok.len();
                let err = |msg: String| SfxError {
                    line: line_no,
                    col: at + 1,
                    msg,
                };
                let (k, v) = tok
                    .split_once('=')
                    .ok_or_else(|| err(format!("expected key=value, found `{tok}`")))?;
                let num = || -> Result<f32, SfxError> {
                    v.parse::<f32>()
                        .ok()
                        .filter(|x| x.is_finite())
                        .ok_or_else(|| err(format!("`{k}` needs a number, found `{v}`")))
                };
                match k {
                    "wave" => {
                        s.wave =
                            Wave::from_name(v).ok_or_else(|| err(format!("unknown wave `{v}`")))?
                    }
                    "duty" => s.duty = num()?,
                    "duty_sweep" => s.duty_sweep = num()?,
                    "freq" => s.freq = num()?,
                    "slide" => s.slide = num()?,
                    "slide_accel" => s.slide_accel = num()?,
                    "vibrato" => s.vibrato = num()?,
                    "vibrato_rate" => s.vibrato_rate = num()?,
                    "arp" => s.arp = num()?,
                    "arp_at" => s.arp_at = num()?,
                    "attack" => s.attack = num()?,
                    "hold" => s.hold = num()?,
                    "release" => s.release = num()?,
                    "punch" => s.punch = num()?,
                    "filter" => {
                        s.filter = FilterKind::from_name(v)
                            .ok_or_else(|| err(format!("unknown filter `{v}`")))?
                    }
                    "cutoff" => s.cutoff = num()?,
                    "resonance" => s.resonance = num()?,
                    "sweep" => s.sweep = num()?,
                    "ring" => s.ring = num()?,
                    "crush" | "downsample" => {
                        let n: u8 = v
                            .parse()
                            .map_err(|_| err(format!("`{k}` needs a whole number 0-255")))?;
                        if k == "crush" {
                            s.crush = n;
                        } else {
                            s.downsample = n;
                        }
                    }
                    "volume" => s.volume = num()?,
                    "variation" => s.variation = num()?,
                    "looping" => {
                        s.looping = match v {
                            "true" | "yes" | "1" => true,
                            "false" | "no" | "0" => false,
                            _ => {
                                return Err(err(format!(
                                    "`looping` is true or false, found `{v}`"
                                )));
                            }
                        }
                    }
                    _ => return Err(err(format!("unknown key `{k}`"))),
                }
            }
        }
        Ok(s)
    }
}

/// Prints the text form: every field that differs from the default (parses back equal).
impl fmt::Display for Sfx {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let d = Sfx::default();
        let mut parts: Vec<String> = Vec::new();
        if self.wave != d.wave {
            parts.push(format!("wave={}", self.wave.name()));
        }
        let mut num = |k: &str, v: f32, dv: f32| {
            if v.to_bits() != dv.to_bits() {
                parts.push(format!("{k}={v}"));
            }
        };
        num("duty", self.duty, d.duty);
        num("duty_sweep", self.duty_sweep, d.duty_sweep);
        num("freq", self.freq, d.freq);
        num("slide", self.slide, d.slide);
        num("slide_accel", self.slide_accel, d.slide_accel);
        num("vibrato", self.vibrato, d.vibrato);
        num("vibrato_rate", self.vibrato_rate, d.vibrato_rate);
        num("arp", self.arp, d.arp);
        num("arp_at", self.arp_at, d.arp_at);
        num("attack", self.attack, d.attack);
        num("hold", self.hold, d.hold);
        num("release", self.release, d.release);
        num("punch", self.punch, d.punch);
        num("cutoff", self.cutoff, d.cutoff);
        num("resonance", self.resonance, d.resonance);
        num("sweep", self.sweep, d.sweep);
        num("ring", self.ring, d.ring);
        num("volume", self.volume, d.volume);
        num("variation", self.variation, d.variation);
        if self.filter != d.filter {
            parts.push(format!("filter={}", self.filter.name()));
        }
        if self.crush != d.crush {
            parts.push(format!("crush={}", self.crush));
        }
        if self.downsample != d.downsample {
            parts.push(format!("downsample={}", self.downsample));
        }
        if self.looping {
            parts.push("looping=true".into());
        }
        f.write_str(&parts.join(" "))
    }
}

/// A problem in a recipe's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SfxError {
    /// 1-based line.
    pub line: usize,
    /// 1-based column.
    pub col: usize,
    /// What's wrong.
    pub msg: String,
}

impl fmt::Display for SfxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.col, self.msg)
    }
}

impl std::error::Error for SfxError {}

/// Ready-made recipes for common game sounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Preset {
    /// A short menu tick.
    Blip,
    /// Something struck: a noisy thump.
    Hit,
    /// A blast: noise falling into rumble.
    Explosion,
    /// A falling zap.
    Laser,
    /// A bright two-note "got it".
    Pickup,
    /// A rising arpeggio.
    Powerup,
    /// A quick rising boing.
    Jump,
    /// A soft scuff.
    Footstep,
    /// A heavy mechanical thunk.
    Door,
    /// An electric crackle.
    Zap,
    /// A low looping machine hum.
    Hum,
}

impl Preset {
    /// Every preset.
    pub const ALL: [Preset; 11] = [
        Preset::Blip,
        Preset::Hit,
        Preset::Explosion,
        Preset::Laser,
        Preset::Pickup,
        Preset::Powerup,
        Preset::Jump,
        Preset::Footstep,
        Preset::Door,
        Preset::Zap,
        Preset::Hum,
    ];

    /// Its name.
    pub fn name(self) -> &'static str {
        match self {
            Preset::Blip => "blip",
            Preset::Hit => "hit",
            Preset::Explosion => "explosion",
            Preset::Laser => "laser",
            Preset::Pickup => "pickup",
            Preset::Powerup => "powerup",
            Preset::Jump => "jump",
            Preset::Footstep => "footstep",
            Preset::Door => "door",
            Preset::Zap => "zap",
            Preset::Hum => "hum",
        }
    }

    /// The recipe.
    pub fn sfx(self) -> Sfx {
        let d = Sfx::default();
        match self {
            Preset::Blip => Sfx {
                wave: Wave::Square,
                freq: 1200.0,
                hold: 0.02,
                release: 0.04,
                volume: 0.35,
                ..d
            },
            Preset::Hit => Sfx {
                wave: Wave::Noise,
                freq: 2400.0,
                slide: -4.0,
                hold: 0.03,
                release: 0.12,
                punch: 0.6,
                filter: FilterKind::LowPass,
                cutoff: 2500.0,
                sweep: -3.0,
                volume: 0.6,
                variation: 0.4,
                ..d
            },
            Preset::Explosion => Sfx {
                wave: Wave::Noise,
                freq: 900.0,
                slide: -1.5,
                hold: 0.15,
                release: 0.9,
                punch: 0.8,
                filter: FilterKind::LowPass,
                cutoff: 3000.0,
                sweep: -2.0,
                resonance: 0.9,
                volume: 0.7,
                variation: 0.4,
                ..d
            },
            Preset::Laser => Sfx {
                wave: Wave::Saw,
                freq: 1400.0,
                slide: -6.0,
                hold: 0.05,
                release: 0.12,
                filter: FilterKind::LowPass,
                cutoff: 5000.0,
                volume: 0.4,
                variation: 0.3,
                ..d
            },
            Preset::Pickup => Sfx {
                wave: Wave::Square,
                duty: 0.25,
                freq: 988.0,
                arp: 5.0,
                arp_at: 0.06,
                hold: 0.1,
                release: 0.15,
                volume: 0.35,
                ..d
            },
            Preset::Powerup => Sfx {
                wave: Wave::Triangle,
                freq: 330.0,
                slide: 1.5,
                vibrato: 0.6,
                vibrato_rate: 14.0,
                hold: 0.35,
                release: 0.2,
                volume: 0.5,
                ..d
            },
            Preset::Jump => Sfx {
                wave: Wave::Square,
                duty: 0.3,
                freq: 280.0,
                slide: 3.0,
                hold: 0.08,
                release: 0.1,
                volume: 0.35,
                variation: 0.2,
                ..d
            },
            Preset::Footstep => Sfx {
                wave: Wave::Pink,
                freq: 6000.0,
                hold: 0.015,
                release: 0.07,
                punch: 0.5,
                filter: FilterKind::BandPass,
                cutoff: 450.0,
                resonance: 1.2,
                volume: 0.7,
                variation: 0.6,
                ..d
            },
            Preset::Door => Sfx {
                wave: Wave::Saw,
                freq: 70.0,
                slide: -0.8,
                hold: 0.12,
                release: 0.35,
                punch: 0.7,
                filter: FilterKind::LowPass,
                cutoff: 700.0,
                ring: 31.0,
                volume: 0.7,
                variation: 0.2,
                ..d
            },
            Preset::Zap => Sfx {
                wave: Wave::Noise,
                freq: 9000.0,
                hold: 0.08,
                release: 0.12,
                filter: FilterKind::BandPass,
                cutoff: 3500.0,
                resonance: 3.0,
                sweep: -1.5,
                ring: 120.0,
                crush: 5,
                volume: 0.5,
                variation: 0.5,
                ..d
            },
            Preset::Hum => Sfx {
                wave: Wave::Saw,
                freq: 55.0,
                vibrato: 0.08,
                vibrato_rate: 0.5,
                attack: 0.0,
                hold: 2.0,
                filter: FilterKind::LowPass,
                cutoff: 400.0,
                volume: 0.35,
                looping: true,
                ..d
            },
        }
    }

    /// Render it, named after the preset.
    pub fn sound(self, rate: u32, seed: u64) -> Sound {
        self.sfx().render(rate, seed).named(self.name())
    }
}
