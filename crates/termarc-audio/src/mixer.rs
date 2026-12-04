//! The mixer: voices, buses and the master, driven by commands.

use crate::sound::Sound;

/// Names a playing voice. The caller picks it (see `Audio`'s counter), so starting a sound
/// never waits for the audio thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct VoiceId(pub u64);

/// A group of voices with its own volume (and, later, effects).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Bus {
    /// Music and stingers.
    Music,
    /// Game sound effects.
    #[default]
    Sfx,
    /// Interface sounds (menus, blips).
    Ui,
    /// Ambient loops.
    Ambience,
}

impl Bus {
    /// Every bus.
    pub const ALL: [Bus; 4] = [Bus::Music, Bus::Sfx, Bus::Ui, Bus::Ambience];
    /// Number of buses.
    pub const COUNT: usize = 4;

    /// Its index in [`Bus::ALL`].
    pub fn index(self) -> usize {
        self as usize
    }
}

/// How a sound plays.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    /// The bus it plays through.
    pub bus: Bus,
    /// Gain (1 = as recorded).
    pub volume: f32,
    /// -1 (left) ..= 1 (right).
    pub pan: f32,
    /// Playback rate (2 = an octave up and twice as fast). Clamped to 1/16..=16.
    pub pitch: f32,
    /// Repeat (its loop region) until stopped.
    pub looped: bool,
    /// When the voice pool is full, a new sound may replace a playing one of lower or equal
    /// priority (the quietest such); otherwise the new sound is dropped.
    pub priority: u8,
    /// Seconds to wait before starting (sample-accurate).
    pub delay: f32,
}

impl Default for Params {
    fn default() -> Params {
        Params {
            bus: Bus::Sfx,
            volume: 1.0,
            pan: 0.0,
            pitch: 1.0,
            looped: false,
            priority: 128,
            delay: 0.0,
        }
    }
}

impl Params {
    fn sanitised(mut self) -> Params {
        let fin = |v: f32, d: f32| if v.is_finite() { v } else { d };
        self.volume = fin(self.volume, 1.0).max(0.0);
        self.pan = fin(self.pan, 0.0).clamp(-1.0, 1.0);
        self.pitch = fin(self.pitch, 1.0).clamp(MIN_PITCH, MAX_PITCH);
        self.delay = fin(self.delay, 0.0).clamp(0.0, 3600.0);
        self
    }
}

const MIN_PITCH: f32 = 1.0 / 16.0;
const MAX_PITCH: f32 = 16.0;

/// What a [`Tween`] changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// Gain.
    Volume,
    /// Pan.
    Pan,
    /// Playback rate.
    Pitch,
}

/// A smooth change of a playing voice: `target` moves linearly to `value` over `seconds`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tween {
    /// What changes.
    pub target: Target,
    /// To what.
    pub value: f32,
    /// Over how long (0 = at once, still click-free).
    pub seconds: f32,
}

impl Tween {
    /// Volume to `v` over `seconds`.
    pub fn volume(v: f32, seconds: f32) -> Tween {
        Tween {
            target: Target::Volume,
            value: v,
            seconds,
        }
    }
    /// Pan to `p` over `seconds`.
    pub fn pan(p: f32, seconds: f32) -> Tween {
        Tween {
            target: Target::Pan,
            value: p,
            seconds,
        }
    }
    /// Pitch to `p` over `seconds`.
    pub fn pitch(p: f32, seconds: f32) -> Tween {
        Tween {
            target: Target::Pitch,
            value: p,
            seconds,
        }
    }
}

/// An instruction to the mixer.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Start `sound` as voice `id`.
    Play {
        /// Its name.
        id: VoiceId,
        /// What to play.
        sound: Sound,
        /// How.
        params: Params,
    },
    /// Fade voice `id` out over `fade` seconds (at least a few ms, so it never clicks) and
    /// free it.
    Stop {
        /// Which.
        id: VoiceId,
        /// Seconds.
        fade: f32,
    },
    /// Change a playing voice smoothly.
    Set {
        /// Which.
        id: VoiceId,
        /// The change.
        tween: Tween,
    },
    /// Set a bus's volume over `seconds`.
    BusVolume {
        /// Which bus.
        bus: Bus,
        /// Gain.
        volume: f32,
        /// Seconds.
        seconds: f32,
    },
    /// Set the master volume over `seconds`.
    MasterVolume {
        /// Gain.
        volume: f32,
        /// Seconds.
        seconds: f32,
    },
    /// Fade every voice out.
    StopAll {
        /// Seconds.
        fade: f32,
    },
}

/// A value moving linearly to a target, one step per frame.
#[derive(Clone, Copy, Debug)]
struct Ramp {
    value: f32,
    target: f32,
    step: f32,
    left: u32,
}

impl Ramp {
    fn at(v: f32) -> Ramp {
        Ramp {
            value: v,
            target: v,
            step: 0.0,
            left: 0,
        }
    }

    fn to(&mut self, target: f32, frames: u32) {
        let frames = frames.max(1);
        self.target = target;
        self.left = frames;
        self.step = (target - self.value) / frames as f32;
    }

    #[inline]
    fn next(&mut self) -> f32 {
        if self.left > 0 {
            self.left -= 1;
            self.value = if self.left == 0 {
                self.target
            } else {
                self.value + self.step
            };
        }
        self.value
    }

    fn moving(&self) -> bool {
        self.left > 0
    }
}

/// Frames for a click-free start and the shortest stop.
const FADE_IN_FRAMES: u32 = 64;
const MIN_FADE_SECONDS: f32 = 0.005;
/// Frames rendered at a time (scratch buffers are this big).
const BLOCK: usize = 256;

#[derive(Clone, Debug)]
struct Voice {
    id: VoiceId,
    sound: Sound,
    bus: Bus,
    /// Read position, in source frames.
    pos: f64,
    /// Source frames per output frame at pitch 1.
    base_rate: f64,
    pitch: Ramp,
    volume: Ramp,
    pan: Ramp,
    /// Start/stop envelope.
    env: Ramp,
    stopping: bool,
    looped: bool,
    priority: u8,
    /// Frames still to wait before starting.
    delay: u64,
}

impl Voice {
    fn loudness(&self) -> f32 {
        self.volume.value * self.env.value
    }

    /// Mix up to `n` frames into `out` (interleaved stereo); false when the voice is done.
    fn mix(&mut self, out: &mut [f32], n: usize) -> bool {
        let lr = self.sound.loop_range();
        let frames = self.sound.frames();
        let mono = self.sound.channels() == 1;
        let mut start = 0;
        if self.delay > 0 {
            let wait = (self.delay as usize).min(n);
            self.delay -= wait as u64;
            start = wait;
        }
        for f in start..n {
            let i = self.pos as usize;
            if i >= frames {
                return false;
            }
            let frac = (self.pos - i as f64) as f32;
            let next = if self.looped && i + 1 >= lr.end {
                lr.start
            } else {
                i + 1
            };
            let (l0, r0) = self.sound.frame(i);
            let (l1, r1) = self.sound.frame(next);
            let l = l0 + (l1 - l0) * frac;
            let r = r0 + (r1 - r0) * frac;
            let gain = self.volume.next() * self.env.next();
            let pan = self.pan.next();
            let (gl, gr) = if mono {
                // equal power, unity at the centre
                let th = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
                (
                    th.cos() * std::f32::consts::SQRT_2,
                    th.sin() * std::f32::consts::SQRT_2,
                )
            } else {
                // balance: turn down the far side
                (1.0 - pan.max(0.0), 1.0 + pan.min(0.0))
            };
            out[f * 2] += l * gain * gl;
            out[f * 2 + 1] += r * gain * gr;
            self.pos += self.base_rate * f64::from(self.pitch.next());
            if self.looped && self.pos >= lr.end as f64 {
                let len = (lr.end - lr.start) as f64;
                while self.pos >= lr.end as f64 {
                    self.pos -= len;
                }
            }
            if self.stopping && self.env.value <= 0.0 && !self.env.moving() {
                return false;
            }
        }
        true
    }
}

/// Mixes voices into interleaved stereo. Pure: the same commands at the same frames give a
/// bit-identical output.
pub struct Mixer {
    rate: u32,
    voices: Vec<Option<Voice>>,
    buses: [Ramp; Bus::COUNT],
    master: Ramp,
    scratch: [Vec<f32>; Bus::COUNT],
    frame: u64,
    stolen: u64,
    dropped: u64,
    /// Sounds of finished or replaced voices, handed back by [`Mixer::take_retired`] so the
    /// last reference is never dropped (and freed) on the audio thread.
    retired: Vec<Sound>,
}

impl std::fmt::Debug for Mixer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mixer")
            .field("rate", &self.rate)
            .field("voices", &self.active_voices())
            .field("frame", &self.frame)
            .finish()
    }
}

impl Mixer {
    /// A mixer at `rate` Hz with room for `max_voices` voices at once.
    pub fn new(rate: u32, max_voices: usize) -> Mixer {
        assert!(rate > 0 && max_voices > 0);
        Mixer {
            rate,
            voices: vec![None; max_voices],
            buses: [Ramp::at(1.0); Bus::COUNT],
            master: Ramp::at(1.0),
            scratch: std::array::from_fn(|_| vec![0.0; BLOCK * 2]),
            frame: 0,
            stolen: 0,
            dropped: 0,
            retired: Vec::with_capacity(max_voices * 2 + 16),
        }
    }

    /// Output sample rate.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Frames rendered so far.
    pub fn frame(&self) -> u64 {
        self.frame
    }

    /// Voices playing (or waiting on a delay).
    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|v| v.is_some()).count()
    }

    /// The voice pool's size.
    pub fn max_voices(&self) -> usize {
        self.voices.len()
    }

    /// Whether voice `id` is playing.
    pub fn is_playing(&self, id: VoiceId) -> bool {
        self.voices.iter().flatten().any(|v| v.id == id)
    }

    /// Voices replaced by higher-priority sounds so far.
    pub fn stolen(&self) -> u64 {
        self.stolen
    }

    /// Sounds not started because every voice outranked them.
    pub fn dropped(&self) -> u64 {
        self.dropped
    }

    /// Keep `sound` to hand back later. If the list is full (nobody is collecting), the
    /// sound is dropped here instead: correct, just not allocation-free.
    fn retire(&mut self, sound: Sound) {
        if self.retired.len() < self.retired.capacity() {
            self.retired.push(sound);
        }
    }

    /// Sounds no longer playing, for the caller to drop (off the audio thread).
    pub fn take_retired(&mut self) -> impl Iterator<Item = Sound> + '_ {
        self.retired.drain(..)
    }

    fn frames_for(&self, seconds: f32) -> u32 {
        let s = if seconds.is_finite() {
            seconds.max(0.0)
        } else {
            0.0
        };
        (s * self.rate as f32).round().min(u32::MAX as f32 / 2.0) as u32
    }

    fn voice_mut(&mut self, id: VoiceId) -> Option<&mut Voice> {
        self.voices.iter_mut().flatten().find(|v| v.id == id)
    }

    /// Apply a command now.
    pub fn apply(&mut self, cmd: Command) {
        match cmd {
            Command::Play { id, sound, params } => self.play(id, sound, params),
            Command::Stop { id, fade } => {
                let frames = self.frames_for(fade.max(MIN_FADE_SECONDS));
                if let Some(v) = self.voice_mut(id) {
                    v.stopping = true;
                    v.env.to(0.0, frames);
                    if v.delay > 0 {
                        // never started: free at once
                        v.delay = 0;
                        v.pos = f64::INFINITY;
                    }
                }
            }
            Command::Set { id, tween } => {
                let frames = self.frames_for(tween.seconds);
                if let Some(v) = self.voice_mut(id) {
                    let value = if tween.value.is_finite() {
                        tween.value
                    } else {
                        return;
                    };
                    match tween.target {
                        Target::Volume => v.volume.to(value.max(0.0), frames),
                        Target::Pan => v.pan.to(value.clamp(-1.0, 1.0), frames),
                        Target::Pitch => v.pitch.to(value.clamp(MIN_PITCH, MAX_PITCH), frames),
                    }
                }
            }
            Command::BusVolume {
                bus,
                volume,
                seconds,
            } => {
                let frames = self.frames_for(seconds);
                if volume.is_finite() {
                    self.buses[bus.index()].to(volume.max(0.0), frames);
                }
            }
            Command::MasterVolume { volume, seconds } => {
                let frames = self.frames_for(seconds);
                if volume.is_finite() {
                    self.master.to(volume.max(0.0), frames);
                }
            }
            Command::StopAll { fade } => {
                let frames = self.frames_for(fade.max(MIN_FADE_SECONDS));
                for v in self.voices.iter_mut().flatten() {
                    v.stopping = true;
                    v.env.to(0.0, frames);
                }
            }
        }
    }

    fn play(&mut self, id: VoiceId, sound: Sound, params: Params) {
        let p = params.sanitised();
        if sound.frames() == 0 {
            self.retire(sound);
            return;
        }
        let voice = Voice {
            id,
            bus: p.bus,
            pos: 0.0,
            base_rate: f64::from(sound.rate()) / f64::from(self.rate),
            sound,
            pitch: Ramp::at(p.pitch),
            volume: Ramp::at(p.volume),
            pan: Ramp::at(p.pan),
            env: {
                let mut e = Ramp::at(0.0);
                e.to(1.0, FADE_IN_FRAMES);
                e
            },
            stopping: false,
            looped: p.looped,
            priority: p.priority,
            delay: u64::from(self.frames_for(p.delay)),
        };
        // the same id again replaces the old voice
        if let Some(i) = self
            .voices
            .iter()
            .position(|v| v.as_ref().is_some_and(|v| v.id == id))
        {
            self.put(i, voice);
            return;
        }
        if let Some(i) = self.voices.iter().position(|v| v.is_none()) {
            self.put(i, voice);
            return;
        }
        // full: steal the lowest-priority, quietest voice, if the newcomer ranks as high
        let victim = self
            .voices
            .iter()
            .enumerate()
            .filter_map(|(i, v)| v.as_ref().map(|v| (i, v)))
            .min_by(|(_, a), (_, b)| {
                a.priority
                    .cmp(&b.priority)
                    .then(a.loudness().total_cmp(&b.loudness()))
            })
            .map(|(i, v)| (i, v.priority));
        match victim {
            Some((i, prio)) if prio <= p.priority => {
                self.put(i, voice);
                self.stolen += 1;
            }
            _ => {
                self.dropped += 1;
                self.retire(voice.sound);
            }
        }
    }

    /// Put `voice` in slot `i`, retiring whatever was there.
    fn put(&mut self, i: usize, voice: Voice) {
        if let Some(old) = self.voices[i].replace(voice) {
            self.retire(old.sound);
        }
    }

    /// Render interleaved stereo into `out` (its length must be even), advancing time.
    pub fn render(&mut self, out: &mut [f32]) {
        assert!(
            out.len().is_multiple_of(2),
            "stereo output needs an even length"
        );
        for chunk in out.chunks_mut(BLOCK * 2) {
            self.render_block(chunk);
        }
    }

    fn render_block(&mut self, out: &mut [f32]) {
        let n = out.len() / 2;
        for s in &mut self.scratch {
            s[..n * 2].fill(0.0);
        }
        for i in 0..self.voices.len() {
            if let Some(v) = &mut self.voices[i] {
                let alive = v.mix(&mut self.scratch[v.bus.index()], n);
                if !alive && let Some(old) = self.voices[i].take() {
                    self.retire(old.sound);
                }
            }
        }
        for f in 0..n {
            let m = self.master.next();
            let mut l = 0.0;
            let mut r = 0.0;
            for (b, bus) in self.buses.iter_mut().enumerate() {
                let g = bus.next();
                l += self.scratch[b][f * 2] * g;
                r += self.scratch[b][f * 2 + 1] * g;
            }
            out[f * 2] = l * m;
            out[f * 2 + 1] = r * m;
        }
        self.frame += n as u64;
    }
}

/// The frame `seconds` in at `rate` (for scheduling offline commands).
pub fn at_frame(seconds: f32, rate: u32) -> u64 {
    (f64::from(seconds) * f64::from(rate)).round().max(0.0) as u64
}

/// Render `frames` frames of interleaved stereo at `rate` with `max_voices` voices, applying
/// each command exactly at its frame (sample-accurate). Commands at the same frame apply in
/// order.
pub fn render_offline(
    rate: u32,
    max_voices: usize,
    commands: &[(u64, Command)],
    frames: usize,
) -> Vec<f32> {
    let mut mixer = Mixer::new(rate, max_voices);
    let mut cmds: Vec<&(u64, Command)> = commands.iter().collect();
    cmds.sort_by_key(|(f, _)| *f);
    let mut out = vec![0.0; frames * 2];
    let mut at = 0usize;
    let mut next = 0usize;
    while at < frames {
        while next < cmds.len() && cmds[next].0 as usize <= at {
            mixer.apply(cmds[next].1.clone());
            next += 1;
        }
        let until = cmds
            .get(next)
            .map_or(frames, |(f, _)| (*f as usize).min(frames));
        let until = until.max(at + 1).min(frames);
        mixer.render(&mut out[at * 2..until * 2]);
        at = until;
    }
    out
}
