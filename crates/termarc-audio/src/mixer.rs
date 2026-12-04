//! The mixer: voices, buses and the master, driven by commands.

use std::sync::Arc;
use std::sync::atomic::Ordering;

use rtrb::Consumer;

use crate::effects::{BusFilter, Delay, DuckSettings, Ducker, Limiter, Reverb, ReverbSettings};
use crate::sequencer::{MusicCommand, MusicState, Sequencer};
use crate::song::SongRef;
use crate::sound::Sound;
use crate::spatial::{Listener, Spatial, gain_and_pan, occlusion_cutoff, occlusion_gain};
use crate::stream::{Shared, Stream};
use crate::synth::{FilterKind, Svf};
use termarc_core::Vec2;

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
    /// How much of it goes to the reverb (0..1).
    pub reverb: f32,
    /// Where it is, for positional sound (overrides `pan`; see [`Spatial`]).
    pub spatial: Option<Spatial>,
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
            reverb: 0.0,
            spatial: None,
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
        self.reverb = fin(self.reverb, 0.0).clamp(0.0, 1.0);
        self.spatial = self.spatial.map(Spatial::sanitised);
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
    /// Start a [`Stream`] as voice `id` (it must be at the mixer's rate; pitch and looping
    /// don't apply: the stream decides).
    PlayStream {
        /// Its name.
        id: VoiceId,
        /// What to play.
        stream: Stream,
        /// How (bus, volume, pan, priority, delay).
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
    /// Control the music player.
    Music(MusicCommand),
    /// Move the listener (positional voices follow over the next block).
    Listener(Listener),
    /// Move a positional voice.
    Position {
        /// Which.
        id: VoiceId,
        /// Where to.
        pos: Vec2,
    },
    /// Change a positional voice's occlusion over `seconds`.
    Occlusion {
        /// Which.
        id: VoiceId,
        /// 0..1.
        amount: f32,
        /// Seconds.
        seconds: f32,
    },
    /// Reverb settings.
    Reverb(ReverbSettings),
    /// Low-pass a whole bus (20000 Hz or more = open), gliding over `seconds`.
    BusFilter {
        /// Which bus.
        bus: Bus,
        /// Cutoff, Hz.
        cutoff: f32,
        /// Seconds.
        seconds: f32,
    },
    /// Echo on a bus (`mix` 0 = off).
    BusDelay {
        /// Which bus.
        bus: Bus,
        /// Echo time, seconds (up to 1).
        time: f32,
        /// How much each echo feeds the next (0..0.95).
        feedback: f32,
        /// Echo level.
        mix: f32,
    },
    /// How much of a whole bus goes to the reverb (0..1), on top of per-voice sends.
    BusReverb {
        /// Which bus.
        bus: Bus,
        /// Send level.
        send: f32,
    },
    /// Duck the music bus under the effects bus.
    Ducking(DuckSettings),
    /// The master limiter's ceiling (`None` = off). Adds about 1.5 ms of delay when on.
    Limiter(Option<f32>),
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
/// Notes the music player can sound at once.
const MUSIC_VOICES: usize = 48;
/// Frames rendered at a time (scratch buffers are this big).
pub(crate) const BLOCK: usize = 256;

/// What a voice plays.
enum Source {
    /// Samples in memory.
    Buffer(Sound),
    /// Frames arriving through a ring (stereo, at the mixer's rate).
    Stream {
        reader: Consumer<f32>,
        shared: Arc<Shared>,
    },
}

/// Something the audio thread is done with, handed back to be dropped elsewhere (so the
/// audio thread never frees memory).
pub struct Retired(RetiredKind);

#[allow(dead_code)] // held only to be dropped on the game thread
enum RetiredKind {
    Sound(Sound),
    Stream(Consumer<f32>, Arc<Shared>),
    Song(SongRef),
}

impl std::fmt::Debug for Retired {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self.0 {
            RetiredKind::Sound(_) => "Retired(sound)",
            RetiredKind::Stream(..) => "Retired(stream)",
            RetiredKind::Song(_) => "Retired(song)",
        })
    }
}

impl From<Source> for Retired {
    fn from(s: Source) -> Retired {
        Retired(match s {
            Source::Buffer(sound) => RetiredKind::Sound(sound),
            Source::Stream { reader, shared } => RetiredKind::Stream(reader, shared),
        })
    }
}

impl From<Sound> for Retired {
    fn from(s: Sound) -> Retired {
        Retired(RetiredKind::Sound(s))
    }
}

struct Voice {
    id: VoiceId,
    source: Source,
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
    /// Reverb send.
    send: f32,
    /// Positional voices: where, and their distance gain (1 otherwise).
    spatial: Option<Spatial>,
    sgain: Ramp,
    /// Occlusion amount and its low-pass.
    occl: Ramp,
    ofilter: [Svf; 2],
}

/// Channel gains for `pan`: equal power with unity at the centre for mono sources, a balance
/// control (turn down the far side) for stereo ones.
/// [`pan_gains`], remembered for the last pan (pan rarely moves; cos and sin per sample
/// would dominate the mix).
struct PanCache {
    pan: f32,
    gains: (f32, f32),
}

impl PanCache {
    fn new() -> PanCache {
        PanCache {
            pan: f32::NAN,
            gains: (0.0, 0.0),
        }
    }

    #[inline]
    fn get(&mut self, mono: bool, pan: f32) -> (f32, f32) {
        if pan != self.pan {
            self.pan = pan;
            self.gains = pan_gains(mono, pan);
        }
        self.gains
    }
}

#[inline]
fn pan_gains(mono: bool, pan: f32) -> (f32, f32) {
    if mono {
        let th = (pan + 1.0) * std::f32::consts::FRAC_PI_4;
        (
            th.cos() * std::f32::consts::SQRT_2,
            th.sin() * std::f32::consts::SQRT_2,
        )
    } else {
        (1.0 - pan.max(0.0), 1.0 + pan.min(0.0))
    }
}

impl Voice {
    fn loudness(&self) -> f32 {
        self.volume.value * self.env.value
    }

    /// Mix up to `n` frames into `out` (interleaved stereo), and its reverb send into `rev`;
    /// false when the voice is done.
    fn mix(&mut self, out: &mut [f32], rev: &mut [f32], n: usize) -> bool {
        let mut start = 0;
        if self.delay > 0 {
            let wait = (self.delay as usize).min(n);
            self.delay -= wait as u64;
            start = wait;
        }
        let Voice {
            source,
            pos,
            base_rate,
            pitch,
            volume,
            pan,
            env,
            stopping,
            looped,
            send,
            sgain,
            occl,
            ofilter,
            ..
        } = self;
        let send = *send;
        match source {
            Source::Buffer(sound) => {
                let lr = sound.loop_range();
                let frames = sound.frames();
                let mono = sound.channels() == 1;
                let mut pans = PanCache::new();
                let mut cut = (f32::NAN, 0.0);
                for f in start..n {
                    let i = *pos as usize;
                    if i >= frames {
                        return false;
                    }
                    let frac = (*pos - i as f64) as f32;
                    let next = if *looped && i + 1 >= lr.end {
                        lr.start
                    } else {
                        i + 1
                    };
                    let (l0, r0) = sound.frame(i);
                    let (l1, r1) = sound.frame(next);
                    let mut l = l0 + (l1 - l0) * frac;
                    let mut r = r0 + (r1 - r0) * frac;
                    let o = occl.next();
                    if o > 0.0 {
                        if o != cut.0 {
                            cut = (o, occlusion_cutoff(o));
                        }
                        l = ofilter[0].next(l, cut.1, 0.707);
                        r = ofilter[1].next(r, cut.1, 0.707);
                    }
                    let gain = volume.next() * env.next() * sgain.next() * occlusion_gain(o);
                    let (gl, gr) = pans.get(mono, pan.next());
                    let (ol, or) = (l * gain * gl, r * gain * gr);
                    out[f * 2] += ol;
                    out[f * 2 + 1] += or;
                    if send > 0.0 {
                        rev[f * 2] += ol * send;
                        rev[f * 2 + 1] += or * send;
                    }
                    *pos += *base_rate * f64::from(pitch.next());
                    if *looped && *pos >= lr.end as f64 {
                        let len = (lr.end - lr.start) as f64;
                        while *pos >= lr.end as f64 {
                            *pos -= len;
                        }
                    }
                    if *stopping && env.value <= 0.0 && !env.moving() {
                        return false;
                    }
                }
                true
            }
            Source::Stream { reader, shared } => {
                // streams play at their own speed: pitch doesn't apply
                let mut got = 0u64;
                let mut missing = 0u64;
                let mut alive = true;
                let mut pans = PanCache::new();
                for f in start..n {
                    let (l, r) = if reader.slots() >= 2 {
                        let l = reader.pop().unwrap_or(0.0);
                        let r = reader.pop().unwrap_or(0.0);
                        got += 1;
                        (l, r)
                    } else if shared.finished.load(Ordering::Acquire) && reader.slots() < 2 {
                        alive = false;
                        break;
                    } else {
                        missing += 1;
                        (0.0, 0.0)
                    };
                    let o = occl.next();
                    let gain = volume.next() * env.next() * sgain.next() * occlusion_gain(o);
                    let (gl, gr) = pans.get(false, pan.next());
                    let (ol, or) = (l * gain * gl, r * gain * gr);
                    out[f * 2] += ol;
                    out[f * 2 + 1] += or;
                    if send > 0.0 {
                        rev[f * 2] += ol * send;
                        rev[f * 2 + 1] += or * send;
                    }
                    if *stopping && env.value <= 0.0 && !env.moving() {
                        alive = false;
                        break;
                    }
                }
                shared.read.fetch_add(got, Ordering::Release);
                if missing > 0 {
                    shared.underruns.fetch_add(missing, Ordering::Release);
                }
                alive
            }
        }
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
    retired: Vec<Retired>,
    music: Sequencer,
    listener: Listener,
    rev_in: Vec<f32>,
    reverb: Reverb,
    /// The reverb has had input (once it has, it keeps running for its tail).
    reverb_live: bool,
    bus_fx: [BusFx; Bus::COUNT],
    ducker: Ducker,
    limiter: Option<Limiter>,
}

/// One bus's effects.
struct BusFx {
    filter: BusFilter,
    delay: Delay,
    send: f32,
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
            voices: (0..max_voices).map(|_| None).collect(),
            buses: [Ramp::at(1.0); Bus::COUNT],
            master: Ramp::at(1.0),
            scratch: std::array::from_fn(|_| vec![0.0; BLOCK * 2]),
            frame: 0,
            stolen: 0,
            dropped: 0,
            retired: Vec::with_capacity(max_voices * 2 + 16),
            music: Sequencer::new(rate, MUSIC_VOICES),
            listener: Listener::default(),
            rev_in: vec![0.0; BLOCK * 2],
            reverb: Reverb::new(rate),
            reverb_live: false,
            bus_fx: std::array::from_fn(|_| BusFx {
                filter: BusFilter::new(rate),
                delay: Delay::new(rate),
                send: 0.0,
            }),
            ducker: Ducker::new(rate),
            limiter: None,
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

    /// What the music player is doing.
    pub fn music_state(&self) -> MusicState {
        self.music.state()
    }

    /// Songs refused (wrong sample rate) or replaced before they started.
    pub fn music_refused(&self) -> u64 {
        self.music.refused
    }

    /// The listener.
    pub fn listener(&self) -> Listener {
        self.listener
    }

    /// The limiter's delay in frames (0 when off).
    pub fn latency(&self) -> usize {
        self.limiter.as_ref().map_or(0, Limiter::latency)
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
    fn retire(&mut self, thing: impl Into<Retired>) {
        if self.retired.len() < self.retired.capacity() {
            self.retired.push(thing.into());
        }
    }

    /// Sounds no longer playing, for the caller to drop (off the audio thread).
    pub fn take_retired(&mut self) -> impl Iterator<Item = Retired> + '_ {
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
            Command::PlayStream { id, stream, params } => self.play_stream(id, stream, params),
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
            Command::Music(m) => self.music.apply(m),
            Command::Listener(l) => {
                if l.pos.is_finite() && l.forward.is_finite() && l.right.is_finite() {
                    self.listener = l;
                }
            }
            Command::Position { id, pos } => {
                if pos.is_finite()
                    && let Some(v) = self.voice_mut(id)
                    && let Some(sp) = &mut v.spatial
                {
                    sp.pos = pos;
                }
            }
            Command::Occlusion {
                id,
                amount,
                seconds,
            } => {
                let frames = self.frames_for(seconds);
                if amount.is_finite()
                    && let Some(v) = self.voice_mut(id)
                {
                    let a = amount.clamp(0.0, 1.0);
                    v.occl.to(a, frames);
                    if let Some(sp) = &mut v.spatial {
                        sp.occlusion = a;
                    }
                }
            }
            Command::Reverb(settings) => self.reverb.settings = settings,
            Command::BusFilter {
                bus,
                cutoff,
                seconds,
            } => {
                let frames = self.frames_for(seconds);
                if cutoff.is_finite() {
                    self.bus_fx[bus.index()].filter.to(cutoff, frames);
                }
            }
            Command::BusDelay {
                bus,
                time,
                feedback,
                mix,
            } => {
                let frames = self.frames_for(time.clamp(0.0, 0.99)) as usize;
                let d = &mut self.bus_fx[bus.index()].delay;
                d.time = frames;
                d.feedback = if feedback.is_finite() { feedback } else { 0.0 };
                d.mix = if mix.is_finite() { mix.max(0.0) } else { 0.0 };
            }
            Command::BusReverb { bus, send } => {
                self.bus_fx[bus.index()].send = if send.is_finite() {
                    send.clamp(0.0, 1.0)
                } else {
                    0.0
                };
            }
            Command::Ducking(d) => self.ducker.settings = d,
            Command::Limiter(c) => {
                self.limiter = c
                    .filter(|c| c.is_finite() && *c > 0.0)
                    .map(|c| Limiter::new(self.rate, c));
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
        if sound.frames() == 0 {
            self.retire(sound);
            return;
        }
        let base_rate = f64::from(sound.rate()) / f64::from(self.rate);
        self.start(id, Source::Buffer(sound), base_rate, params);
    }

    fn play_stream(&mut self, id: VoiceId, stream: Stream, params: Params) {
        // take the reading end (once: a stream plays in one voice); the lock is uncontended
        let reader = stream
            .shared
            .reader
            .try_lock()
            .ok()
            .and_then(|mut r| r.take());
        match reader {
            Some(reader) if stream.rate() == self.rate => {
                let source = Source::Stream {
                    reader,
                    shared: stream.shared.clone(),
                };
                self.start(id, source, 1.0, params);
            }
            Some(reader) => {
                // wrong rate: refuse rather than play at the wrong speed
                self.dropped += 1;
                self.retire(Retired(RetiredKind::Stream(reader, stream.shared.clone())));
            }
            None => self.dropped += 1,
        }
    }

    fn start(&mut self, id: VoiceId, source: Source, base_rate: f64, params: Params) {
        let p = params.sanitised();
        let voice = Voice {
            id,
            bus: p.bus,
            pos: 0.0,
            base_rate,
            source,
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
            send: p.reverb,
            spatial: p.spatial,
            sgain: Ramp::at(1.0),
            occl: Ramp::at(p.spatial.map_or(0.0, |s| s.occlusion)),
            ofilter: [
                Svf::new(FilterKind::LowPass, self.rate),
                Svf::new(FilterKind::LowPass, self.rate),
            ],
        };
        let mut voice = voice;
        if let Some(sp) = &voice.spatial {
            let (g, pan) = gain_and_pan(&self.listener, sp);
            voice.sgain = Ramp::at(g);
            voice.pan = Ramp::at(pan);
        }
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
                self.retire(voice.source);
            }
        }
    }

    /// Put `voice` in slot `i`, retiring whatever was there.
    fn put(&mut self, i: usize, voice: Voice) {
        if let Some(old) = self.voices[i].replace(voice) {
            self.retire(old.source);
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
        self.rev_in[..n * 2].fill(0.0);
        // positional voices glide to where they now are over this block
        for v in self.voices.iter_mut().flatten() {
            if let Some(sp) = &v.spatial {
                let (g, pan) = gain_and_pan(&self.listener, sp);
                v.sgain.to(g, n as u32);
                v.pan.to(pan, n as u32);
            }
        }
        for i in 0..self.voices.len() {
            if let Some(v) = &mut self.voices[i] {
                if v.send > 0.0 {
                    self.reverb_live = true;
                }
                let alive = v.mix(&mut self.scratch[v.bus.index()], &mut self.rev_in, n);
                if !alive && let Some(old) = self.voices[i].take() {
                    self.retire(old.source);
                }
            }
        }
        self.music.render(&mut self.scratch[Bus::Music.index()], n);
        let Mixer { music, retired, .. } = self;
        for song in music.take_finished() {
            if retired.len() < retired.capacity() {
                retired.push(Retired(RetiredKind::Song(song)));
            }
        }
        if self.bus_fx.iter().any(|fx| fx.send > 0.0) {
            self.reverb_live = true;
        }
        let sfx = Bus::Sfx.index();
        let music = Bus::Music.index();
        for f in 0..n {
            let m = self.master.next();
            // the music ducks under the effects bus
            let level = self.scratch[sfx][f * 2]
                .abs()
                .max(self.scratch[sfx][f * 2 + 1].abs());
            let duck = self.ducker.gain(level);
            let mut l = 0.0;
            let mut r = 0.0;
            let mut rl = self.rev_in[f * 2];
            let mut rr = self.rev_in[f * 2 + 1];
            for (b, bus) in self.buses.iter_mut().enumerate() {
                let mut g = bus.next();
                if b == music {
                    g *= duck;
                }
                let fx = &mut self.bus_fx[b];
                let (x, y) = fx
                    .filter
                    .process(self.scratch[b][f * 2] * g, self.scratch[b][f * 2 + 1] * g);
                let (x, y) = fx.delay.process(x, y);
                if fx.send > 0.0 {
                    rl += x * fx.send;
                    rr += y * fx.send;
                }
                l += x;
                r += y;
            }
            if self.reverb_live {
                let (wl, wr) = self.reverb.process(rl, rr);
                l += wl;
                r += wr;
            }
            let (l, r) = (l * m, r * m);
            let (l, r) = match &mut self.limiter {
                Some(lim) => lim.process(l, r),
                None => (l, r),
            };
            out[f * 2] = l;
            out[f * 2 + 1] = r;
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
