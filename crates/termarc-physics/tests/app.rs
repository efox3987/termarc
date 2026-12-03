//! Physics driven through the real App loop with a manual clock.
#![allow(missing_docs)]

use std::time::Duration;
use termarc_core::{Point, Rng, Vec2};
use termarc_ecs::{Entity, World};
use termarc_engine::{App, IntoSystemConfig, ManualClock, Stage, Time};
use termarc_physics::{PHYSICS, PhysicsPlugin, PhysicsSettings, PhysicsStats, RigidBody, inertia};
use termarc_render::{BrailleCanvas, Frame};

struct Thruster;

/// A little lander: thrust along its nose, plus a constant spin torque.
fn lander_app(clock: &ManualClock) -> (App, Entity) {
    let mut app = App::headless(40, 10)
        .clock(clock.clone())
        .with_plugin(PhysicsPlugin::default());
    let e = app.world_mut().spawn((
        Thruster,
        RigidBody::dynamic(2.0, inertia::disc(2.0, 3.0))
            .at(Vec2::new(10.0, 10.0))
            .with_damping(0.2, 0.5),
    ));
    app.add_system(
        Stage::FixedUpdate,
        (|w: &mut World| {
            for b in w.query::<&mut RigidBody>().with::<Thruster>().iter() {
                let nose = b.dir_to_world(Vec2::new(0.0, -1.0));
                b.apply_force(nose * 70.0);
                b.apply_torque(0.4);
            }
        })
        .before(PHYSICS),
    );
    (app, e)
}

fn run(frames_ms: &[u64]) -> RigidBody {
    let clock = ManualClock::new();
    let (mut app, e) = lander_app(&clock);
    app.step().unwrap();
    for ms in frames_ms {
        clock.advance(Duration::from_millis(*ms));
        app.step().unwrap();
    }
    *app.world().get::<RigidBody>(e).unwrap()
}

#[test]
fn result_independent_of_frame_pacing() {
    // 3 seconds as steady 60 fps frames, as stuttery uneven frames, and as 144 fps frames
    let steady = run(&[50; 60]);
    let uneven: Vec<u64> = (0..300).map(|i| [3, 17, 9, 1, 20][i % 5]).collect();
    assert_eq!(uneven.iter().sum::<u64>(), 3000);
    let jittery = run(&uneven);
    let mut fast = vec![7u64; 428]; // ~143 fps
    fast.push(4);
    assert_eq!(fast.iter().sum::<u64>(), 3000);
    let high_fps = run(&fast);
    assert_eq!(
        steady.pos, jittery.pos,
        "bit-identical regardless of frame timing"
    );
    assert_eq!(steady.angle, jittery.angle);
    assert_eq!(steady.pos, high_fps.pos);
    assert!(steady.pos != Vec2::new(10.0, 10.0), "it actually moved");
}

#[test]
fn deterministic_with_random_forces() {
    let sim = || {
        let clock = ManualClock::new();
        let mut app = App::headless(4, 1)
            .clock(clock.clone())
            .with_plugin(PhysicsPlugin::default());
        app.insert_resource(Rng::seed_from_u64(9));
        for i in 0..50 {
            app.world_mut()
                .spawn((RigidBody::dynamic(1.0 + i as f32, 1.0).at(Vec2::new(i as f32, 0.0)),));
        }
        app.add_system(
            Stage::FixedUpdate,
            (|w: &mut World| {
                let mut rng = w.resource_mut::<Rng>();
                for b in w.query::<&mut RigidBody>().iter() {
                    b.apply_force(Vec2::new(
                        rng.range(-50, 50) as f32,
                        rng.range(-50, 50) as f32,
                    ));
                    b.apply_torque(rng.range(-5, 5) as f32);
                }
            })
            .before(PHYSICS),
        );
        app.step().unwrap();
        for _ in 0..200 {
            clock.advance(Duration::from_millis(16));
            app.step().unwrap();
        }
        let w = app.world();
        let mut v: Vec<(u32, f32, f32, f32)> = w
            .query::<(Entity, &RigidBody)>()
            .iter()
            .map(|(e, b)| (e.index(), b.pos.x, b.pos.y, b.angle))
            .collect();
        v.sort_by_key(|t| t.0);
        v
    };
    assert_eq!(sim(), sim());
}

#[test]
fn forces_before_physics_apply_in_the_same_step() {
    let clock = ManualClock::new();
    let mut app = App::headless(4, 1)
        .clock(clock.clone())
        .with_plugin(PhysicsPlugin {
            settings: PhysicsSettings {
                gravity: Vec2::ZERO,
                ..Default::default()
            },
        });
    let e = app.world_mut().spawn((RigidBody::dynamic(1.0, 1.0),));
    // registered *after* the plugin, but ordered before it
    app.add_system(
        Stage::FixedUpdate,
        (move |w: &mut World| {
            w.get_mut::<RigidBody>(e)
                .unwrap()
                .apply_force(Vec2::new(60.0, 0.0))
        })
        .before(PHYSICS),
    );
    app.step().unwrap();
    clock.advance(Duration::from_secs(1) / 60);
    app.step().unwrap();
    assert_eq!(app.world().resource::<PhysicsStats>().steps, 1);
    let b = *app.world().get::<RigidBody>(e).unwrap();
    assert!(
        (b.vel.x - 1.0).abs() < 1e-5,
        "force applied in step 1: vel {}",
        b.vel.x
    );
}

#[test]
fn pause_freezes_bodies() {
    let clock = ManualClock::new();
    let (mut app, e) = lander_app(&clock);
    app.step().unwrap();
    clock.advance(Duration::from_millis(100));
    app.step().unwrap();
    app.world().resource_mut::<PhysicsSettings>().running = false;
    let frozen = *app.world().get::<RigidBody>(e).unwrap();
    let steps = app.world().resource::<PhysicsStats>().steps;
    clock.advance(Duration::from_millis(500));
    app.step().unwrap();
    assert_eq!(app.world().get::<RigidBody>(e).unwrap().pos, frozen.pos);
    assert_eq!(app.world().resource::<PhysicsStats>().steps, steps);
    assert_eq!(app.world().resource::<PhysicsStats>().bodies, 1);
}

#[test]
fn interpolated_drawing_is_smooth_at_high_frame_rates() {
    // A body moving at 30 dots/s sampled at ~144 fps (7 ms frames) with a 60 Hz physics step:
    // without interpolation the drawn position would stall for 1-2 frames and then jump.
    let clock = ManualClock::new();
    let mut app = App::headless(40, 4)
        .clock(clock.clone())
        .with_plugin(PhysicsPlugin {
            settings: PhysicsSettings {
                gravity: Vec2::ZERO,
                ..Default::default()
            },
        });
    let e = app
        .world_mut()
        .spawn((RigidBody::dynamic(1.0, 1.0).with_velocity(Vec2::new(30.0, 0.0)),));
    app.insert_resource(Vec::<f32>::new());
    app.add_system(Stage::Render, move |w: &mut World| {
        let alpha = w.resource::<Time>().alpha;
        let (pos, _) = w.get::<RigidBody>(e).unwrap().interpolated(alpha);
        w.resource_mut::<Vec<f32>>().push(pos.x);
        let mut c = BrailleCanvas::new(40, 4);
        c.plot(pos.x, 8.0, termarc_core::Color::WHITE);
        c.draw(&mut w.resource_mut::<Frame>().layer(0), Point::ZERO);
    });
    app.step().unwrap();
    for _ in 0..140 {
        clock.advance(Duration::from_millis(7));
        app.step().unwrap();
    }
    let xs = app.world().resource::<Vec<f32>>().clone();
    for w in xs.windows(2).skip(2) {
        let dx = w[1] - w[0];
        assert!(dx > 0.0, "drawn position never stalls or goes back: {dx}");
        assert!(
            (dx - 30.0 * 0.007).abs() < 0.11,
            "per-frame motion stays even: {dx}"
        );
    }
    let screen = app.screen().unwrap();
    assert!(
        screen
            .chars()
            .any(|c| ('\u{2801}'..='\u{28FF}').contains(&c)),
        "dot drawn: {screen:?}"
    );
}
