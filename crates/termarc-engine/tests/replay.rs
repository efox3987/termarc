//! Record a session, replay it, and get the same game.
#![allow(missing_docs)]

use std::time::Duration;
use termarc_core::{Rng, Size};
use termarc_ecs::World;
use termarc_engine::{
    ActionMap, ActionState, App, AppExit, HoldMode, Input, ManualClock, Recording, ReplayEnd,
    ReplayOptions, ReplayStatus, Stage, StateHash, Time, Viewport,
};
use termarc_input::{KeyCode, KeyEvent};
use termarc_render::HeadlessBackend;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Act {
    Thrust,
    Quit,
}

/// A tiny real-time game: thrust while held (fixed step), random wind (seeded RNG), and a
/// variable-step drift that uses `Time::delta`.
#[derive(Default, Clone, Copy, Debug, PartialEq)]
struct Ship {
    y: f32,
    vy: f32,
    drift: f32,
    thrust_steps: u32,
}

fn game(app: App, wind: f32) -> App {
    let mut app = app
        .with_actions(
            ActionMap::new()
                .with('w', Act::Thrust)
                .with(KeyCode::Esc, Act::Quit),
        )
        .with_resource(Ship::default())
        .with_resource(Rng::seed_from_u64(99))
        .with_resource(wind)
        .checksum(|w| {
            let s = *w.resource::<Ship>();
            StateHash::new()
                .f32(s.y)
                .f32(s.vy)
                .f32(s.drift)
                .u64(u64::from(s.thrust_steps))
                .finish()
        });
    app.add_system(Stage::FixedUpdate, |w: &mut World| {
        let thrust = w.resource::<ActionState<Act>>().held(Act::Thrust);
        let gust = w.resource_mut::<Rng>().next_f32() * *w.resource::<f32>();
        let mut s = w.resource_mut::<Ship>();
        s.vy += (if thrust { -60.0 } else { 40.0 } + gust) / 60.0;
        s.y += s.vy / 60.0;
        s.thrust_steps += u32::from(thrust);
    });
    app.add_system(Stage::Update, |w: &mut World| {
        let dt = w.resource::<Time>().delta.as_secs_f32();
        w.resource_mut::<Ship>().drift += dt * 3.0;
        if w.resource::<ActionState<Act>>().just_triggered(Act::Quit) {
            w.send_event(AppExit);
        }
    });
    app
}

/// Play a scripted session with uneven frame times on a backend that reports key releases.
fn play(app: App) -> App {
    let clock = ManualClock::new();
    let mut app = game(app.clock(clock.clone()), 30.0);
    app.step().unwrap();
    let frames: Vec<u64> = (0..240).map(|i| [16, 9, 23, 17, 3, 31][i % 6]).collect();
    for (i, ms) in frames.iter().enumerate() {
        assert!(i <= 201 || app.has_exited(), "Esc at 200 ends the session");
        clock.advance(Duration::from_millis(*ms));
        let b = app.backend_mut::<HeadlessBackend>().unwrap();
        match i {
            10 | 120 => {
                b.push_key('w');
            }
            60 | 170 => {
                b.push_key_up('w');
            }
            200 => {
                b.push_key(KeyCode::Esc);
            }
            _ => {}
        }
        app.step().unwrap();
    }
    app
}

fn replay(rec: Recording, wind: f32, opts: ReplayOptions) -> App {
    // a different backend size and no key releases: the recording's settings must win
    let backend = HeadlessBackend::new(10, 3).with_key_release(false);
    let clock = ManualClock::new();
    let mut app = game(
        App::new()
            .with_backend(backend)
            .clock(clock.clone())
            .replay(rec, opts),
        wind,
    );
    // the replay's own pacing is irrelevant: step with a frozen clock
    app.step_until(10_000, |a| {
        a.world()
            .get_resource::<ReplayStatus>()
            .is_some_and(|s| s.finished)
    })
    .unwrap();
    app
}

#[test]
fn replay_reproduces_the_session_exactly() {
    let recorded = play(App::headless(40, 12).record());
    let rec = recorded.recording().unwrap().clone();
    let original = *recorded.world().resource::<Ship>();
    assert!(
        original.thrust_steps > 50,
        "the ship thrusted: {original:?}"
    );
    assert_eq!(rec.viewport, Size::new(40, 12));
    assert_eq!(rec.hold_mode, HoldMode::Exact);
    assert!(rec.frames.iter().all(|f| f.checksum.is_some()));

    // through the text format, as a file would
    let rec = Recording::from_text(&rec.to_text()).unwrap();
    let app = replay(rec.clone(), 30.0, ReplayOptions::default());
    assert_eq!(
        *app.world().resource::<Ship>(),
        original,
        "bit-identical game state"
    );
    let status = *app.world().resource::<ReplayStatus>();
    assert_eq!(status.diverged_at, None);
    assert_eq!(
        (status.frame, status.total),
        (rec.frames.len(), rec.frames.len())
    );
    assert_eq!(app.world().resource::<Viewport>().size, Size::new(40, 12));
    assert_eq!(app.world().resource::<Input>().hold_mode(), HoldMode::Exact);
}

#[test]
fn recording_stops_with_the_quit_frame() {
    let app = play(App::headless(40, 12).record());
    let rec = app.recording().unwrap();
    // Esc pushed before frame 200 ends the session; later steps do nothing
    let last = rec.frames.last().unwrap();
    assert_eq!(
        last.events,
        vec![termarc_input::InputEvent::Key(KeyEvent::new(KeyCode::Esc))]
    );
}

#[test]
fn a_changed_game_is_caught_at_the_first_differing_frame() {
    let rec = play(App::headless(40, 12).record())
        .recording()
        .unwrap()
        .clone();
    let app = replay(rec, 31.0, ReplayOptions::default()); // stronger wind than recorded
    let status = *app.world().resource::<ReplayStatus>();
    // wind acts on the first fixed step: frame 0 has zero delta and frame 1 (16 ms) is just
    // short of a 1/60 s step, so frame 2 is the first to run physics
    assert_eq!(status.diverged_at, Some(2));
}

#[test]
fn continue_hands_control_back_without_a_time_jump() {
    let mut rec = play(App::headless(40, 12).record())
        .recording()
        .unwrap()
        .clone();
    rec.frames.truncate(100); // stop before the Esc
    let clock = ManualClock::new();
    clock.advance(Duration::from_secs(1000)); // the live clock is far from the recording's
    let opts = ReplayOptions {
        at_end: ReplayEnd::Continue,
        ..Default::default()
    };
    let mut app = game(
        App::headless(40, 12).clock(clock.clone()).replay(rec, opts),
        30.0,
    );
    for _ in 0..100 {
        app.step().unwrap();
    }
    assert!(app.world().resource::<ReplayStatus>().finished);
    let before = *app.world().resource::<Ship>();
    clock.advance(Duration::from_millis(16));
    app.step().unwrap();
    assert_eq!(
        app.world().resource::<Time>().delta,
        Duration::from_millis(16),
        "no jump"
    );
    // live input works again
    app.press('w');
    clock.advance(Duration::from_millis(100));
    app.step().unwrap();
    assert!(app.world().resource::<Ship>().thrust_steps > before.thrust_steps);
}

#[test]
fn backend_close_aborts_a_replay() {
    let rec = play(App::headless(40, 12).record())
        .recording()
        .unwrap()
        .clone();
    let mut app = game(
        App::headless(40, 12).replay(rec, ReplayOptions::default()),
        30.0,
    );
    for _ in 0..5 {
        app.step().unwrap();
    }
    app.press(KeyEvent::ctrl('c'));
    app.step().unwrap();
    assert_eq!(
        app.world().resource::<ReplayStatus>().frame,
        5,
        "stopped before replaying more"
    );
    assert!(app.run().is_ok(), "exits immediately");
}

#[test]
fn record_to_saves_on_exit_and_on_panic() {
    let dir = std::env::temp_dir().join(format!("termarc-replay-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    // normal exit through run(): the game quits on Esc
    let path = dir.join("run.replay");
    let mut app = game(App::headless(20, 5).record_to(&path), 30.0);
    app.set_recording_meta("seed", "99");
    let b = app.backend_mut::<HeadlessBackend>().unwrap();
    b.push_key('w');
    b.push_key(KeyCode::Esc);
    app.run().unwrap();
    let saved = Recording::load(&path).unwrap();
    assert_eq!(saved.meta("seed"), Some("99"));
    assert!(!saved.frames.is_empty());

    // a panicking system still leaves the recording behind
    let path = dir.join("panic.replay");
    let p2 = path.clone();
    let result = std::panic::catch_unwind(move || {
        let mut app = game(App::headless(20, 5).record_to(&p2), 30.0);
        app.add_system(Stage::Update, |w: &mut World| {
            if w.resource::<Time>().frame >= 3 {
                panic!("bug in frame 3");
            }
        });
        for _ in 0..10 {
            app.step().unwrap();
        }
    });
    assert!(result.is_err());
    let saved = Recording::load(&path).unwrap();
    assert_eq!(
        saved.frames.len(),
        3,
        "frames up to and including the crash"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn recording_and_replaying_together_is_rejected() {
    let rec = Recording::new(Size::new(10, 3), HoldMode::Repeat);
    let mut app = App::headless(10, 3)
        .record()
        .replay(rec, ReplayOptions::default());
    assert!(
        app.step()
            .unwrap_err()
            .to_string()
            .contains("record and replay")
    );
}

#[test]
fn empty_replay_just_exits() {
    let rec = Recording::new(Size::new(10, 3), HoldMode::Repeat);
    let app = App::headless(10, 3).replay(rec, ReplayOptions::default());
    assert!(app.run().is_ok());
}
