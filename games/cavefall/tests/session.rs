//! Whole sessions on generated caves, flown by a random pilot: invariants every frame,
//! bit-exact replays, and terminal bandwidth.
#![allow(missing_docs)]

use cavefall::ship::{Ship, tuning};
use cavefall::{GameState, Session};
use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use termarc::prelude::*;

const STEP: Duration = Duration::from_nanos(16_666_667);

/// A jittery random pilot: holds and releases keys for random stretches, sometimes pauses,
/// confirms screens, and latches the engine. Sends real key presses and releases.
struct Pilot {
    rng: Rng,
    held: Vec<char>,
}

impl Pilot {
    fn new(seed: u64) -> Pilot {
        Pilot {
            rng: Rng::seed_from_u64(seed),
            held: Vec::new(),
        }
    }
    fn act(&mut self, app: &mut App) {
        let state = *app.world().resource::<State<GameState>>().get();
        let mut press = Vec::new();
        let mut release = Vec::new();
        match state {
            GameState::Playing => {
                for k in ['w', 'a', 'd'] {
                    let holding = self.held.contains(&k);
                    let flip = if k == 'w' { 0.06 } else { 0.08 };
                    if self.rng.chance(flip) {
                        if holding {
                            self.held.retain(|h| *h != k);
                            release.push(k);
                        } else {
                            self.held.push(k);
                            press.push(KeyEvent::char(k));
                        }
                    }
                }
                if self.rng.chance(0.003) {
                    press.push(KeyEvent::char('p'));
                }
                if self.rng.chance(0.002) {
                    press.push(KeyEvent::char(' '));
                }
                if self.rng.chance(0.01) {
                    press.push(KeyEvent::char('f'));
                }
            }
            GameState::Paused => {
                if self.rng.chance(0.05) {
                    press.push(KeyEvent::char('p'));
                }
            }
            _ => {
                if self.rng.chance(0.05) {
                    press.push(KeyEvent::new(KeyCode::Enter));
                }
            }
        }
        if let Some(b) = app.backend_mut::<HeadlessBackend>() {
            for k in press {
                b.push_key(k);
            }
            for k in release {
                b.push_key_up(k);
            }
        } else {
            for k in press {
                app.press(k);
            }
            for k in release {
                app.send_input(InputEvent::KeyUp(KeyEvent::char(k)));
            }
        }
    }
}

fn check_invariants(app: &App, frame: usize) {
    let w = app.world();
    let state = *w.resource::<State<GameState>>().get();
    let ships: Vec<(RigidBody, Ship)> = w
        .query::<(&RigidBody, &Ship)>()
        .iter()
        .map(|(b, s)| (*b, *s))
        .collect();
    let session = *w.resource::<Session>();
    // pausing in the same frame as a crash stacks Paused over Crashed: no ship, timer frozen
    let crashed_below = w
        .resource::<State<GameState>>()
        .contains(&GameState::Crashed);
    match state {
        GameState::Paused if crashed_below => assert!(ships.is_empty(), "frame {frame}"),
        GameState::Playing | GameState::Paused | GameState::LevelComplete | GameState::Title => {
            assert_eq!(ships.len(), 1, "frame {frame}: one ship in {state:?}")
        }
        GameState::Crashed => assert!(ships.is_empty(), "frame {frame}: no ship while crashed"),
        GameState::GameOver => assert_eq!(session.lives, 0),
    }
    assert!(session.lives <= cavefall::START_LIVES);
    let t = w.resource::<Terrain>();
    for (b, s) in &ships {
        assert!(
            b.pos.is_finite() && b.vel.is_finite() && b.angle.is_finite(),
            "frame {frame}"
        );
        assert!(
            (0.0..=tuning::MAX_FUEL).contains(&s.fuel),
            "frame {frame}: fuel {}",
            s.fuel
        );
        assert!(
            t.bounds().contains(b.pos.floor_point()),
            "frame {frame}: ship left the cave at {:?}",
            b.pos
        );
        let buried = Rect::new(b.pos.x as i32 - 1, b.pos.y as i32 - 1, 3, 3)
            .points()
            .all(|p| t.is_solid(p));
        assert!(!buried, "frame {frame}: ship buried in rock at {:?}", b.pos);
    }
    let p = w.resource::<Particles>();
    assert!(p.len() <= p.capacity());
    // every miner is somewhere: waiting, aboard, rescued or lost
    let r = *w.resource::<cavefall::rescue::Rescue>();
    let waiting = w.query::<&cavefall::rescue::Miner>().iter().count() as u32;
    let aboard: u32 = ships.iter().map(|(_, s)| s.passengers).sum();
    assert!(aboard <= cavefall::rescue::CAPACITY);
    assert!(w.resource::<cavefall::Session>().lives <= cavefall::progress::MAX_LIVES);
    for (_, s) in &ships {
        assert!(s.charges <= cavefall::charges::MAX_CHARGES);
    }
    assert!(
        w.query::<&cavefall::charges::Charge>().iter().count() <= 64,
        "charges leak"
    );
    assert_eq!(
        waiting + aboard + r.rescued + r.lost,
        r.total,
        "frame {frame}: miners accounted for"
    );
}

fn soak(seed: u64, frames: usize) -> (u64, usize, usize) {
    let clock = ManualClock::new();
    let mut app = cavefall::configure(App::headless(80, 24).clock(clock.clone()), seed);
    let mut pilot = Pilot::new(seed);
    app.step().unwrap();
    let (mut crashes, mut last_lives) = (0, cavefall::START_LIVES);
    for frame in 0..frames {
        pilot.act(&mut app);
        clock.advance(STEP);
        app.step().unwrap();
        check_invariants(&app, frame);
        let lives = app.world().resource::<Session>().lives;
        if lives < last_lives {
            crashes += 1;
        }
        last_lives = lives;
    }
    (cavefall::checksum(app.world()), crashes, frames)
}

#[test]
fn random_pilots_keep_the_game_consistent() {
    let mut total_crashes = 0;
    for seed in 0..4 {
        let (_, crashes, _) = soak(seed, 1_500);
        total_crashes += crashes;
    }
    assert!(
        total_crashes > 0,
        "the pilots did crash at least once (the test exercised it)"
    );
}

#[test]
#[ignore = "long; run with --release -- --ignored"]
fn random_pilots_long_soak() {
    for seed in 0..40 {
        soak(seed, 6_000);
    }
}

#[test]
fn sessions_replay_bit_for_bit() {
    for seed in [11u64, 12] {
        let clock = ManualClock::new();
        let mut app =
            cavefall::configure(App::headless(80, 24).clock(clock.clone()).record(), seed);
        let mut pilot = Pilot::new(seed);
        app.step().unwrap();
        for _ in 0..1_200 {
            pilot.act(&mut app);
            clock.advance(STEP);
            app.step().unwrap();
        }
        let screen = app.screen().unwrap();
        let state = cavefall::checksum(app.world());
        let rec = Recording::from_text(&app.recording().unwrap().to_text()).unwrap();

        let mut replay = cavefall::configure(
            App::headless(80, 24).replay(rec, ReplayOptions::default()),
            seed,
        );
        replay
            .step_until(5_000, |a| {
                a.world()
                    .get_resource::<ReplayStatus>()
                    .is_some_and(|s| s.finished)
            })
            .unwrap();
        assert_eq!(
            replay.world().resource::<ReplayStatus>().diverged_at,
            None,
            "seed {seed}"
        );
        assert_eq!(cavefall::checksum(replay.world()), state);
        assert_eq!(replay.screen().unwrap(), screen);
    }
}

#[derive(Clone, Default)]
struct SharedBuf(Arc<Mutex<Vec<u8>>>);
impl Write for SharedBuf {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn terminal_bandwidth_stays_in_budget() {
    let buf = SharedBuf::default();
    let backend = termarc::term::TerminalBackend::virtual_terminal(
        buf.clone(),
        Size::new(80, 24),
        ColorDepth::TrueColor,
    )
    .with_keyboard_enhancement(true);
    let clock = ManualClock::new();
    let mut app = cavefall::configure(App::new().with_backend(backend).clock(clock.clone()), 4);
    let mut pilot = Pilot::new(4);
    app.step().unwrap();
    let mut sizes = Vec::new();
    for _ in 0..1_800 {
        pilot.act(&mut app);
        clock.advance(STEP);
        let before = buf.0.lock().unwrap().len();
        app.step().unwrap();
        sizes.push(buf.0.lock().unwrap().len() - before);
    }
    sizes.sort_unstable();
    let avg = sizes.iter().sum::<usize>() / sizes.len();
    let p95 = sizes[sizes.len() * 95 / 100];
    let max = *sizes.last().unwrap();
    eprintln!(
        "cavefall 80x24: average {avg} B/frame ({} KB/s), p95 {p95}, max {max}",
        avg * 60 / 1024
    );
    assert!(avg < 1_500, "average {avg} bytes/frame");
    assert!(p95 < 4_000, "95th percentile {p95} bytes/frame");
}

/// Every screen at every awkward terminal size, including resizes mid-flight: nothing panics,
/// and the HUD and overlays clip instead of wrapping onto the cave.
#[test]
fn any_terminal_size() {
    use cavefall::GameState;
    let sizes = [
        (1, 1),
        (2, 3),
        (10, 4),
        (20, 6),
        (39, 11),
        (80, 24),
        (200, 60),
        (7, 50),
    ];
    let clock = ManualClock::new();
    let mut app = cavefall::configure(App::headless(80, 24).clock(clock.clone()), 9);
    let step = |app: &mut App| {
        clock.advance(std::time::Duration::from_nanos(16_666_667));
        app.step().unwrap();
    };
    let visit = |app: &mut App, what: &str| {
        for (w, h) in sizes {
            app.backend_mut::<HeadlessBackend>()
                .unwrap()
                .resize(Size::new(w, h));
            for _ in 0..3 {
                step(app);
            }
            let frame = app
                .backend::<HeadlessBackend>()
                .unwrap()
                .last_frame()
                .size();
            assert_eq!(
                frame,
                Size::new(w, h),
                "{what} at {w}x{h}: drawn at the new size"
            );
            assert!(app.screen().unwrap().lines().count() <= h as usize);
        }
    };
    step(&mut app);
    visit(&mut app, "title");
    app.press(KeyCode::Enter);
    step(&mut app);
    visit(&mut app, "playing");
    app.press('f');
    app.press('p');
    step(&mut app);
    visit(&mut app, "paused");
    let state = *app.world().resource::<State<GameState>>().get();
    assert_eq!(state, GameState::Paused);
    for next in [GameState::LevelComplete, GameState::GameOver] {
        app.world()
            .resource_mut::<NextState<GameState>>()
            .reset(next);
        step(&mut app);
        assert_eq!(*app.world().resource::<State<GameState>>().get(), next);
        visit(&mut app, &format!("{next:?}"));
    }
}

/// Lighting is visual only: a lit run keeps the exact game state of an unlit one, and the
/// quantised lit terminal stays within a (larger) bandwidth budget.
#[test]
fn lighting_changes_nothing_but_colour() {
    let buf = SharedBuf::default();
    let backend = termarc::term::TerminalBackend::virtual_terminal(
        buf.clone(),
        Size::new(80, 24),
        ColorDepth::TrueColor,
    )
    .with_keyboard_enhancement(true);
    let (c1, c2) = (ManualClock::new(), ManualClock::new());
    let mut lit = cavefall::configure(App::new().with_backend(backend).clock(c1.clone()), 4);
    lit.world_mut()
        .insert_resource(cavefall::lighting::Lighting(true));
    let mut plain = cavefall::configure(App::headless(80, 24).clock(c2.clone()), 4);
    let (mut p1, mut p2) = (Pilot::new(4), Pilot::new(4));
    lit.step().unwrap();
    plain.step().unwrap();
    let mut sizes = Vec::new();
    for frame in 0..1_200 {
        p1.act(&mut lit);
        p2.act(&mut plain);
        c1.advance(STEP);
        c2.advance(STEP);
        let before = buf.0.lock().unwrap().len();
        lit.step().unwrap();
        plain.step().unwrap();
        sizes.push(buf.0.lock().unwrap().len() - before);
        assert_eq!(
            cavefall::checksum(lit.world()),
            cavefall::checksum(plain.world()),
            "frame {frame}: lighting changed the game"
        );
    }
    sizes.sort_unstable();
    let avg = sizes.iter().sum::<usize>() / sizes.len();
    let p95 = sizes[sizes.len() * 95 / 100];
    eprintln!("cavefall lit 80x24: average {avg} B/frame, p95 {p95}");
    assert!(avg < 4_000, "average {avg} bytes/frame");
    assert!(p95 < 10_000, "95th percentile {p95} bytes/frame");
}
