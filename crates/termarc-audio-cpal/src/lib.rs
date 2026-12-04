//! Sound-device output for `termarc-audio` through cpal (CoreAudio on macOS, ALSA or
//! PulseAudio on Linux, WASAPI on Windows). The only crate in termarc that knows about cpal.
//!
//! ```no_run
//! # use termarc_audio::AudioPlugin;
//! let plugin = match termarc_audio_cpal::CpalOutput::open() {
//!     Ok(out) => AudioPlugin::new(out),
//!     Err(_) => AudioPlugin::silent(),
//! };
//! ```

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};
use termarc_audio::{AudioOutput, Pump, Renderer};

/// The system's default output device.
pub struct CpalOutput {
    host: cpal::Host,
    device: cpal::Device,
    config: StreamConfig,
    format: SampleFormat,
    name: String,
    stream: Option<cpal::Stream>,
    lost: Arc<AtomicBool>,
    why: Arc<Mutex<String>>,
    /// The last callback's latency in nanoseconds (0 until the first callback).
    latency: Arc<AtomicU64>,
}

impl std::fmt::Debug for CpalOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CpalOutput")
            .field("name", &self.name)
            .field("rate", &self.config.sample_rate.0)
            .field("channels", &self.config.channels)
            .finish()
    }
}

/// Frames rendered per chunk inside the callback (the scratch buffer is this big).
const CHUNK: usize = 1024;

impl CpalOutput {
    /// Open the default output device at its preferred rate.
    pub fn open() -> Result<CpalOutput, String> {
        let host = cpal::default_host();
        let (device, config, format, name) = Self::pick(&host)?;
        Ok(CpalOutput {
            host,
            device,
            config,
            format,
            name,
            stream: None,
            lost: Arc::default(),
            why: Arc::default(),
            latency: Arc::default(),
        })
    }

    fn pick(
        host: &cpal::Host,
    ) -> Result<(cpal::Device, StreamConfig, SampleFormat, String), String> {
        let device = host
            .default_output_device()
            .ok_or_else(|| "no output device".to_string())?;
        let supported = device
            .default_output_config()
            .map_err(|e| format!("output config: {e}"))?;
        let format = supported.sample_format();
        let config: StreamConfig = supported.into();
        let name = format!(
            "{}: {} ({} Hz, {} ch)",
            host.id().name(),
            device.name().unwrap_or_else(|_| "unknown device".into()),
            config.sample_rate.0,
            config.channels
        );
        Ok((device, config, format, name))
    }

    /// Output channels.
    pub fn channels(&self) -> u16 {
        self.config.channels
    }

    fn build<T>(&self, mut renderer: Renderer) -> Result<cpal::Stream, String>
    where
        T: SizedSample + FromSample<f32>,
    {
        let channels = usize::from(self.config.channels);
        let mut scratch = vec![0.0f32; CHUNK * 2];
        let lost = self.lost.clone();
        let why = self.why.clone();
        let latency = self.latency.clone();
        let rate = f64::from(self.config.sample_rate.0);
        self.device
            .build_output_stream(
                &self.config,
                move |out: &mut [T], info: &cpal::OutputCallbackInfo| {
                    // this buffer's length, plus how far ahead of playback the callback runs
                    let ts = info.timestamp();
                    let ahead = ts.playback.duration_since(&ts.callback).unwrap_or_default();
                    let buffer = (out.len() / channels.max(1)) as f64 / rate;
                    let nanos = (buffer * 1e9) as u64 + ahead.as_nanos() as u64;
                    latency.store(nanos.max(1), Ordering::Relaxed);
                    // render in chunks of stereo, then spread over the device's channels
                    for frames in out.chunks_mut(CHUNK * channels) {
                        let n = frames.len() / channels;
                        let stereo = &mut scratch[..n * 2];
                        renderer.render(stereo);
                        for (f, dst) in frames.chunks_mut(channels).enumerate() {
                            let (l, r) = (stereo[f * 2], stereo[f * 2 + 1]);
                            match dst.len() {
                                1 => dst[0] = T::from_sample((l + r) * 0.5),
                                _ => {
                                    dst[0] = T::from_sample(l);
                                    dst[1] = T::from_sample(r);
                                    for d in &mut dst[2..] {
                                        *d = T::from_sample(0.0);
                                    }
                                }
                            }
                        }
                    }
                },
                move |e| {
                    if let Ok(mut w) = why.lock() {
                        *w = e.to_string();
                    }
                    lost.store(true, Ordering::Release);
                },
                None,
            )
            .map_err(|e| format!("open stream: {e}"))
    }
}

impl AudioOutput for CpalOutput {
    fn rate(&self) -> u32 {
        self.config.sample_rate.0
    }

    fn name(&self) -> String {
        self.name.clone()
    }

    fn audible(&self) -> bool {
        self.stream.is_some()
    }

    fn latency(&self) -> Option<std::time::Duration> {
        match self.latency.load(Ordering::Relaxed) {
            0 => None,
            n => Some(std::time::Duration::from_nanos(n)),
        }
    }

    fn start(&mut self, renderer: Renderer) -> Result<(), String> {
        self.stream = None;
        self.lost.store(false, Ordering::Release);
        let stream = match self.format {
            SampleFormat::F32 => self.build::<f32>(renderer),
            SampleFormat::I16 => self.build::<i16>(renderer),
            SampleFormat::U16 => self.build::<u16>(renderer),
            SampleFormat::I32 => self.build::<i32>(renderer),
            SampleFormat::F64 => self.build::<f64>(renderer),
            SampleFormat::I8 => self.build::<i8>(renderer),
            SampleFormat::U8 => self.build::<u8>(renderer),
            other => Err(format!("unsupported sample format {other}")),
        }?;
        stream.play().map_err(|e| format!("play: {e}"))?;
        self.stream = Some(stream);
        Ok(())
    }

    fn pump(&mut self, _dt: Duration) -> Pump {
        if !self.lost.load(Ordering::Acquire) {
            return Pump::Ok;
        }
        self.stream = None;
        let why = self.why.lock().map(|w| w.clone()).unwrap_or_default();
        // look for a (new) default device; its rate may differ, and the next start uses it
        if let Ok((device, config, format, name)) = Self::pick(&self.host) {
            self.device = device;
            self.config = config;
            self.format = format;
            self.name = name;
        }
        Pump::Lost(why)
    }
}
