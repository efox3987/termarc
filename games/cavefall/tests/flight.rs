//! Cavefall gameplay through the real app: a hand-built cave with known geometry.
#![allow(missing_docs)]

mod common;

use cavefall::GameState;
use cavefall::level::{Level, PadKind};
use cavefall::ship::{CrashCause, tuning};
use common::Game;
use termarc::prelude::*;

#[test]
fn ship_rests_on_the_start_pad() {
    let mut g = Game::new();
    g.seconds(3.0);
    assert_eq!(g.state(), GameState::Playing);
    let (b, s) = g.ship().unwrap();
    assert!(b.vel.length() < 0.1 && b.heading().abs() < 0.01);
    assert_eq!(
        s.landed_on,
        Some(0),
        "registered as landed on the start pad"
    );
    assert_eq!(s.fuel, tuning::MAX_FUEL);
}

#[test]
fn soft_landing_on_the_target_completes_the_cave() {
    let mut g = Game::new();
    let target = g.pad(PadKind::Target);
    g.set_fuel(50.0);
    // a 6-dot drop: touchdown at ~15.5 dots/s, well under the crash limit
    g.place(target.spawn() - Vec2::new(0.0, 6.0), Vec2::ZERO, 0.0);
    g.seconds(2.0);
    assert_eq!(g.state(), GameState::LevelComplete);
    let s = g.session();
    let t = s.tally;
    assert_eq!(
        (t.landing, t.fuel),
        (1_000, 500),
        "1000 + 10 per unit of fuel left"
    );
    assert!(t.seconds < 2.5, "the clock ran while flying: {}", t.seconds);
    assert_eq!(
        t.time,
        (t.par - t.seconds) as u64 * 10,
        "10 a second under par"
    );
    assert_eq!(t.perfect, 0, "no miners in this cave, no perfect bonus");
    assert_eq!(s.score, t.total());
    g.key(KeyCode::Enter);
    assert_eq!(g.state(), GameState::Playing);
    assert_eq!(
        g.app.world().resource::<Level>().number,
        2,
        "on to the next (generated) cave"
    );
}

#[test]
fn hard_landing_crashes_and_respawns_at_the_checkpoint() {
    let mut g = Game::new();
    let fuel = g.pad(PadKind::Fuel);
    g.place(
        fuel.spawn() - Vec2::new(0.0, 2.0),
        Vec2::new(0.0, 40.0),
        0.0,
    );
    g.frames(30);
    assert_eq!(g.state(), GameState::Crashed);
    let (cause, speed) = g.session().last_crash.unwrap();
    assert_eq!(cause, CrashCause::HardLanding);
    assert!(speed > tuning::CRASH_SPEED);
    assert!(g.ship().is_none(), "the ship is gone");
    assert!(
        g.app.world().resource::<Particles>().len() > 100,
        "an explosion"
    );
    g.seconds(cavefall::RESPAWN_DELAY + 0.2);
    assert_eq!(g.state(), GameState::Playing);
    assert_eq!(g.session().lives, cavefall::START_LIVES - 1);
    let (b, _) = g.ship().unwrap();
    assert!(
        (b.pos.x - 30.5).abs() < 1.0,
        "respawned on the start pad (the checkpoint)"
    );
}

#[test]
fn refuelling_moves_the_checkpoint() {
    let mut g = Game::new();
    let fuel = g.pad(PadKind::Fuel);
    g.set_fuel(30.0);
    g.place(fuel.spawn() - Vec2::new(0.0, 3.0), Vec2::ZERO, 0.0);
    g.seconds(1.5);
    let (_, s) = g.ship().unwrap();
    assert_eq!(s.fuel, tuning::MAX_FUEL, "refuelled");
    assert_eq!(g.session().checkpoint, 1);
    // crash, and come back on the fuel pad
    g.place(Vec2::new(60.0, 60.0), Vec2::new(0.0, 60.0), 0.0);
    g.seconds(cavefall::RESPAWN_DELAY + 1.0);
    let (b, _) = g.ship().unwrap();
    assert!((b.pos.x - (fuel.x as f32 + 0.5)).abs() < 1.0);
}

#[test]
fn hull_strike_crashes_even_when_slow() {
    let mut g = Game::new();
    // nose pointing right, drifting into the pillar at x=150 at 15 dots/s
    g.place(
        Vec2::new(140.0, 60.0),
        Vec2::new(15.0, 0.0),
        std::f32::consts::FRAC_PI_2,
    );
    g.seconds(1.0);
    assert_eq!(g.state(), GameState::Crashed);
    assert_eq!(g.session().last_crash.unwrap().0, CrashCause::HullImpact);
}

#[test]
fn landing_at_a_steep_angle_tips_over() {
    let mut g = Game::new();
    let fuel = g.pad(PadKind::Fuel);
    g.place(fuel.spawn() - Vec2::new(0.0, 1.0), Vec2::ZERO, 0.8);
    // it comes to rest on one foot and its hull at ~46°, past the tip-over angle
    g.seconds(1.0);
    assert_eq!(g.state(), GameState::Crashed);
    assert!(matches!(
        g.session().last_crash.unwrap().0,
        CrashCause::TippedOver | CrashCause::HullImpact
    ));
}

#[test]
fn three_crashes_end_the_game() {
    let mut g = Game::new();
    for _ in 0..3 {
        assert_eq!(g.state(), GameState::Playing);
        g.place(Vec2::new(60.0, 70.0), Vec2::new(0.0, 60.0), 0.0);
        g.seconds(cavefall::RESPAWN_DELAY + 0.5);
    }
    assert_eq!(g.state(), GameState::GameOver);
    assert_eq!(g.session().lives, 0);
    g.key(KeyCode::Enter);
    assert_eq!(g.state(), GameState::Title);
}

#[test]
fn thrust_lifts_off_and_burns_fuel() {
    let mut g = Game::new();
    g.app
        .backend_mut::<HeadlessBackend>()
        .unwrap()
        .push_key('w');
    g.seconds(1.0);
    let (b, s) = g.ship().unwrap();
    assert!(b.pos.y < 70.0, "climbing: y={}", b.pos.y);
    assert!(
        (s.fuel - (tuning::MAX_FUEL - tuning::BURN)).abs() < 0.5,
        "burned ~1 s of fuel: {}",
        s.fuel
    );
    assert!(s.thrusting && s.landed_on.is_none());
    g.app
        .backend_mut::<HeadlessBackend>()
        .unwrap()
        .push_key_up('w');
    g.frames(2);
    assert!(!g.ship().unwrap().1.thrusting);
}

#[test]
fn empty_tank_means_no_thrust() {
    let mut g = Game::new();
    // in mid-air (resting on any pad refuels)
    g.place(Vec2::new(60.0, 20.0), Vec2::ZERO, 0.0);
    g.set_fuel(0.0);
    g.app
        .backend_mut::<HeadlessBackend>()
        .unwrap()
        .push_key('w');
    g.seconds(0.5);
    let (b, s) = g.ship().unwrap();
    assert!(!s.thrusting && s.fuel == 0.0);
    assert!(b.vel.y > 8.0, "falling despite the held key: {:?}", b.vel);
}

#[test]
fn space_latches_the_engine_for_terminals_without_releases() {
    let mut g = Game::new();
    g.key(' ');
    g.seconds(0.5);
    assert!(g.ship().unwrap().1.thrusting);
    g.key(' ');
    g.frames(2);
    assert!(!g.ship().unwrap().1.thrusting);
}

#[test]
fn rotation_keys_turn_the_ship() {
    let mut g = Game::new();
    g.place(Vec2::new(60.0, 40.0), Vec2::ZERO, 0.0);
    g.app
        .backend_mut::<HeadlessBackend>()
        .unwrap()
        .push_key('d');
    g.seconds(0.3);
    assert!(g.ship().unwrap().0.heading() > 0.2, "clockwise");
    let b = g.app.backend_mut::<HeadlessBackend>().unwrap();
    b.push_key_up('d');
    b.push_key('a');
    g.seconds(0.6);
    assert!(g.ship().unwrap().0.heading() < 0.0, "anticlockwise");
}

#[test]
fn pause_freezes_everything() {
    let mut g = Game::new();
    g.place(Vec2::new(60.0, 40.0), Vec2::new(5.0, 0.0), 0.0);
    g.frames(5);
    g.key('p');
    assert_eq!(g.state(), GameState::Paused);
    let before = g.ship().unwrap().0.pos;
    g.seconds(2.0);
    assert_eq!(g.ship().unwrap().0.pos, before);
    assert!(g.app.screen().unwrap().contains("PAUSED"));
    g.key('p');
    assert_eq!(g.state(), GameState::Playing);
    g.frames(10);
    assert_ne!(g.ship().unwrap().0.pos, before, "moving again");
}

#[test]
fn hud_and_target_pointer() {
    let mut g = Game::new();
    g.frames(2);
    let screen = g.app.screen().unwrap();
    let top = screen.lines().next().unwrap();
    assert!(
        top.contains("FUEL") && top.contains("SPD") && top.contains("♥♥♥"),
        "{top}"
    );
    // the target pad (x=180) is off the 160-dot-wide view centred on the start pad
    assert!(
        screen.contains('→') || screen.contains('↘') || screen.contains('↗'),
        "pointer to the target:\n{screen}"
    );
}

#[test]
fn pausing_during_a_crash_freezes_the_respawn() {
    let mut g = Game::new();
    // about to slam into the floor: crash and pause land in the same frame
    g.place(Vec2::new(60.0, 75.5), Vec2::new(0.0, 80.0), 0.0); // feet 0.2 dots above the floor
    g.key('p');
    let states = g.app.world().resource::<State<GameState>>().clone();
    assert_eq!(*states.get(), GameState::Paused);
    assert!(
        states.contains(&GameState::Crashed),
        "paused over the crash"
    );
    g.seconds(cavefall::RESPAWN_DELAY + 1.0);
    assert!(g.ship().is_none(), "respawn timer frozen while paused");
    g.key('p');
    assert_eq!(g.state(), GameState::Crashed);
    g.seconds(cavefall::RESPAWN_DELAY + 0.2);
    assert_eq!(g.state(), GameState::Playing);
    assert!(g.ship().is_some());
}

#[test]
fn the_hud_keeps_the_score_whole_at_any_width() {
    let mut g = Game::with_miners(2);
    {
        let w = g.app.world();
        let mut s = w.resource_mut::<cavefall::Session>();
        s.score = 123_456;
        s.lives = 6;
    }
    g.app.world().resource_mut::<Level>().number = 12;
    g.place(Vec2::new(100.0, 50.0), Vec2::new(10.0, -8.0), -0.3);
    for (width, all) in [(140u16, true), (80, false), (40, false)] {
        g.app
            .backend_mut::<HeadlessBackend>()
            .unwrap()
            .resize(Size::new(width, 24));
        g.frames(2);
        let top = g.app.screen().unwrap().lines().next().unwrap().to_string();
        assert!(top.contains("SCORE 123456"), "{width} cols: {top}");
        assert!(
            termarc::render::ui::str_width(top.trim_end()) < usize::from(width),
            "{width} cols: {top}"
        );
        if all {
            for item in ["FUEL", "SPD", "TILT", "◆", "MINERS", "♥♥♥♥♥♥", "C12"] {
                assert!(top.contains(item), "{width} cols lost {item}: {top}");
            }
        }
        if width == 80 {
            for item in ["FUEL", "SPD", "MINERS"] {
                assert!(top.contains(item), "{width} cols lost {item}: {top}");
            }
        }
    }
}

/// A pad is 2 dots tall and a Braille cell 4, so a pad often shares its cells with the rock
/// below it; the pad's colour must win whatever the alignment, or pads vanish into the rock.
#[test]
fn pads_show_their_colour_at_every_alignment() {
    use cavefall::level::Pad;
    use termarc::physics::Tile;
    let colours = [
        PadKind::Start,
        PadKind::Fuel,
        PadKind::Target,
        PadKind::Rescue,
    ]
    .map(|k| (k, cavefall::ui::pad_color(k)));
    for offset in 0..4 {
        let mut g = Game::new();
        let floor = 80 + offset;
        let mut t = Terrain::new(200, 100);
        t.fill(Rect::new(0, floor, 200, 100 - floor), true);
        t.fill_tile(Rect::new(0, 98, 200, 2), Tile::Bedrock);
        let pads: Vec<Pad> = [
            (PadKind::Start, 30),
            (PadKind::Fuel, 60),
            (PadKind::Target, 90),
            (PadKind::Rescue, 120),
        ]
        .into_iter()
        .map(|(kind, x)| Pad {
            kind,
            x,
            top: floor,
        })
        .collect();
        for p in &pads {
            t.fill_tile(p.rect(), Tile::Bedrock);
        }
        t.take_dirty();
        let level = Level {
            number: 1,
            seed: 0,
            pads,
            miners: vec![],
            plugs: vec![],
        };
        cavefall::enter_level(g.app.world_mut(), t, level);
        g.frames(3);
        let frame = g
            .app
            .backend::<HeadlessBackend>()
            .unwrap()
            .last_frame()
            .clone();
        for (kind, colour) in colours {
            let shown = frame.cells().iter().any(|c| c.ch != ' ' && c.fg == colour);
            assert!(shown, "{kind:?} pad invisible with its top at y={floor}");
        }
    }
}
