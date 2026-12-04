//! Where the mix goes: a sound device, nowhere, or a buffer for tests.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::realtime::{Logged, Renderer};

/// What an output says after [`AudioOutput::pump`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Pump {
    /// All well.
    Ok,
    /// The device went away (unplugged, changed): the renderer is lost; start again with a
    /// fresh one (after a pause).
    Lost(String),
}

/// A destination for the mix. `start` hands it the audio thread's end of the channel; a
/// device output moves it into its callback, others keep it and render from `pump`.
pub trait AudioOutput: 'static {
    /// The sample rate it wants the mixer to run at.
    fn rate(&self) -> u32;
    /// A short description for logs ("CoreAudio: MacBook Pro Speakers", "silent").
    fn name(&self) -> String;
    /// Begin playing from `renderer`.
    fn start(&mut self, renderer: Renderer) -> Result<(), String>;
    /// Called once per game frame with the frame's duration (device outputs check their
    /// health; offline outputs render this much).
    fn pump(&mut self, dt: Duration) -> Pump;
    /// Whether it actually makes sound (a real device).
    fn audible(&self) -> bool {
        false
    }
    /// How long from rendering a sample to hearing it (the device buffer plus the system's
    /// own delay), once known. Silent outputs have none.
    fn latency(&self) -> Option<Duration> {
        None
    }
}

/// Plays nothing: commands are discarded. For tests, CI, `--mute`, and machines without a
/// sound device.
#[derive(Debug, Default)]
pub struct NullOutput {
    renderer: Option<Renderer>,
}

impl NullOutput {
    /// A silent output.
    pub fn new() -> NullOutput {
        NullOutput::default()
    }
}

impl AudioOutput for NullOutput {
    fn rate(&self) -> u32 {
        crate::DEFAULT_RATE
    }
    fn name(&self) -> String {
        "silent".into()
    }
    fn start(&mut self, renderer: Renderer) -> Result<(), String> {
        self.renderer = Some(renderer);
        Ok(())
    }
    fn pump(&mut self, _dt: Duration) -> Pump {
        if let Some(r) = &mut self.renderer {
            r.discard();
        }
        Pump::Ok
    }
}

/// What a [`Capture`] has heard: every sample and every command, with the frame it took
/// effect at.
#[derive(Debug, Default)]
pub struct Captured {
    /// Interleaved stereo.
    pub samples: Vec<f32>,
    /// Commands in the order they were applied.
    pub log: Vec<Logged>,
}

impl Captured {
    /// Names of the sounds started, in order.
    pub fn played(&self) -> Vec<&'static str> {
        self.log
            .iter()
            .filter_map(|l| match &l.command {
                crate::Command::Play { sound, .. } => Some(sound.name()),
                _ => None,
            })
            .collect()
    }

    /// The frames rendered.
    pub fn frames(&self) -> usize {
        self.samples.len() / 2
    }
}

/// Renders the mix in step with the game clock into memory, synchronously: a game frame of
/// `dt` renders exactly `dt × rate` frames (rounding carried over), so with a manual clock
/// the result is deterministic. For tests and offline exports.
#[derive(Debug)]
pub struct Capture {
    rate: u32,
    renderer: Option<Renderer>,
    owed: f64,
    scratch: Vec<f32>,
    captured: Arc<Mutex<Captured>>,
}

impl Capture {
    /// A capture at `rate`; read what it heard through [`Capture::handle`].
    pub fn new(rate: u32) -> Capture {
        Capture {
            rate,
            renderer: None,
            owed: 0.0,
            scratch: Vec::new(),
            captured: Arc::default(),
        }
    }

    /// Shared access to the captured audio (keep it before handing the capture to a plugin).
    pub fn handle(&self) -> Arc<Mutex<Captured>> {
        self.captured.clone()
    }
}

impl AudioOutput for Capture {
    fn rate(&self) -> u32 {
        self.rate
    }
    fn name(&self) -> String {
        format!("capture at {} Hz", self.rate)
    }
    fn start(&mut self, renderer: Renderer) -> Result<(), String> {
        self.renderer = Some(renderer);
        Ok(())
    }
    fn pump(&mut self, dt: Duration) -> Pump {
        let Some(r) = &mut self.renderer else {
            return Pump::Ok;
        };
        self.owed += dt.as_secs_f64() * f64::from(self.rate);
        let frames = self.owed.floor() as usize;
        self.owed -= frames as f64;
        self.scratch.clear();
        self.scratch.resize(frames * 2, 0.0);
        let mut c = self.captured.lock().unwrap_or_else(|e| e.into_inner());
        let Captured { samples, log } = &mut *c;
        r.render_logged(&mut self.scratch, log);
        samples.extend_from_slice(&self.scratch);
        Pump::Ok
    }
}
