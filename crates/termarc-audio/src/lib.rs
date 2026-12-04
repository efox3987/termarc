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

pub mod analysis;
mod mixer;
mod sound;
pub mod wav;

pub use mixer::{Bus, Command, Mixer, Params, Target, Tween, VoiceId, at_frame, render_offline};
pub use sound::{LoopRange, Sound};

/// The sample rate used when nothing else decides it (and by tests).
pub const DEFAULT_RATE: u32 = 48_000;
