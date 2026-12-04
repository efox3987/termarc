//! Playing songs on the audio thread: notes start on exact sample boundaries from the
//! tempo, so music never drifts with the game's frame rate. Intensity changes and queued
//! song changes happen on bar lines; songs crossfade with equal power.

use std::f32::consts::FRAC_PI_2;

use crate::song::{CompiledSong, Instrument, Patch, SongRef};
use crate::sound::Sound;
use crate::synth::{Envelope, Osc, Svf, transpose};

/// An instruction to the music player.
#[derive(Clone, Debug, PartialEq)]
pub enum MusicCommand {
    /// Play `song` (from the start), crossfading from whatever plays over `fade` seconds;
    /// with `at_bar`, wait for the current song's next bar line first.
    Play {
        /// The song (compiled at the mixer's rate).
        song: SongRef,
        /// Crossfade seconds.
        fade: f32,
        /// Wait for a bar line.
        at_bar: bool,
    },
    /// Fade the music out over `fade` seconds (with `at_bar`, from the next bar line).
    Stop {
        /// Seconds.
        fade: f32,
        /// Wait for a bar line.
        at_bar: bool,
    },
    /// Which layers play (0..=3; tracks on layers up to this are heard). Takes effect at the
    /// next bar line, fading over a beat.
    Intensity(u8),
}

/// What the music is doing (for tests and debugging).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MusicState {
    /// A song is playing (or fading in).
    pub playing: bool,
    /// Position in the song's order.
    pub order: usize,
    /// Step within the pattern.
    pub step: u32,
    /// Steps since the song started.
    pub global_step: u64,
    /// Current layer gains of the main song.
    pub layers: [f32; 4],
    /// The main song's fade gain (0..1).
    pub gain: f32,
    /// Songs sounding (2 during a crossfade).
    pub songs: usize,
    /// Notes sounding.
    pub voices: usize,
    /// The intensity in force.
    pub intensity: u8,
}

struct Player {
    song: SongRef,
    epoch: u32,
    order: usize,
    step: u32,
    global_step: u64,
    /// Frames since the song started.
    frame: u64,
    next_step_frame: u64,
    /// Per pattern position: index of the next note to start.
    note_cursor: usize,
    /// No more steps (played once to the end).
    ended: bool,
    /// Equal-power fade position 0..1 and its per-frame change.
    fade_pos: f32,
    fade_step: f32,
    layers: [Ramp; 4],
}

#[derive(Clone, Copy, Debug)]
struct Ramp {
    value: f32,
    target: f32,
    step: f32,
}

impl Ramp {
    fn at(v: f32) -> Ramp {
        Ramp {
            value: v,
            target: v,
            step: 0.0,
        }
    }
    fn to(&mut self, t: f32, frames: f32) {
        self.target = t;
        self.step = (t - self.value) / frames.max(1.0);
    }
    #[inline]
    fn next(&mut self) -> f32 {
        if self.value != self.target {
            self.value += self.step;
            if (self.step > 0.0 && self.value >= self.target)
                || (self.step < 0.0 && self.value <= self.target)
                || self.step == 0.0
            {
                self.value = self.target;
            }
        }
        self.value
    }
}

impl Player {
    fn gain(&self) -> f32 {
        (self.fade_pos * FRAC_PI_2).sin()
    }

    fn sounding(&self) -> bool {
        !(self.fade_pos <= 0.0 && self.fade_step <= 0.0)
    }
}

enum Kind {
    Synth {
        patch: Patch,
        osc: Osc,
        osc2: Osc,
        env: Envelope,
        filter: Svf,
        freq: f32,
        t: f32,
    },
    Drum {
        sound: Sound,
        pos: f64,
        step: f64,
    },
}

struct MVoice {
    epoch: u32,
    layer: usize,
    gl: f32,
    gr: f32,
    /// Frames until the note's release (synth).
    off_in: u64,
    started: u64,
    kind: Kind,
}

/// The music player (lives in the mixer).
pub(crate) struct Sequencer {
    rate: u32,
    voices: Vec<Option<MVoice>>,
    players: Vec<Player>,
    pending: Option<(SongRef, f32)>,
    pending_stop: Option<f32>,
    intensity: u8,
    epoch: u32,
    clock: u64,
    /// Songs done with, for the mixer to hand back.
    finished: Vec<SongRef>,
    /// Songs refused (wrong rate) or replaced before they started.
    pub(crate) refused: u64,
}

impl Sequencer {
    pub(crate) fn new(rate: u32, voices: usize) -> Sequencer {
        Sequencer {
            rate,
            voices: (0..voices).map(|_| None).collect(),
            players: Vec::with_capacity(4),
            pending: None,
            pending_stop: None,
            intensity: 0,
            epoch: 0,
            clock: 0,
            finished: Vec::with_capacity(8),
            refused: 0,
        }
    }

    pub(crate) fn take_finished(&mut self) -> impl Iterator<Item = SongRef> + '_ {
        self.finished.drain(..)
    }

    fn fade_frames(&self, seconds: f32) -> f32 {
        if seconds.is_finite() {
            (seconds.max(0.0) * self.rate as f32).max(1.0)
        } else {
            1.0
        }
    }

    pub(crate) fn apply(&mut self, cmd: MusicCommand) {
        match cmd {
            MusicCommand::Play { song, fade, at_bar } => {
                if song.0.rate != self.rate || song.0.song.order.is_empty() {
                    self.refused += 1;
                    self.retire(song);
                    return;
                }
                self.pending_stop = None;
                let main_playing = self
                    .players
                    .iter()
                    .any(|p| p.fade_step >= 0.0 && p.sounding());
                if at_bar && main_playing {
                    if let Some((old, _)) = self.pending.replace((song, fade)) {
                        self.refused += 1;
                        self.retire(old);
                    }
                } else {
                    self.start(song, fade);
                }
            }
            MusicCommand::Stop { fade, at_bar } => {
                if let Some((old, _)) = self.pending.take() {
                    self.retire(old);
                }
                if at_bar && !self.players.is_empty() {
                    self.pending_stop = Some(fade);
                } else {
                    self.fade_out_all(fade);
                }
            }
            MusicCommand::Intensity(level) => {
                self.intensity = level.min(3);
            }
        }
    }

    fn retire(&mut self, song: SongRef) {
        if self.finished.len() < self.finished.capacity() {
            self.finished.push(song);
        }
    }

    fn fade_out_all(&mut self, fade: f32) {
        let frames = self.fade_frames(fade);
        for p in &mut self.players {
            if p.fade_pos > 0.0 {
                p.fade_step = -1.0 / frames;
            }
        }
    }

    fn start(&mut self, song: SongRef, fade: f32) {
        self.fade_out_all(fade);
        if self.players.len() == self.players.capacity() {
            // too many songs at once: drop the quietest outgoing one now
            if let Some(i) = (0..self.players.len())
                .min_by(|a, b| self.players[*a].gain().total_cmp(&self.players[*b].gain()))
            {
                let old = self.players.remove(i);
                self.retire(old.song);
            }
        }
        self.epoch = self.epoch.wrapping_add(1);
        let frames = self.fade_frames(fade);
        let layers =
            std::array::from_fn(|l| Ramp::at(if l as u8 <= self.intensity { 1.0 } else { 0.0 }));
        let immediate = fade <= 0.0 || !fade.is_finite();
        self.players.push(Player {
            song,
            epoch: self.epoch,
            order: 0,
            step: 0,
            global_step: 0,
            frame: 0,
            next_step_frame: 0,
            note_cursor: 0,
            ended: false,
            fade_pos: if immediate { 1.0 } else { 0.0 },
            fade_step: if immediate { 0.0 } else { 1.0 / frames },
            layers,
        });
    }

    /// The main (newest, not fading out) player.
    fn main_index(&self) -> Option<usize> {
        self.players
            .iter()
            .rposition(|p| p.fade_step >= 0.0 && p.sounding())
    }

    pub(crate) fn state(&self) -> MusicState {
        let voices = self.voices.iter().flatten().count();
        let songs = self.players.iter().filter(|p| p.sounding()).count();
        match self.main_index().map(|i| &self.players[i]) {
            Some(p) => MusicState {
                playing: true,
                order: p.order,
                step: p.step,
                global_step: p.global_step,
                layers: std::array::from_fn(|l| p.layers[l].value),
                gain: p.gain(),
                songs,
                voices,
                intensity: self.intensity,
            },
            None => MusicState {
                songs,
                voices,
                intensity: self.intensity,
                ..Default::default()
            },
        }
    }

    /// Run the step at the player's position: bar-line business, then note starts.
    fn step(&mut self, pi: usize) {
        let (spb, beat_frames) = {
            let s = &self.players[pi].song.0;
            (
                s.song.steps_per_bar(),
                (s.frames_per_step * f64::from(s.song.steps_per_beat)) as f32,
            )
        };
        let is_main = Some(pi) == self.main_index();
        if self.players[pi].global_step.is_multiple_of(u64::from(spb)) {
            // a bar line: layers follow the intensity, fading over a beat
            let level = self.intensity;
            for (l, r) in self.players[pi].layers.iter_mut().enumerate() {
                let t = if l as u8 <= level { 1.0 } else { 0.0 };
                if r.target != t {
                    r.to(t, beat_frames);
                }
            }
            if is_main && self.players[pi].global_step > 0 {
                if let Some(fade) = self.pending_stop.take() {
                    self.fade_out_all(fade);
                }
                if let Some((song, fade)) = self.pending.take() {
                    self.start(song, fade);
                }
            }
        }
        if self.players[pi].ended {
            return;
        }
        let song = self.players[pi].song.0.clone();
        let s = &song.song;
        let pattern = &s.patterns[s.order[self.players[pi].order]];
        // start this step's notes
        loop {
            let p = &mut self.players[pi];
            let Some(n) = pattern.notes.get(p.note_cursor).copied() else {
                break;
            };
            if n.step != p.step {
                break;
            }
            p.note_cursor += 1;
            let len_frames =
                song.step_frame(p.global_step + u64::from(n.len)) - song.step_frame(p.global_step);
            let epoch = p.epoch;
            self.note_on(&song, epoch, n.track, n.key, n.velocity, len_frames);
        }
        let p = &mut self.players[pi];
        // advance
        p.step += 1;
        if p.step >= pattern.steps {
            p.step = 0;
            p.note_cursor = 0;
            p.order += 1;
            if p.order >= s.order.len() {
                match s.loop_to {
                    Some(l) => p.order = l,
                    None => {
                        p.order = s.order.len() - 1;
                        p.ended = true;
                    }
                }
            }
        }
        p.global_step += 1;
        p.next_step_frame = song.step_frame(p.global_step);
    }

    fn note_on(
        &mut self,
        song: &CompiledSong,
        epoch: u32,
        track: usize,
        key: u8,
        vel: f32,
        len: u64,
    ) {
        let s = &song.song;
        let t = &s.tracks[track];
        let (_, inst) = &s.instruments[t.instrument];
        let th = (t.pan + 1.0) * std::f32::consts::FRAC_PI_4;
        let (pl, pr) = (
            th.cos() * std::f32::consts::SQRT_2,
            th.sin() * std::f32::consts::SQRT_2,
        );
        let kind = match inst {
            Instrument::Synth(patch) => {
                let seed = self.clock ^ u64::from(key) << 32;
                let mut osc = Osc::new(patch.wave, self.rate, seed);
                osc.duty = patch.duty;
                let mut osc2 = Osc::new(patch.wave, self.rate, seed ^ 0xABCD);
                osc2.duty = patch.duty;
                Kind::Synth {
                    patch: patch.clone(),
                    osc,
                    osc2,
                    env: Envelope::new(patch.adsr, self.rate),
                    filter: Svf::new(patch.filter, self.rate),
                    freq: CompiledSong::freq(key),
                    t: 0.0,
                }
            }
            Instrument::Drum(_) => match &song.drums[t.instrument] {
                Some(sound) => Kind::Drum {
                    sound: sound.clone(),
                    pos: 0.0,
                    step: f64::from(transpose(1.0, f32::from(key) - 60.0))
                        * f64::from(sound.rate())
                        / f64::from(self.rate),
                },
                None => return,
            },
        };
        let gain = vel * t.volume;
        let voice = MVoice {
            epoch,
            layer: usize::from(t.layer.min(3)),
            gl: pl * gain,
            gr: pr * gain,
            off_in: len,
            started: self.clock,
            kind,
        };
        let slot = match self.voices.iter().position(Option::is_none) {
            Some(i) => i,
            // full: replace the oldest note
            None => (0..self.voices.len())
                .min_by_key(|i| self.voices[*i].as_ref().map_or(0, |v| v.started))
                .unwrap_or(0),
        };
        self.voices[slot] = Some(voice);
    }

    /// Render `n` frames, adding to `out` (interleaved stereo).
    pub(crate) fn render(&mut self, out: &mut [f32], n: usize) {
        if self.players.is_empty() && self.voices.iter().all(Option::is_none) {
            self.clock += n as u64;
            return;
        }
        for f in 0..n {
            // steps due now, for every song
            let mut i = 0;
            while i < self.players.len() {
                while !self.players[i].ended
                    && self.players[i].frame >= self.players[i].next_step_frame
                {
                    self.step(i);
                    if i >= self.players.len() {
                        break;
                    }
                }
                i += 1;
            }
            // per-song gains this frame
            let mut gains = [(0u32, 0.0f32, [0.0f32; 4]); 4];
            let mut ng = 0;
            for p in &mut self.players {
                p.fade_pos = (p.fade_pos + p.fade_step).clamp(0.0, 1.0);
                if p.fade_pos >= 1.0 && p.fade_step > 0.0 {
                    p.fade_step = 0.0;
                }
                let layers = std::array::from_fn(|l| p.layers[l].next());
                if ng < gains.len() {
                    gains[ng] = (p.epoch, p.gain(), layers);
                    ng += 1;
                }
                p.frame += 1;
            }
            let mut l = 0.0f32;
            let mut r = 0.0f32;
            for slot in &mut self.voices {
                let Some(v) = slot else { continue };
                let (song_gain, layer_gain) = gains[..ng]
                    .iter()
                    .find(|g| g.0 == v.epoch)
                    .map_or((0.0, 0.0), |g| (g.1, g.2[v.layer]));
                let (x, done) = match &mut v.kind {
                    Kind::Synth {
                        patch,
                        osc,
                        osc2,
                        env,
                        filter,
                        freq,
                        t,
                    } => {
                        if v.off_in == 0 {
                            env.release();
                        } else {
                            v.off_in -= 1;
                        }
                        let e = env.tick();
                        let mut hz = *freq;
                        if patch.vibrato != 0.0 {
                            hz = transpose(
                                hz,
                                patch.vibrato
                                    * (std::f32::consts::TAU * patch.vibrato_rate * *t).sin(),
                            );
                        }
                        *t += 1.0 / self.rate as f32;
                        let mut x = osc.next(hz);
                        if patch.detune != 0.0 {
                            x = 0.5 * (x + osc2.next(transpose(hz, patch.detune / 100.0)));
                        }
                        let cut = patch.cutoff * 2f32.powf(patch.env_filter * e);
                        x = filter.next(x, cut, patch.resonance);
                        (x * e * patch.volume, env.done())
                    }
                    Kind::Drum { sound, pos, step } => {
                        let i = *pos as usize;
                        if i >= sound.frames() {
                            (0.0, true)
                        } else {
                            let (a, b) = sound.frame(i);
                            let (c, d) = sound.frame(i + 1);
                            let fr = (*pos - i as f64) as f32;
                            *pos += *step;
                            (0.5 * ((a + (c - a) * fr) + (b + (d - b) * fr)), false)
                        }
                    }
                };
                let g = song_gain * layer_gain;
                l += x * v.gl * g;
                r += x * v.gr * g;
                if done {
                    *slot = None;
                }
            }
            out[f * 2] += l;
            out[f * 2 + 1] += r;
            self.clock += 1;
        }
        // songs that have faded out (or ended) and have no notes left are done
        let mut i = 0;
        while i < self.players.len() {
            let p = &self.players[i];
            let silent = !p.sounding() || p.ended;
            let notes = self.voices.iter().flatten().any(|v| v.epoch == p.epoch);
            if silent && !notes {
                let p = self.players.remove(i);
                self.retire(p.song);
            } else {
                i += 1;
            }
        }
    }
}
