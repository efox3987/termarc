//! The game's side: the [`Audio`] resource and [`AudioPlugin`].

use std::cell::RefCell;
use std::time::Duration;

use termarc_core::Vec2;
use termarc_ecs::World;
use termarc_engine::{App, Plugin, ReplayOptions, ReplayStatus, Stage, Time};

use crate::effects::{DuckSettings, ReverbSettings};
use crate::mixer::{Bus, Command, Mixer, Params, Tween, VoiceId};
use crate::output::{AudioOutput, NullOutput, Pump};
use crate::realtime::{Sender, channel};
use crate::sequencer::MusicCommand;
use crate::song::{Song, SongRef};
use crate::sound::Sound;
use crate::spatial::{Listener, Spatial};
use crate::stream::Stream;
use std::sync::Arc;

/// The mix settings, kept so a restarted device gets them back.
#[derive(Clone, Copy, Debug)]
struct MixSettings {
    bus_volume: [f32; Bus::COUNT],
    bus_filter: [f32; Bus::COUNT],
    bus_delay: [(f32, f32, f32); Bus::COUNT],
    bus_reverb: [f32; Bus::COUNT],
    reverb: ReverbSettings,
    ducking: DuckSettings,
    limiter: Option<f32>,
}

impl Default for MixSettings {
    fn default() -> MixSettings {
        MixSettings {
            bus_volume: [1.0; Bus::COUNT],
            bus_filter: [crate::effects::FILTER_OPEN; Bus::COUNT],
            bus_delay: [(0.0, 0.0, 0.0); Bus::COUNT],
            bus_reverb: [0.0; Bus::COUNT],
            reverb: ReverbSettings::default(),
            ducking: DuckSettings::default(),
            limiter: Some(DEFAULT_CEILING),
        }
    }
}

/// The master limiter's default ceiling (about -0.2 dBFS).
pub const DEFAULT_CEILING: f32 = 0.98;

/// Counters for tuning and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioStats {
    /// Commands delivered to the audio thread.
    pub sent: u64,
    /// Sounds not played because the command ring was full.
    pub dropped: u64,
    /// Times the output was lost and reopened.
    pub restarts: u64,
}

/// Play sounds: a resource. Calls queue commands; they reach the audio thread at the end of
/// the frame. Ids are handed out here, so playing never waits.
///
/// Audio is output only: nothing here feeds back into game state, so recordings and
/// replays are unaffected by whether (or how) sound plays.
pub struct Audio {
    sender: Option<Sender>,
    pending: Vec<Command>,
    next_id: u64,
    rate: u32,
    master: f32,
    muted: bool,
    suppressed: bool,
    applied_master: f32,
    listener: Listener,
    stats: AudioStats,
    output: String,
    audible: bool,
    device_latency: Option<Duration>,
    mix_latency: Duration,
    mix: MixSettings,
    /// The song playing (to resume after a device restart) and the intensity.
    song: Option<Song>,
    intensity: u8,
    /// A stream playing as music, if any.
    music_stream: Option<VoiceId>,
}

impl std::fmt::Debug for Audio {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Audio")
            .field("output", &self.output)
            .field("pending", &self.pending.len())
            .field("stats", &self.stats)
            .finish()
    }
}

impl Audio {
    fn new(rate: u32) -> Audio {
        Audio {
            sender: None,
            pending: Vec::new(),
            next_id: 1,
            rate,
            master: 1.0,
            muted: false,
            suppressed: false,
            applied_master: 1.0,
            listener: Listener::default(),
            stats: AudioStats::default(),
            output: String::new(),
            audible: false,
            device_latency: None,
            mix_latency: Duration::ZERO,
            mix: MixSettings::default(),
            song: None,
            intensity: 0,
            music_stream: None,
        }
    }

    /// A fresh voice id (to start a sound with later, or to name one now).
    pub fn new_id(&mut self) -> VoiceId {
        let id = VoiceId(self.next_id);
        self.next_id += 1;
        id
    }

    /// Play `sound` once on the effects bus.
    pub fn play(&mut self, sound: &Sound) -> VoiceId {
        self.play_with(sound, Params::default())
    }

    /// Play `sound` once on `bus`.
    pub fn play_on(&mut self, sound: &Sound, bus: Bus) -> VoiceId {
        self.play_with(
            sound,
            Params {
                bus,
                ..Default::default()
            },
        )
    }

    /// Play `sound` with full control.
    pub fn play_with(&mut self, sound: &Sound, params: Params) -> VoiceId {
        let id = self.new_id();
        self.play_as(id, sound, params);
        id
    }

    /// Play `sound` as voice `id` (replacing whatever `id` was playing).
    pub fn play_as(&mut self, id: VoiceId, sound: &Sound, params: Params) {
        self.pending.push(Command::Play {
            id,
            sound: sound.clone(),
            params,
        });
    }

    /// Play a [`Stream`] (music from a file, or a feed). Streams play at their own speed
    /// (`params.pitch` and `looped` don't apply) and only once.
    pub fn play_stream(&mut self, stream: &Stream, params: Params) -> VoiceId {
        let id = self.new_id();
        self.pending.push(Command::PlayStream {
            id,
            stream: stream.clone(),
            params,
        });
        id
    }

    /// Decode a whole audio file (WAV, FLAC, OGG Vorbis, MP3, AIFF) at the mixer's rate: for
    /// effects and short clips. Do it at load time; it reads the file and resamples.
    #[cfg(feature = "decode")]
    pub fn load(
        &self,
        path: impl AsRef<std::path::Path>,
    ) -> Result<Sound, crate::decode::DecodeError> {
        crate::decode::load_at(path, self.rate)
    }

    /// Open a file to stream (decoded about two seconds ahead on a worker thread): for
    /// music. `loop_from`: seconds to continue from when it ends (`None` = play once).
    #[cfg(feature = "decode")]
    pub fn stream_file(
        &self,
        path: impl AsRef<std::path::Path>,
        loop_from: Option<f32>,
    ) -> Result<Stream, crate::decode::DecodeError> {
        Stream::file(path, self.rate, loop_from, 2.0)
    }

    /// Play `song` as the music, crossfading from what's playing over `fade` seconds (0 =
    /// cut). It's prepared here, at the mixer's rate (drums are rendered), so call this at a
    /// calm moment, not every frame.
    pub fn music(&mut self, song: &Song, fade: f32) {
        self.send_song(song, fade, false);
    }

    /// As [`Audio::music`], but the change waits for the current song's next bar line, so
    /// the music keeps its beat.
    pub fn music_at_bar(&mut self, song: &Song, fade: f32) {
        self.send_song(song, fade, true);
    }

    fn send_song(&mut self, song: &Song, fade: f32, at_bar: bool) {
        self.stop_music_stream(fade);
        self.song = Some(song.clone());
        self.pending.push(Command::Music(MusicCommand::Play {
            song: SongRef(Arc::new(song.compile(self.rate))),
            fade,
            at_bar,
        }));
    }

    /// Play a stream (a music file: see [`Audio::stream_file`]) as the music, fading out
    /// whatever music played and fading the stream in over `fade` seconds.
    pub fn music_stream(&mut self, stream: &Stream, fade: f32) {
        self.stop_music_stream(fade);
        if self.song.take().is_some() {
            self.pending.push(Command::Music(MusicCommand::Stop {
                fade,
                at_bar: false,
            }));
        }
        let id = self.play_stream(
            stream,
            Params {
                bus: Bus::Music,
                volume: 0.0,
                priority: 255,
                ..Default::default()
            },
        );
        self.set(id, Tween::volume(1.0, fade));
        self.music_stream = Some(id);
    }

    fn stop_music_stream(&mut self, fade: f32) {
        if let Some(id) = self.music_stream.take() {
            self.stop(id, fade);
        }
    }

    /// Fade the music out (songs and music streams).
    pub fn stop_music(&mut self, fade: f32) {
        self.stop_music_stream(fade);
        self.song = None;
        self.pending.push(Command::Music(MusicCommand::Stop {
            fade,
            at_bar: false,
        }));
    }

    /// Which music layers play: 0 (calm, only layer-0 tracks) to 3 (everything). Changes
    /// happen on the next bar line, fading over a beat.
    pub fn set_intensity(&mut self, level: u8) {
        let level = level.min(3);
        if level != self.intensity {
            self.intensity = level;
            self.pending
                .push(Command::Music(MusicCommand::Intensity(level)));
        }
    }

    /// The music intensity last set.
    pub fn intensity(&self) -> u8 {
        self.intensity
    }

    /// Fade voice `id` out over `fade` seconds.
    pub fn stop(&mut self, id: VoiceId, fade: f32) {
        self.pending.push(Command::Stop { id, fade });
    }

    /// Change a playing voice smoothly.
    pub fn set(&mut self, id: VoiceId, tween: Tween) {
        self.pending.push(Command::Set { id, tween });
    }

    /// Fade every voice out.
    pub fn stop_all(&mut self, fade: f32) {
        self.pending.push(Command::StopAll { fade });
    }

    /// Set a bus's volume over `seconds`.
    pub fn bus_volume(&mut self, bus: Bus, volume: f32, seconds: f32) {
        self.mix.bus_volume[bus.index()] = volume;
        self.pending.push(Command::BusVolume {
            bus,
            volume,
            seconds,
        });
    }

    /// Play `sound` at a place in the world, heard from the [`Listener`]: quieter with
    /// distance, panned by direction, muffled by `spatial.occlusion`.
    pub fn play_at(&mut self, sound: &Sound, spatial: Spatial) -> VoiceId {
        self.play_with(
            sound,
            Params {
                spatial: Some(spatial),
                ..Default::default()
            },
        )
    }

    /// Move a positional voice (a moving source: a projectile, a creature).
    pub fn set_position(&mut self, id: VoiceId, pos: Vec2) {
        self.pending.push(Command::Position { id, pos });
    }

    /// Change how muffled a positional voice is (0 clear … 1 behind thick walls).
    pub fn set_occlusion(&mut self, id: VoiceId, amount: f32, seconds: f32) {
        self.pending.push(Command::Occlusion {
            id,
            amount,
            seconds,
        });
    }

    /// Reverb settings (room size, damping, level). Sounds reach it through
    /// `Params::reverb` or [`Audio::bus_reverb`].
    pub fn set_reverb(&mut self, settings: ReverbSettings) {
        self.mix.reverb = settings;
        self.pending.push(Command::Reverb(settings));
    }

    /// Send a whole bus to the reverb (0..1).
    pub fn bus_reverb(&mut self, bus: Bus, send: f32) {
        self.mix.bus_reverb[bus.index()] = send;
        self.pending.push(Command::BusReverb { bus, send });
    }

    /// Low-pass a whole bus (for a pause menu or underwater: 20000 Hz or more opens it),
    /// gliding over `seconds`.
    pub fn bus_filter(&mut self, bus: Bus, cutoff: f32, seconds: f32) {
        self.mix.bus_filter[bus.index()] = cutoff;
        self.pending.push(Command::BusFilter {
            bus,
            cutoff,
            seconds,
        });
    }

    /// Echo on a bus: `time` seconds (up to 1), `feedback` 0..0.95, `mix` the echo level (0
    /// = off).
    pub fn bus_delay(&mut self, bus: Bus, time: f32, feedback: f32, mix: f32) {
        self.mix.bus_delay[bus.index()] = (time, feedback, mix);
        self.pending.push(Command::BusDelay {
            bus,
            time,
            feedback,
            mix,
        });
    }

    /// Duck the music under loud effects (amount 0 turns it off).
    pub fn set_ducking(&mut self, settings: DuckSettings) {
        self.mix.ducking = settings;
        self.pending.push(Command::Ducking(settings));
    }

    /// The master limiter's ceiling (`None` turns it off; on by default at
    /// [`DEFAULT_CEILING`], so loud moments never clip).
    pub fn set_limiter(&mut self, ceiling: Option<f32>) {
        self.mix.limiter = ceiling;
        self.pending.push(Command::Limiter(ceiling));
    }

    /// The master volume (0..; 1 = unchanged).
    pub fn master(&self) -> f32 {
        self.master
    }

    /// Set the master volume.
    pub fn set_master(&mut self, volume: f32) {
        self.master = if volume.is_finite() {
            volume.max(0.0)
        } else {
            1.0
        };
    }

    /// Whether sound is muted.
    pub fn muted(&self) -> bool {
        self.muted
    }

    /// Mute or unmute everything (loops keep their place, so unmuting resumes them).
    pub fn set_muted(&mut self, muted: bool) {
        self.muted = muted;
    }

    /// Where the player hears from.
    pub fn listener(&self) -> Listener {
        self.listener
    }

    /// Move the listener (positional voices follow).
    pub fn set_listener(&mut self, listener: Listener) {
        if listener != self.listener {
            self.pending.push(Command::Listener(listener));
        }
        self.listener = listener;
    }

    /// The mixer's sample rate.
    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// The output in use ("silent" if none).
    pub fn output_name(&self) -> &str {
        &self.output
    }

    /// Whether sound actually comes out of a device.
    pub fn audible(&self) -> bool {
        self.audible
    }

    /// From a play call to hearing it, at most: a game frame (commands are sent once per
    /// frame), the mixer's block and look-ahead, and the device's own latency (once the
    /// device has reported it; `None` before that or with no device).
    pub fn latency(&self) -> Option<Duration> {
        self.device_latency.map(|d| d + self.mix_latency)
    }

    /// The device's latency alone (its buffer plus the system's delay), once known.
    pub fn device_latency(&self) -> Option<Duration> {
        self.device_latency
    }

    /// Counters.
    pub fn stats(&self) -> AudioStats {
        self.stats
    }

    /// Commands waiting for the end of the frame.
    pub fn pending(&self) -> &[Command] {
        &self.pending
    }

    /// Send what's queued (the plugin does this in `Stage::Last`). Plays that don't fit in
    /// the ring are dropped and counted; other commands wait for the next frame, so a stop
    /// or volume change is never lost.
    pub fn flush(&mut self) {
        let effective = if self.muted || self.suppressed {
            0.0
        } else {
            self.master
        };
        if effective != self.applied_master {
            // a fast replay mutes at once (its first sounds may come within a few frames);
            // the player's own mute and volume changes glide
            let seconds = if self.suppressed { 0.005 } else { 0.05 };
            self.pending.push(Command::MasterVolume {
                volume: effective,
                seconds,
            });
            self.applied_master = effective;
        }
        let Some(sender) = &mut self.sender else {
            self.pending.clear();
            return;
        };
        sender.collect();
        let mut kept = 0;
        for i in 0..self.pending.len() {
            let cmd = std::mem::replace(&mut self.pending[i], Command::StopAll { fade: 0.0 });
            match sender.send(cmd) {
                Ok(()) => self.stats.sent += 1,
                Err(Command::Play { .. } | Command::PlayStream { .. }) => self.stats.dropped += 1,
                Err(other) => {
                    self.pending[kept] = other;
                    kept += 1;
                }
            }
        }
        self.pending.truncate(kept);
    }

    /// Give a fresh mixer the mix as it was (only what differs from a new mixer's).
    fn resend_mix(&mut self) {
        let m = self.mix;
        let fresh = MixSettings::default();
        self.pending.push(Command::Listener(self.listener));
        self.pending.push(Command::Limiter(m.limiter));
        if m.reverb != fresh.reverb {
            self.pending.push(Command::Reverb(m.reverb));
        }
        if m.ducking != fresh.ducking {
            self.pending.push(Command::Ducking(m.ducking));
        }
        for bus in Bus::ALL {
            let b = bus.index();
            if m.bus_volume[b] != 1.0 {
                self.pending.push(Command::BusVolume {
                    bus,
                    volume: m.bus_volume[b],
                    seconds: 0.0,
                });
            }
            if m.bus_filter[b] != fresh.bus_filter[b] {
                self.pending.push(Command::BusFilter {
                    bus,
                    cutoff: m.bus_filter[b],
                    seconds: 0.0,
                });
            }
            if m.bus_reverb[b] != 0.0 {
                self.pending.push(Command::BusReverb {
                    bus,
                    send: m.bus_reverb[b],
                });
            }
            let (time, feedback, mix) = m.bus_delay[b];
            if mix != 0.0 {
                self.pending.push(Command::BusDelay {
                    bus,
                    time,
                    feedback,
                    mix,
                });
            }
        }
    }

    fn connect(&mut self, sender: Sender, output: &dyn AudioOutput) {
        self.rate = sender.rate();
        self.sender = Some(sender);
        self.output = output.name();
        self.audible = output.audible();
        // the mixer's block, plus the limiter's look-ahead (1.5 ms)
        self.mix_latency = Duration::from_secs_f64(
            (crate::mixer::BLOCK as f64) / f64::from(self.rate.max(1)) + 0.0015,
        );
        // a fresh mixer starts at full volume, with no music: resume the song (at this
        // output's rate) and the intensity
        self.applied_master = 1.0;
        self.music_stream = None;
        self.resend_mix();
        if self.intensity != 0 {
            self.pending
                .push(Command::Music(MusicCommand::Intensity(self.intensity)));
        }
        if let Some(song) = self.song.clone() {
            self.send_song(&song, 0.5, false);
        }
    }
}

/// The output and how to rebuild its mixer (a resource the plugin owns).
struct AudioDriver {
    output: Box<dyn AudioOutput>,
    voices: usize,
    capacity: usize,
    retry_at: Option<Duration>,
    backoff: Duration,
}

impl AudioDriver {
    /// Start `output` with a fresh mixer; on failure fall back to silence.
    fn start(&mut self, audio: &mut Audio) {
        let mixer = Mixer::new(self.output.rate(), self.voices);
        let (sender, renderer) = channel(mixer, self.capacity);
        match self.output.start(renderer) {
            Ok(()) => {
                log::info!("audio: {}", self.output.name());
                audio.connect(sender, &*self.output);
            }
            Err(e) => {
                log::warn!(
                    "audio: {} failed ({e}); continuing silently",
                    self.output.name()
                );
                self.output = Box::new(NullOutput::new());
                let mixer = Mixer::new(self.output.rate(), self.voices);
                let (sender, renderer) = channel(mixer, self.capacity);
                let _ = self.output.start(renderer);
                audio.connect(sender, &*self.output);
            }
        }
    }
}

/// Adds sound to an app: an [`Audio`] resource whose commands go to `output` at the end of
/// every frame.
///
/// - The mix runs on the output's thread; this side never blocks on it.
/// - If the output fails to start, the game continues silently (logged).
/// - If a device is lost mid-run, it is reopened with a growing pause (1 s, 2 s, … 10 s);
///   sounds playing at the time are lost, new ones play once it's back.
/// - During a replay at any speed other than 1×, sound is muted.
pub struct AudioPlugin {
    output: RefCell<Option<Box<dyn AudioOutput>>>,
    voices: usize,
    capacity: usize,
}

impl AudioPlugin {
    /// Sound through `output`.
    pub fn new(output: impl AudioOutput) -> AudioPlugin {
        AudioPlugin::boxed(Box::new(output))
    }

    /// Sound through a boxed output.
    pub fn boxed(output: Box<dyn AudioOutput>) -> AudioPlugin {
        AudioPlugin {
            output: RefCell::new(Some(output)),
            voices: 64,
            capacity: 1024,
        }
    }

    /// No sound (the `Audio` resource still works, so game code needs no special case).
    pub fn silent() -> AudioPlugin {
        AudioPlugin::new(NullOutput::new())
    }

    /// The voice pool's size (default 64).
    pub fn voices(mut self, n: usize) -> AudioPlugin {
        self.voices = n.max(1);
        self
    }

    /// Commands in flight per frame (default 1024).
    pub fn capacity(mut self, n: usize) -> AudioPlugin {
        self.capacity = n.max(1);
        self
    }
}

impl Plugin for AudioPlugin {
    fn build(&self, app: &mut App) {
        let output = self
            .output
            .borrow_mut()
            .take()
            .unwrap_or_else(|| Box::new(NullOutput::new()));
        let mut audio = Audio::new(output.rate());
        let mut driver = AudioDriver {
            output,
            voices: self.voices,
            capacity: self.capacity,
            retry_at: None,
            backoff: Duration::from_secs(1),
        };
        driver.start(&mut audio);
        app.insert_resource(audio);
        app.insert_resource(driver);
        app.add_system(Stage::Last, audio_frame);
    }
}

/// End of frame: mute fast replays, send commands, keep the output alive.
fn audio_frame(w: &mut World) {
    let (dt, now) = {
        let t = w.resource::<Time>();
        (t.delta, t.elapsed)
    };
    let replaying_fast = match (
        w.get_resource::<ReplayStatus>(),
        w.get_resource::<ReplayOptions>(),
    ) {
        (Some(s), Some(o)) => !s.finished && o.speed != 1.0,
        _ => false,
    };
    let mut audio = w.resource_mut::<Audio>();
    let mut driver = w.resource_mut::<AudioDriver>();
    audio.suppressed = replaying_fast;
    if let Some(at) = driver.retry_at {
        if now >= at {
            driver.retry_at = None;
            audio.stats.restarts += 1;
            driver.start(&mut audio);
        } else {
            audio.pending.clear();
            return;
        }
    }
    audio.flush();
    audio.device_latency = driver.output.latency();
    if let Pump::Lost(why) = driver.output.pump(dt) {
        log::warn!(
            "audio: output lost ({why}); retrying in {:?}",
            driver.backoff
        );
        audio.sender = None;
        driver.retry_at = Some(now + driver.backoff);
        driver.backoff = (driver.backoff * 2).min(Duration::from_secs(10));
    }
}
