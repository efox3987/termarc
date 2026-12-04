//! Kinematic movement: collision, sliding, steps, doors and keycards.
#![allow(missing_docs)]

use std::time::Duration;

use deepcore::level::{Key, parse};
use deepcore::player::{self, Player, SPEED};
use deepcore::world::{self, Deck, Doors, RADIUS};
use deepcore::{Controls, Toast};
use proptest::prelude::*;
use termarc::prelude::*;
use termarc::render::raycast::WorldData;

const DT: f32 = 1.0 / 60.0;

fn overlap(d: &WorldData, pos: Vec2, z: f32) -> f32 {
    // how deep the body is in any blocking cell (0 = clear)
    let mut worst = 0.0f32;
    for y in (pos.y - 1.5).floor() as i32..=(pos.y + 1.5).floor() as i32 {
        for x in (pos.x - 1.5).floor() as i32..=(pos.x + 1.5).floor() as i32 {
            if !world::blocks(d.get(x, y), z) {
                continue;
            }
            let q = Vec2::new(
                pos.x.clamp(x as f32, x as f32 + 1.0),
                pos.y.clamp(y as f32, y as f32 + 1.0),
            );
            worst = worst.max(RADIUS - (pos - q).length());
        }
    }
    worst
}

fn run(map: &str, controls: impl Fn(usize) -> Controls, steps: usize) -> (Player, Vec<Player>) {
    let level = parse(map).unwrap();
    let w = world::build(&level);
    let mut p = Player::at(&level);
    let mut trail = Vec::new();
    w.read(|d| {
        for i in 0..steps {
            let mut c = controls(i);
            player::advance(&mut p, &mut c, d, DT);
            trail.push(p);
        }
    });
    (p, trail)
}

fn go(forward: f32, strafe: f32, turn: f32) -> Controls {
    Controls {
        forward,
        strafe,
        turn,
        ..Default::default()
    }
}

const ARENA: &str = "map:\n\
##########\n\
#........#\n\
#..#..1..#\n\
#..##.2..#\n\
#@....#..#\n\
#...#....X\n\
##########\n";

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn the_body_never_ends_up_inside_a_wall(
        inputs in prop::collection::vec((-1i8..=1, -1i8..=1, -1i8..=1, -40i32..40), 1..80),
    ) {
        let level = parse(ARENA).unwrap();
        let w = world::build(&level);
        let mut p = Player::at(&level);
        w.read(|d| -> Result<(), TestCaseError> {
            for (i, &(f, s, t, m)) in inputs.iter().enumerate() {
                for _ in 0..6 {
                    let mut c = Controls { mouse: (m, 0), ..go(f.into(), s.into(), t.into()) };
                    player::advance(&mut p, &mut c, d, DT);
                    let o = overlap(d, p.pos, p.z);
                    prop_assert!(o < 1e-3, "step {}: {} deep at {:?}", i, o, p.pos);
                }
            }
            Ok(())
        })?;
    }

    #[test]
    fn no_tunnelling_even_at_huge_speed(speed in 1f32..400.0, angle in -0.7f32..0.7) {
        // a one-cell-thick wall at x = 5; the body starts west of it
        let level = parse("map:\n#########\n#@...#..#\n#....#..X\n#########\n").unwrap();
        let w = world::build(&level);
        w.read(|d| {
            let mut pos = Vec2::new(2.5, 1.5);
            let dir = Vec2::new(angle.cos(), angle.sin() * 0.3);
            world::slide(d, &mut pos, 0.0, RADIUS, dir * (speed * DT));
            prop_assert!(pos.x <= 5.0 - RADIUS + 1e-3, "went through to {:?}", pos);
            Ok(())
        })?;
    }
}

#[test]
fn sliding_along_a_wall_keeps_the_tangent() {
    // face north-east into the north wall: the eastward part of the motion survives
    let map = "map:\n####################\n#..................#\n#@.................X\n####################\n";
    let level = parse(map).unwrap();
    let w = world::build(&level);
    let mut p = Player::at(&level);
    p.yaw = -std::f32::consts::FRAC_PI_4;
    w.read(|d| {
        for _ in 0..60 {
            player::advance(&mut p, &mut go(1.0, 0.0, 0.0), d, DT);
        }
    });
    // pressed against the wall (y = 1 + r), moving east at speed·cos 45°
    assert!((p.pos.y - (1.0 + RADIUS)).abs() < 1e-3, "{:?}", p.pos);
    let along = p.vel.x;
    assert!(
        (along - SPEED * std::f32::consts::FRAC_1_SQRT_2).abs() < 0.05,
        "{along}"
    );
    assert!(p.vel.y.abs() < 1e-3);
}

#[test]
fn steps_up_but_not_cliffs() {
    // one step (0.25) is climbed; a two-step jump (0.25 -> 0.75) is not
    let map = "map:\n##########\n#@.1113..X\n##########\n";
    let (p, trail) = run(map, |_| go(1.0, 0.0, 0.0), 120);
    assert!(
        trail.iter().any(|q| (q.z - 0.25).abs() < 1e-4),
        "climbed the step"
    );
    assert!(
        p.pos.x < 6.0 - RADIUS + 1e-3,
        "stopped at the ledge: {:?}",
        p.pos
    );
    assert!((p.z - 0.25).abs() < 1e-4);
    // and walking off a ledge falls back down
    let map = "map:\n#########\n#@1111..X\n#########\n";
    let level = parse(map).unwrap();
    let w = world::build(&level);
    let mut p = Player::at(&level);
    w.read(|d| {
        for _ in 0..200 {
            player::advance(&mut p, &mut go(1.0, 0.0, 0.0), d, DT);
        }
    });
    assert!(
        p.pos.x > 6.0 && p.z.abs() < 1e-4,
        "fell: {:?} z {}",
        p.pos,
        p.z
    );
}

#[test]
fn mouse_and_keys_turn_and_look() {
    let map = "map:\n#####\n#@..X\n#####\n";
    let (p, _) = run(
        map,
        |i| Controls {
            mouse: if i == 0 { (100, -50) } else { (0, 0) },
            ..Default::default()
        },
        2,
    );
    assert!((p.yaw - 100.0 * player::MOUSE).abs() < 1e-5);
    assert!((p.pitch - 50.0 * player::MOUSE).abs() < 1e-5);
    let (p, _) = run(
        map,
        |_| Controls {
            look: 1.0,
            ..Default::default()
        },
        600,
    );
    assert_eq!(p.pitch, player::MAX_PITCH);
    let (p, _) = run(map, |_| go(0.0, 0.0, 1.0), 60);
    assert!((p.yaw - player::TURN).abs() < 1e-3);
}

fn app_with(map: &str) -> (App, ManualClock) {
    let clock = ManualClock::new();
    let mut app = deepcore::configure_playing(App::headless(60, 20).clock(clock.clone()), 1);
    let level = parse(map).unwrap();
    app.add_system(Stage::Startup, move |w: &mut World| {
        deepcore::load_level(w, level.clone(), 1)
    });
    (app, clock)
}

/// Hold keys matching `c` for `frames` frames (pressed every frame: the headless backend
/// holds keys by repeats).
fn hold(app: &mut App, clock: &ManualClock, c: Controls, frames: usize) {
    for _ in 0..frames {
        let keys = [
            (c.forward > 0.0, KeyEvent::new(KeyCode::Up)),
            (c.forward < 0.0, KeyEvent::new(KeyCode::Down)),
            (c.strafe < 0.0, KeyEvent::char('a')),
            (c.strafe > 0.0, KeyEvent::char('d')),
            (c.turn < 0.0, KeyEvent::new(KeyCode::Left)),
            (c.turn > 0.0, KeyEvent::new(KeyCode::Right)),
        ];
        for (on, k) in keys {
            if on {
                app.press(k);
            }
        }
        clock.advance(Duration::from_nanos(16_666_667));
        app.step().unwrap();
    }
}

#[test]
fn doors_open_when_walked_into_and_close_behind() {
    let (mut app, clock) = app_with("map:\n#########\n#@..D...#\n#######X#\n");
    hold(&mut app, &clock, go(1.0, 0.0, 0.0), 150);
    let p = *app.world().resource::<Player>();
    assert!(p.pos.x > 5.0, "through the door: {:?}", p.pos);
    // stop past the door; it closes after its hold time
    hold(&mut app, &clock, go(0.0, 0.0, 0.0), 360);
    let doors = app.world().resource::<Doors>().clone();
    assert_eq!(doors.0[0].open, 0.0, "closed again");
    let shut = app.world().resource::<Deck>().world.cell(4, 1).unwrap();
    assert!(shut.is_solid());
}

#[test]
fn keycard_doors_need_their_card() {
    let map = "map:\n###########\n#@..R....X#\n#.r.#######\n###########\n";
    let (mut app, clock) = app_with(map);
    hold(&mut app, &clock, go(1.0, 0.0, 0.0), 120);
    let p = *app.world().resource::<Player>();
    assert!(p.pos.x < 4.0, "stopped at the red door: {:?}", p.pos);
    assert!(app.world().resource::<Toast>().text.contains("red keycard"));
    assert_eq!(app.world().resource::<Doors>().0[0].open, 0.0);
    // fetch the card (south-west), then try again
    {
        let mut p = app.world_mut().resource_mut::<Player>();
        p.pos = Vec2::new(2.5, 2.5);
    }
    hold(&mut app, &clock, go(0.0, 0.0, 0.0), 2);
    assert!(app.world().resource::<Player>().keys[Key::Red as usize]);
    {
        let mut p = app.world_mut().resource_mut::<Player>();
        p.pos = Vec2::new(2.5, 1.5);
        p.yaw = 0.0;
    }
    hold(&mut app, &clock, go(1.0, 0.0, 0.0), 200);
    let p = *app.world().resource::<Player>();
    assert!(p.exited, "reached the exit: {:?}", p.pos);
}

#[test]
fn the_same_inputs_give_the_same_state() {
    let run = || {
        let (mut app, clock) = app_with(ARENA);
        for i in 0..300 {
            let c = go(
                ((i / 40) % 3) as f32 - 1.0,
                ((i / 25) % 3) as f32 - 1.0,
                ((i / 60) % 3) as f32 - 1.0,
            );
            hold(&mut app, &clock, c, 1);
        }
        deepcore::checksum(app.world())
    };
    assert_eq!(run(), run());
}
