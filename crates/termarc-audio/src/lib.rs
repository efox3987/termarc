//! Audio for termarc.
//!
//! The heart is [`Mixer`]: a pure, deterministic function from a stream of [`Command`]s to
//! stereo samples. The real-time path runs it on an audio thread; tests run it offline with
//! [`render_offline`], so every sound and mix can be checked sample by sample and the same
//! commands always give a bit-identical result.
//!
//! - [`Sound`]: decoded or synthesized samples, shared cheaply (`Arc`).
//! - [`Command`]: play, stop, retune, set bus volumes. Voices are named by [`VoiceId`]s the
//!   caller chooses, so playing never needs a reply from the audio thread.
//! - [`Mixer`]: a fixed pool of voices (pitch by resampling, equal-power pan, click-free
//!   starts and stops), mixed through [`Bus`]es into a master.
//!
//! Output is interleaved stereo `f32` at the mixer's sample rate.
//!
//! In a game, add [`AudioPlugin`] with an [`AudioOutput`] (a device from
//! `termarc-audio-cpal`, [`NullOutput`] for silence, [`Capture`] for tests) and call
//! [`Audio`]'s methods from systems.

pub mod analysis;
#[cfg(feature = "decode")]
pub mod decode;
mod effects;
mod mixer;
mod output;
mod plugin;
pub mod realtime;
mod sequencer;
mod sfx;
mod song;
mod sound;
pub mod spatial;
mod stream;
pub mod synth;
pub mod wav;

pub use effects::{DuckSettings, ReverbSettings};
pub use mixer::{
    Bus, Command, Mixer, Params, Retired, Target, Tween, VoiceId, at_frame, render_offline,
};
pub use output::{AudioOutput, Capture, Captured, NullOutput, Pump};
pub use plugin::{Audio, AudioPlugin, AudioStats, DEFAULT_CEILING};
pub use realtime::{Logged, Renderer, Sender};
pub use sequencer::{MusicCommand, MusicState};
pub use sfx::{Preset, Sfx, SfxError};
pub use song::{
    CompiledSong, Instrument, Note, Patch, Pattern, Song, SongError, SongRef, Track, parse_note,
};
pub use sound::{LoopRange, Sound};
pub use spatial::{Listener, Spatial};
pub use stream::{Feeder, Stream};

/// The sample rate used when nothing else decides it (and by tests).
pub const DEFAULT_RATE: u32 = 48_000;
