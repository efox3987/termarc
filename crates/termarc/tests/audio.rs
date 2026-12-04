//! Sound in an app: the plugin, outputs, muting, fast replays, full rings, lost devices.
#![allow(missing_docs)]

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use termarc::audio::{
    AudioOutput, AudioPlugin, Bus, Capture, Captured, Command, Params, Pump, Renderer, Sound,
    VoiceId, analysis, render_offline,
};
use termarc::prelude::*;

const RATE: u32 = 48_000;

fn tone(freq: f32, seconds: f32) -> Sound {
    Sound::from_fn(RATE, seconds, |t| {
        0.4 * (2.0 * std::f32::consts::PI * freq * t).sin()
    })
    .named("tone")
}

/// Play the captured log offline: the device-side result must be exactly what the pure
/// mixer gives for the same commands at the same frames.
fn offline(c: &Captured) -> Vec<f32> {
    let cmds: Vec<(u64, Command)> = c.log.iter().map(|l| (l.frame, l.command.clone())).collect();
    render_offline(RATE, 64, &cmds, c.frames())
}

fn app_with(output: impl AudioOutput) -> (App, ManualClock) {
    let clock = ManualClock::new();
    let app = App::headless(20, 5)
        .clock(clock.clone())
        .with_plugin(AudioPlugin::new(output));
    (app, clock)
}

fn step(app: &mut App, clock: &ManualClock, n: usize, ms: u64) {
    for _ in 0..n {
        clock.advance(Duration::from_millis(ms));
        app.step().unwrap();
    }
}

#[test]
fn a_game_plays_through_the_plugin_exactly_as_offline() {
    let cap = Capture::new(RATE);
    let heard = cap.handle();
    let (mut app, clock) = app_with(cap);
    let s = tone(440.0, 0.2);
    app.add_system(Stage::Update, move |w: &mut World| {
        let frame = w.resource::<Time>().frame;
        let mut a = w.resource_mut::<Audio>();
        if frame % 7 == 1 {
            a.play_with(
                &s,
                Params {
                    pan: (frame as f32 * 0.37).sin(),
                    ..Default::default()
                },
            );
        }
        if frame == 30 {
            a.bus_volume(Bus::Sfx, 0.5, 0.1);
        }
    });
    // uneven frame times: the capture carries rounding over, so no sample is lost
    for ms in [16, 17, 9, 33, 16, 5, 21].iter().cycle().take(60) {
        clock.advance(Duration::from_millis(*ms));
        app.step().unwrap();
    }
    let c = heard.lock().unwrap();
    // the first frame starts the clock (its delta is 0), so the first 16 ms aren't owed
    let total_ms: u64 = [16u64, 17, 9, 33, 16, 5, 21]
        .iter()
        .cycle()
        .take(60)
        .sum::<u64>()
        - 16;
    assert!(
        (c.frames() as i64 - (total_ms * 48) as i64).abs() <= 1,
        "every millisecond rendered: {} vs {}",
        c.frames(),
        total_ms * 48
    );
    assert!(c.played().len() >= 8 && c.played().iter().all(|n| *n == "tone"));
    assert!(analysis::rms(&c.samples) > 0.05, "something was heard");
    assert_eq!(c.samples, offline(&c), "bit-identical to the offline mixer");
}

#[test]
fn ids_are_handed_out_without_waiting() {
    let (mut app, clock) = app_with(Capture::new(RATE));
    let a = app
        .world_mut()
        .resource_mut::<Audio>()
        .play(&tone(300.0, 1.0));
    let b = app
        .world_mut()
        .resource_mut::<Audio>()
        .play(&tone(300.0, 1.0));
    assert_ne!(a, b);
    step(&mut app, &clock, 1, 16);
    assert!(app.world().resource::<Audio>().pending().is_empty());
    // the two plays, plus the listener and limiter every fresh mixer is given
    assert_eq!(app.world().resource::<Audio>().stats().sent, 4);
}

#[test]
fn muting_silences_and_unmuting_resumes_loops() {
    let cap = Capture::new(RATE);
    let heard = cap.handle();
    let (mut app, clock) = app_with(cap);
    let looped = Params {
        looped: true,
        ..Default::default()
    };
    app.world_mut()
        .resource_mut::<Audio>()
        .play_with(&tone(500.0, 0.25), looped);
    step(&mut app, &clock, 10, 20);
    app.world_mut().resource_mut::<Audio>().set_muted(true);
    step(&mut app, &clock, 10, 20);
    app.world_mut().resource_mut::<Audio>().set_muted(false);
    step(&mut app, &clock, 10, 20);
    let c = heard.lock().unwrap();
    let l = analysis::channel(&c.samples, 0);
    let ms = |m: usize| m * 48;
    // the first frame starts the clock, so the mute lands at 180 ms and the unmute at 380
    assert!(analysis::rms(&l[ms(20)..ms(170)]) > 0.1);
    assert!(
        analysis::peak(&l[ms(235)..ms(375)]) == 0.0,
        "muted (after the 50 ms fade)"
    );
    assert!(
        analysis::rms(&l[ms(440)..ms(570)]) > 0.1,
        "the loop resumed"
    );
}

#[test]
fn a_full_ring_drops_plays_but_never_stops() {
    let cap = Capture::new(RATE);
    let heard = cap.handle();
    let clock = ManualClock::new();
    let mut app = App::headless(20, 5)
        .clock(clock.clone())
        .with_plugin(AudioPlugin::new(cap).capacity(8));
    let s = tone(200.0, 5.0);
    let first = app.world_mut().resource_mut::<Audio>().play(&s);
    step(&mut app, &clock, 1, 16);
    {
        let mut a = app.world_mut().resource_mut::<Audio>();
        for _ in 0..50 {
            a.play(&s);
        }
        a.stop(first, 0.0);
    }
    step(&mut app, &clock, 1, 16);
    let stats = app.world().resource::<Audio>().stats();
    assert!(stats.dropped >= 40, "{stats:?}");
    // the stop didn't fit this frame either; it's delivered next frame, not lost
    step(&mut app, &clock, 2, 16);
    let c = heard.lock().unwrap();
    assert!(
        c.log.iter().any(|l| l.command
            == Command::Stop {
                id: first,
                fade: 0.0
            }),
        "the stop arrived"
    );
}

/// An output that fails to start.
struct Broken;
impl AudioOutput for Broken {
    fn rate(&self) -> u32 {
        44_100
    }
    fn name(&self) -> String {
        "broken".into()
    }
    fn start(&mut self, _: Renderer) -> Result<(), String> {
        Err("no such device".into())
    }
    fn pump(&mut self, _: Duration) -> Pump {
        Pump::Ok
    }
}

#[test]
fn a_failed_output_falls_back_to_silence() {
    let (mut app, clock) = app_with(Broken);
    assert_eq!(app.world().resource::<Audio>().output_name(), "silent");
    app.world_mut()
        .resource_mut::<Audio>()
        .play(&tone(300.0, 0.1));
    step(&mut app, &clock, 3, 16);
}

/// An output that loses its device once, at the 5th frame.
struct Flaky {
    starts: Rc<Cell<u32>>,
    pumps: u32,
}
impl AudioOutput for Flaky {
    fn rate(&self) -> u32 {
        RATE
    }
    fn name(&self) -> String {
        "flaky".into()
    }
    fn start(&mut self, _: Renderer) -> Result<(), String> {
        self.starts.set(self.starts.get() + 1);
        Ok(())
    }
    fn pump(&mut self, _: Duration) -> Pump {
        self.pumps += 1;
        if self.pumps == 5 {
            Pump::Lost("unplugged".into())
        } else {
            Pump::Ok
        }
    }
}

#[test]
fn a_lost_device_is_reopened_after_a_pause() {
    let starts = Rc::new(Cell::new(0));
    let (mut app, clock) = app_with(Flaky {
        starts: starts.clone(),
        pumps: 0,
    });
    assert_eq!(starts.get(), 1);
    step(&mut app, &clock, 5, 100);
    // lost: sounds queued meanwhile go nowhere, and nothing blocks
    for _ in 0..5 {
        app.world_mut()
            .resource_mut::<Audio>()
            .play(&tone(300.0, 0.1));
        step(&mut app, &clock, 1, 100);
    }
    assert_eq!(starts.get(), 1, "waiting out the 1 s pause");
    step(&mut app, &clock, 6, 100);
    assert_eq!(starts.get(), 2, "reopened");
    assert_eq!(app.world().resource::<Audio>().stats().restarts, 1);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Act {
    Beep,
}

fn beeper(app: App) -> App {
    let s = tone(660.0, 0.05).named("beep");
    let mut app = app
        .with_actions(ActionMap::new().with('b', Act::Beep))
        .with_resource(0u32)
        .checksum(|w| u64::from(*w.resource::<u32>()));
    app.add_system(Stage::Update, move |w: &mut World| {
        if w.resource::<ActionState<Act>>().just_triggered(Act::Beep) {
            *w.resource_mut::<u32>() += 1;
            w.resource_mut::<Audio>().play(&s);
        }
    });
    app
}

#[test]
fn replays_verify_with_sound_and_fast_ones_are_muted() {
    // record with sound on
    let clock = ManualClock::new();
    let mut app = beeper(
        App::headless(20, 5)
            .record()
            .clock(clock.clone())
            .with_plugin(AudioPlugin::new(Capture::new(RATE))),
    );
    app.step().unwrap();
    for i in 0..60 {
        if i % 10 == 3 {
            app.backend_mut::<HeadlessBackend>().unwrap().push_key('b');
        }
        clock.advance(Duration::from_millis(16));
        app.step().unwrap();
    }
    let rec = app.recording().unwrap().clone();
    assert_eq!(*app.world().resource::<u32>(), 6);
    for speed in [1.0, 0.0, 4.0] {
        let cap = Capture::new(RATE);
        let heard = cap.handle();
        let mut app = beeper(
            App::headless(20, 5)
                .clock(ManualClock::new())
                .replay(
                    rec.clone(),
                    ReplayOptions {
                        speed,
                        ..Default::default()
                    },
                )
                .with_plugin(AudioPlugin::new(cap)),
        );
        app.step_until(10_000, |a| {
            a.world()
                .get_resource::<ReplayStatus>()
                .is_some_and(|s| s.finished)
        })
        .unwrap();
        let status = *app.world().resource::<ReplayStatus>();
        assert_eq!(
            status.diverged_at, None,
            "speed {speed}: sound never touches game state"
        );
        assert_eq!(*app.world().resource::<u32>(), 6);
        let c = heard.lock().unwrap();
        assert_eq!(
            c.played().iter().filter(|n| **n == "beep").count(),
            6,
            "speed {speed}"
        );
        let loud = analysis::peak(&c.samples) > 0.0;
        assert_eq!(loud, speed == 1.0, "speed {speed}: muted unless 1×");
    }
}

#[test]
fn the_default_output_respects_termarc_audio_off() {
    // SAFETY: tests in this binary don't read TERMARC_AUDIO concurrently except this one
    unsafe { std::env::set_var("TERMARC_AUDIO", "off") };
    assert_eq!(termarc::audio::default_output().name(), "silent");
    unsafe { std::env::remove_var("TERMARC_AUDIO") };
    let _ = VoiceId(0);
}

#[test]
fn music_plays_through_the_plugin() {
    use termarc::audio::{MusicCommand, Song};
    let cap = Capture::new(RATE);
    let heard = cap.handle();
    let (mut app, clock) = app_with(cap);
    let song = Song::parse(
        "instrument a triangle sustain=1 volume=0.4\ntrack t a\npattern p 4\n  t: A4 - - -\norder p\nloop 0\n",
    )
    .unwrap();
    {
        let mut a = app.world_mut().resource_mut::<Audio>();
        a.music(&song, 0.0);
        a.set_intensity(2);
        a.set_intensity(2); // unchanged: not sent again
    }
    step(&mut app, &clock, 30, 16);
    let c = heard.lock().unwrap();
    let music: Vec<_> = c
        .log
        .iter()
        .filter_map(|l| match &l.command {
            Command::Music(m) => Some(m.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(music.len(), 2, "{music:?}");
    assert!(matches!(music[0], MusicCommand::Play { .. }));
    assert_eq!(music[1], MusicCommand::Intensity(2));
    let l = analysis::channel(&c.samples, 0);
    assert!((analysis::dominant(&l[2_000..20_000], RATE, 300.0, 600.0, 1.0) - 440.0).abs() <= 2.0);
    assert_eq!(app.world().resource::<Audio>().intensity(), 2);
}

/// A capture that loses its device once, at the 3rd frame.
struct LosableCapture {
    inner: Capture,
    pumps: u32,
}
impl AudioOutput for LosableCapture {
    fn rate(&self) -> u32 {
        RATE
    }
    fn name(&self) -> String {
        "losable".into()
    }
    fn start(&mut self, r: Renderer) -> Result<(), String> {
        self.inner.start(r)
    }
    fn pump(&mut self, dt: Duration) -> Pump {
        self.pumps += 1;
        if self.pumps == 3 {
            Pump::Lost("unplugged".into())
        } else {
            self.inner.pump(dt)
        }
    }
}

#[test]
fn the_limiter_is_on_and_settings_survive_a_restart() {
    use termarc::audio::{DEFAULT_CEILING, ReverbSettings};
    let inner = Capture::new(RATE);
    let heard = inner.handle();
    let (mut app, clock) = app_with(LosableCapture { inner, pumps: 0 });
    {
        let mut a = app.world_mut().resource_mut::<Audio>();
        a.bus_volume(Bus::Music, 0.5, 0.0);
        a.bus_filter(Bus::Sfx, 800.0, 0.0);
        a.set_reverb(ReverbSettings {
            room: 0.9,
            ..Default::default()
        });
    }
    step(&mut app, &clock, 25, 100);
    assert_eq!(app.world().resource::<Audio>().stats().restarts, 1);
    let c = heard.lock().unwrap();
    let count = |want: &Command| c.log.iter().filter(|l| &l.command == want).count();
    assert_eq!(
        count(&Command::Limiter(Some(DEFAULT_CEILING))),
        2,
        "on at start and after the restart"
    );
    assert_eq!(
        count(&Command::BusVolume {
            bus: Bus::Music,
            volume: 0.5,
            seconds: 0.0
        }),
        2
    );
    assert_eq!(
        count(&Command::BusFilter {
            bus: Bus::Sfx,
            cutoff: 800.0,
            seconds: 0.0
        }),
        2
    );
    assert_eq!(
        count(&Command::Reverb(ReverbSettings {
            room: 0.9,
            ..Default::default()
        })),
        2
    );
}

/// A device that comes back at a different rate after being lost (a USB interface swapped
/// for the speakers), and reports a latency once running.
struct RateChanger {
    rate: Rc<Cell<u32>>,
    pumps: u32,
    renderer: Option<Renderer>,
    heard: Rc<Cell<f32>>,
}
impl AudioOutput for RateChanger {
    fn rate(&self) -> u32 {
        self.rate.get()
    }
    fn name(&self) -> String {
        format!("changer at {}", self.rate.get())
    }
    fn start(&mut self, r: Renderer) -> Result<(), String> {
        self.renderer = Some(r);
        Ok(())
    }
    fn pump(&mut self, dt: Duration) -> Pump {
        self.pumps += 1;
        if self.pumps == 4 {
            self.rate.set(44_100);
            return Pump::Lost("device changed".into());
        }
        if let Some(r) = &mut self.renderer {
            let frames = (dt.as_secs_f64() * f64::from(self.rate.get())) as usize;
            let mut out = vec![0.0; frames * 2];
            r.render(&mut out);
            self.heard.set(self.heard.get().max(analysis::peak(&out)));
            assert!(out.iter().all(|v| v.is_finite()));
        }
        Pump::Ok
    }
    fn latency(&self) -> Option<Duration> {
        self.renderer.as_ref().map(|_| Duration::from_millis(10))
    }
}

#[test]
fn a_device_back_at_another_rate_gets_a_mixer_at_that_rate() {
    let rate = Rc::new(Cell::new(48_000));
    let heard = Rc::new(Cell::new(0.0));
    let (mut app, clock) = app_with(RateChanger {
        rate: rate.clone(),
        pumps: 0,
        renderer: None,
        heard: heard.clone(),
    });
    // a looping sound made at 48 kHz, playing across the change
    let s = tone(440.0, 0.5);
    app.world_mut().resource_mut::<Audio>().play_with(
        &s,
        Params {
            looped: true,
            ..Default::default()
        },
    );
    step(&mut app, &clock, 2, 100);
    let (r0, lat) = {
        let a = app.world().resource::<Audio>();
        (
            a.rate(),
            a.latency().expect("the device reported its latency"),
        )
    };
    assert_eq!(r0, 48_000);
    assert!(
        lat > Duration::from_millis(10) && lat < Duration::from_millis(20),
        "{lat:?}"
    );
    step(&mut app, &clock, 20, 100);
    {
        let a = app.world().resource::<Audio>();
        assert_eq!(a.stats().restarts, 1);
        assert_eq!(
            a.rate(),
            44_100,
            "the new mixer runs at the device's new rate"
        );
        assert_eq!(a.output_name(), "changer at 44100");
    }
    // a sound made at 48 kHz still plays (resampled by pitch) on the 44.1 kHz mixer
    heard.set(0.0);
    app.world_mut().resource_mut::<Audio>().play(&s);
    step(&mut app, &clock, 3, 100);
    assert!(heard.get() > 0.3, "{}", heard.get());
}
