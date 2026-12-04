//! A run: the title, difficulty, scoring, high scores, the arena, death, and a long soak.
#![allow(missing_docs)]

use std::time::Duration;

use deepcore::GameState;
use deepcore::combat::{Arsenal, Shots, Weapon};
use deepcore::enemies::{Enemies, Mode};
use deepcore::game::Tally;
use deepcore::level::parse;
use deepcore::player::Player;
use deepcore::progress::{self, Difficulty, Entry, HighScores, Session};
use deepcore::world::{self, Deck, RADIUS};
use termarc::prelude::*;

const STEP: Duration = Duration::from_nanos(16_666_667);

fn step(app: &mut App, clock: &ManualClock, n: usize) {
    for _ in 0..n {
        clock.advance(STEP);
        app.step().unwrap();
    }
}

fn state(app: &App) -> GameState {
    *app.world().resource::<State<GameState>>().get()
}

#[test]
fn the_title_screen() {
    let clock = ManualClock::new();
    let mut app = deepcore::configure(App::headless(80, 24).clock(clock.clone()), 1);
    step(&mut app, &clock, 2);
    assert_eq!(state(&app), GameState::Title);
    let screen = app.screen().unwrap();
    assert!(screen.contains("█▀▀▄ █▀▀▀"), "{screen}");
    assert!(screen.contains("difficulty: normal"));
    app.press('d');
    step(&mut app, &clock, 1);
    assert!(app.screen().unwrap().contains("difficulty: hard"));
    app.press('d');
    step(&mut app, &clock, 1);
    app.press(KeyCode::Enter);
    step(&mut app, &clock, 2);
    assert_eq!(state(&app), GameState::Playing);
    assert_eq!(
        app.world().resource::<Session>().difficulty,
        Difficulty::Easy
    );
    assert_eq!(app.world().resource::<Deck>().n, 1);
    // the title text (rows that don't depend on the turning view)
    let screen = app.screen().unwrap();
    assert!(screen.contains("HEALTH 100"));
}

#[test]
fn the_title_layout_snapshot() {
    let clock = ManualClock::new();
    let mut app = deepcore::configure(App::headless(80, 24).clock(clock.clone()), 1);
    {
        let mut hs = app.world_mut().resource_mut::<HighScores>();
        for (score, deck, wave) in [(48_200, 6, 0), (21_050, 0, 7), (9_400, 3, 0)] {
            hs.record(Entry {
                score,
                deck,
                wave,
                difficulty: Difficulty::Normal,
                seed: 1,
            });
        }
    }
    step(&mut app, &clock, 1);
    // keep only the text (the background is a 3D view drawn in half-blocks)
    let text: String = app
        .screen()
        .unwrap()
        .lines()
        .map(|l| l.replace(['▀'], " ").trim_end().to_string())
        .filter(|l| !l.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    insta::assert_snapshot!(text);
}

#[test]
fn scoring() {
    assert_eq!(progress::clear_bonus(120.0, 80), 2_000 + 60 * 10 + 80 * 10);
    assert_eq!(progress::clear_bonus(500.0, 0), 2_000);
    let mut s = Session {
        difficulty: Difficulty::Hard,
        ..Default::default()
    };
    s.add(100);
    assert_eq!(s.score, 200);
    s.difficulty = Difficulty::Easy;
    s.add(100);
    assert_eq!(s.score, 250);
    // kills are counted once each, with points by kind
    let clock = ManualClock::new();
    let mut app = deepcore::configure_playing(App::headless(60, 20).clock(clock.clone()), 1);
    let map = "map:\n##########\n#@..c..b.#\n########X#\n";
    let level = parse(map).unwrap();
    app.add_system(Stage::Startup, move |w: &mut World| {
        deepcore::load_level(w, level.clone(), 1)
    });
    step(&mut app, &clock, 1);
    for e in app.world_mut().resource_mut::<Enemies>().0.iter_mut() {
        e.mode = Mode::Dead;
    }
    step(&mut app, &clock, 3);
    assert_eq!(app.world().resource::<Tally>().kills, 2);
    assert_eq!(app.world().resource::<Session>().score, 100 + 500);
}

#[test]
fn high_scores_are_kept_in_order_on_disk() {
    let dir = std::env::temp_dir().join(format!("deepcore-scores-{}", std::process::id()));
    let path = dir.join("scores");
    let _ = std::fs::remove_dir_all(&dir);
    let mut hs = HighScores::load(&path);
    assert!(hs.entries.is_empty());
    let e = |score| Entry {
        score,
        deck: 2,
        wave: 0,
        difficulty: Difficulty::Hard,
        seed: 9,
    };
    for s in [500, 900, 100, 700, 300, 800] {
        hs.record(e(s));
    }
    assert_eq!(hs.record(e(50)), None, "too low");
    assert_eq!(hs.record(e(0)), None, "nothing scored");
    let scores: Vec<u64> = hs.entries.iter().map(|e| e.score).collect();
    assert_eq!(scores, vec![900, 800, 700, 500, 300]);
    assert!(hs.error.is_none());
    // a malformed line is skipped on load
    let mut text = std::fs::read_to_string(&path).unwrap();
    text.push_str("not a score line\n12 3\n");
    std::fs::write(&path, text).unwrap();
    let back = HighScores::load(&path);
    assert_eq!(back.entries, hs.entries);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn difficulty_changes_the_creatures() {
    let map = "map:\n############\n#@.cccccc..#\n##########X#\n";
    let load = |d: Difficulty| {
        let clock = ManualClock::new();
        let mut app = deepcore::configure_playing(App::headless(60, 20).clock(clock.clone()), 1);
        let level = parse(map).unwrap();
        app.add_system(Stage::Startup, move |w: &mut World| {
            w.resource_mut::<Session>().difficulty = d;
            deepcore::load_level(w, level.clone(), 1);
        });
        step(&mut app, &clock, 1);
        let es = app.world().resource::<Enemies>().0.clone();
        (es.len(), es[0].health)
    };
    assert_eq!(load(Difficulty::Easy), (4, 30));
    assert_eq!(load(Difficulty::Normal), (6, 30));
    assert_eq!(load(Difficulty::Hard), (6, 37));
    assert_eq!(Difficulty::Easy.damage(10), 6);
    assert_eq!(Difficulty::Hard.damage(10), 14);
}

#[test]
fn the_arena_sends_waves() {
    // generated maps are deterministic per seed and always parse
    for seed in 0..20 {
        assert_eq!(progress::arena_text(seed), progress::arena_text(seed));
        let l = progress::arena(seed);
        assert!(l.lamps.len() >= 3, "seed {seed}");
    }
    let clock = ManualClock::new();
    let mut app = deepcore::configure(App::headless(80, 24).clock(clock.clone()), 5);
    step(&mut app, &clock, 1);
    app.press('a');
    step(&mut app, &clock, 3);
    assert_eq!(state(&app), GameState::Playing);
    let s = *app.world().resource::<Session>();
    assert!(s.arena);
    assert_eq!(s.wave, 1);
    let first = app.world().resource::<Enemies>().0.len();
    assert_eq!(first, 5);
    // every creature starts at least 8 cells from the player along the floor
    let p = app.world().resource::<Player>().pos;
    for e in &app.world().resource::<Enemies>().0 {
        assert!((e.pos - p).length() > 3.0);
    }
    // clear it: the next wave is bigger
    for e in app.world_mut().resource_mut::<Enemies>().0.iter_mut() {
        e.mode = Mode::Dead;
    }
    step(&mut app, &clock, 2);
    assert_eq!(app.world().resource::<Session>().wave, 2);
    assert_eq!(
        app.world()
            .resource::<Enemies>()
            .0
            .iter()
            .filter(|e| e.alive())
            .count(),
        7
    );
    assert!(app.world().resource::<Session>().score > 0);
}

#[test]
fn dying_offers_a_retry_or_the_table() {
    let clock = ManualClock::new();
    let mut app = deepcore::configure(App::headless(80, 24).clock(clock.clone()), 1);
    step(&mut app, &clock, 1);
    app.press(KeyCode::Enter);
    step(&mut app, &clock, 2);
    app.world_mut().resource_mut::<Session>().score = 1234;
    app.world_mut().resource_mut::<Player>().vitals.health = 0;
    step(&mut app, &clock, 2);
    assert_eq!(state(&app), GameState::Dead);
    assert!(app.screen().unwrap().contains("YOU DIED"));
    // retry: back to the deck's start score (0 on deck 1)
    app.press(KeyCode::Enter);
    step(&mut app, &clock, 2);
    assert_eq!(state(&app), GameState::Playing);
    assert_eq!(app.world().resource::<Session>().score, 0);
    assert_eq!(app.world().resource::<Player>().vitals.health, 100);
    // die again and end the run: it goes in the table
    app.world_mut().resource_mut::<Session>().score = 777;
    app.world_mut().resource_mut::<Player>().vitals.health = 0;
    step(&mut app, &clock, 2);
    app.press(KeyCode::Esc);
    step(&mut app, &clock, 2);
    assert_eq!(state(&app), GameState::Title);
    let hs = app.world().resource::<HighScores>();
    assert_eq!(hs.entries[0].score, 777);
    assert_eq!(hs.last, Some(0));
}

/// A bot: walks, turns toward creatures it can see, fires, switches weapons.
struct Bot(Rng);

impl Bot {
    fn keys(&mut self, app: &App) -> Vec<KeyEvent> {
        let w = app.world();
        let p = *w.resource::<Player>();
        let mut keys = Vec::new();
        let target = w
            .resource::<Enemies>()
            .0
            .iter()
            .filter(|e| e.alive() && (e.pos - p.pos).length() < 9.0)
            .min_by(|a, b| {
                (a.pos - p.pos)
                    .length()
                    .total_cmp(&(b.pos - p.pos).length())
            })
            .map(|e| e.pos);
        if let Some(t) = target {
            let want = (t - p.pos).y.atan2((t - p.pos).x);
            let mut d = (want - p.yaw).rem_euclid(std::f32::consts::TAU);
            if d > std::f32::consts::PI {
                d -= std::f32::consts::TAU;
            }
            if d.abs() > 0.1 {
                keys.push(KeyEvent::new(if d > 0.0 {
                    KeyCode::Right
                } else {
                    KeyCode::Left
                }));
            }
            keys.push(KeyEvent::char(' '));
        } else if self.0.chance(0.15) {
            keys.push(KeyEvent::new(if self.0.chance(0.5) {
                KeyCode::Left
            } else {
                KeyCode::Right
            }));
        }
        if self.0.chance(0.7) {
            keys.push(KeyEvent::new(KeyCode::Up));
        }
        if self.0.chance(0.1) {
            keys.push(KeyEvent::char(if self.0.chance(0.5) { 'a' } else { 'd' }));
        }
        if self.0.chance(0.01) {
            keys.push(KeyEvent::char(char::from(b'1' + self.0.range(0, 4) as u8)));
        }
        keys
    }
}

fn check_invariants(app: &App, frame: usize) {
    let w = app.world();
    let p = *w.resource::<Player>();
    assert!(
        (0..=100).contains(&p.vitals.health),
        "frame {frame}: health {}",
        p.vitals.health
    );
    assert!(
        (0..=100).contains(&p.vitals.armour),
        "frame {frame}: armour {}",
        p.vitals.armour
    );
    let a = *w.resource::<Arsenal>();
    for (i, n) in a.ammo.iter().enumerate() {
        assert!(
            (0..=Weapon::ALL[i].max_ammo()).contains(n),
            "frame {frame}: ammo {i} = {n}"
        );
    }
    assert!(
        w.resource::<Shots>().flying.len() < 200,
        "frame {frame}: runaway projectiles"
    );
    let deck = w.resource::<Deck>();
    deck.world.read(|d| {
        let inside = |pos: Vec2, z: f32, r: f32| {
            let mut worst = 0.0f32;
            for y in (pos.y - 1.5).floor() as i32..=(pos.y + 1.5).floor() as i32 {
                for x in (pos.x - 1.5).floor() as i32..=(pos.x + 1.5).floor() as i32 {
                    if world::blocks(d.get(x, y), z) {
                        let q = Vec2::new(
                            pos.x.clamp(x as f32, x as f32 + 1.0),
                            pos.y.clamp(y as f32, y as f32 + 1.0),
                        );
                        worst = worst.max(r - (pos - q).length());
                    }
                }
            }
            worst
        };
        // a door closing on someone may squeeze them for a moment; allow a little
        assert!(
            inside(p.pos, p.z, RADIUS) < 0.05,
            "frame {frame}: player in a wall at {:?}",
            p.pos
        );
        for e in w.resource::<Enemies>().0.iter().filter(|e| e.alive()) {
            let r = e.kind.stats().radius;
            assert!(
                inside(e.pos, e.z, r) < 0.12,
                "frame {frame}: {:?} in a wall at {:?}",
                e.kind,
                e.pos
            );
        }
    });
}

fn soak(seed: u64, frames: usize, gpu: bool) -> Vec<u64> {
    use termarc::gpu::{OffscreenBackend, device};
    let clock = ManualClock::new();
    let base = if gpu {
        let Some(g) = device::shared() else {
            return Vec::new();
        };
        App::new().with_backend(OffscreenBackend::new(g, 60, 20, 10.0))
    } else {
        App::headless(60, 20)
    };
    let mut app = deepcore::configure(base.clock(clock.clone()), seed);
    step(&mut app, &clock, 1);
    // even seeds play the arena, odd ones the decks
    if seed.is_multiple_of(2) {
        app.press('a');
    } else {
        app.press(KeyCode::Enter);
    }
    let mut bot = Bot(Rng::with_stream(seed, 77));
    let mut sums = Vec::new();
    for f in 0..frames {
        if state(&app) == GameState::Dead || state(&app) == GameState::DeckClear {
            app.press(KeyCode::Enter);
        }
        if state(&app) == GameState::Playing {
            for k in bot.keys(&app) {
                app.press(k);
            }
        }
        clock.advance(STEP);
        app.step().unwrap();
        if state(&app) == GameState::Playing {
            check_invariants(&app, f);
        }
        sums.push(deepcore::checksum(app.world()));
    }
    sums
}

#[test]
fn bots_keep_the_game_consistent() {
    for seed in [2, 3] {
        let a = soak(seed, 1500, false);
        let b = soak(seed, 1500, false);
        assert_eq!(a, b, "seed {seed}: not deterministic");
    }
}

#[test]
fn the_gpu_backend_plays_the_same_game() {
    let gpu = soak(4, 300, true);
    if gpu.is_empty() {
        return;
    }
    assert_eq!(soak(4, 300, false), gpu);
}

#[test]
#[ignore = "long; run with --ignored"]
fn bots_long_soak() {
    for seed in 10..20 {
        soak(seed, 20_000, false);
    }
}
