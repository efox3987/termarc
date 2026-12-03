//! Collision behaviour, specified before the solver was written.
//!
//! Units are Braille dots; terrain cells are 1×1. Every test runs the real `step` at 60 Hz.
#![allow(missing_docs)]

use proptest::prelude::*;
use termarc_core::{Point, Rect, Rng, Vec2};
use termarc_ecs::{Entity, EventReader, Events, World};
use termarc_physics::{
    Circle, Collider, CollisionEvent, PhysicsSettings, RigidBody, Terrain, inertia, install, step,
};

const STEP: f32 = 1.0 / 60.0;

fn world(gravity: Vec2) -> World {
    let mut w = World::new();
    install(
        &mut w,
        PhysicsSettings {
            gravity,
            ..Default::default()
        },
    );
    w
}

fn run(w: &mut World, seconds: f32) {
    for _ in 0..(seconds / STEP).round() as usize {
        step(w);
        w.update_events();
    }
}

/// A `w`×`h` terrain with a solid floor of thickness 4 at the bottom and walls on both sides.
fn box_terrain(w: i32, h: i32) -> Terrain {
    let mut t = Terrain::new(w, h);
    t.fill(Rect::new(0, h - 4, w, 4), true);
    t.fill(Rect::new(0, 0, 2, h), true);
    t.fill(Rect::new(w - 2, 0, 2, h), true);
    t
}

fn ball(w: &mut World, pos: Vec2, r: f32) -> Entity {
    w.spawn((
        RigidBody::dynamic(r * r, inertia::disc(r * r, r)).at(pos),
        Collider::circle(r).with_restitution(0.0).with_friction(0.6),
    ))
}

fn body(w: &World, e: Entity) -> RigidBody {
    *w.get::<RigidBody>(e).unwrap()
}

/// Deepest overlap between any of `e`'s circles and solid terrain (0 if none).
fn terrain_overlap(w: &World, e: Entity) -> f32 {
    let t = w.resource::<Terrain>();
    let b = body(w, e);
    let c = w.get::<Collider>(e).unwrap();
    let mut worst: f32 = 0.0;
    for circle in &c.circles {
        let center = b.to_world(circle.offset);
        let r = circle.radius;
        let area = Rect::new(
            (center.x - r).floor() as i32,
            (center.y - r).floor() as i32,
            (2.0 * r) as i32 + 2,
            (2.0 * r) as i32 + 2,
        );
        for p in area.points() {
            if t.is_solid(p) {
                let closest = Vec2::new(
                    center.x.clamp(p.x as f32, p.x as f32 + 1.0),
                    center.y.clamp(p.y as f32, p.y as f32 + 1.0),
                );
                worst = worst.max(r - center.distance(closest));
            }
        }
    }
    worst
}

#[test]
fn ball_comes_to_rest_on_a_floor_without_jitter() {
    let mut w = world(Vec2::new(0.0, 60.0));
    w.insert_resource(box_terrain(60, 40));
    let e = ball(&mut w, Vec2::new(30.0, 10.0), 2.0);
    run(&mut w, 3.0);
    let b = body(&w, e);
    assert!(
        (b.pos.y - (36.0 - 2.0)).abs() < 0.05,
        "rests on the floor top: y={}",
        b.pos.y
    );
    assert!(b.vel.length() < 0.05);
    assert!(b.is_sleeping(), "settled bodies go to sleep");
    let before = b.pos;
    run(&mut w, 2.0);
    assert!(
        (body(&w, e).pos - before).length() < 1e-4,
        "no jitter at rest"
    );
}

#[test]
fn restitution_controls_bounce_height() {
    for (e_coef, min_ratio, max_ratio) in [(0.8f32, 0.5f32, 0.75f32), (0.0, 0.0, 0.02)] {
        let mut w = world(Vec2::new(0.0, 60.0));
        w.insert_resource(box_terrain(60, 200));
        let e = w.spawn((
            RigidBody::dynamic(1.0, inertia::disc(1.0, 1.0)).at(Vec2::new(30.0, 96.0)),
            Collider::circle(1.0).with_restitution(e_coef),
        ));
        let drop = 195.0 - 96.0;
        // fall, then track the apex of the first bounce
        let mut bounced = false;
        let mut apex = f32::INFINITY;
        for _ in 0..600 {
            step(&mut w);
            let b = body(&w, e);
            if b.vel.y < 0.0 {
                bounced = true;
            }
            if bounced {
                apex = apex.min(b.pos.y);
            }
            if bounced && b.vel.y > 0.0 {
                break;
            }
        }
        let rise = if bounced { 195.0 - apex } else { 0.0 };
        let ratio = rise / drop;
        assert!(
            (min_ratio..=max_ratio).contains(&ratio),
            "e={e_coef}: bounce ratio {ratio:.3}"
        );
    }
}

#[test]
fn friction_turns_sliding_into_rolling() {
    let mut w = world(Vec2::new(0.0, 60.0));
    w.insert_resource(box_terrain(400, 40));
    let e = ball(&mut w, Vec2::new(20.0, 34.0), 2.0);
    w.get_mut::<RigidBody>(e).unwrap().vel = Vec2::new(40.0, 0.0);
    run(&mut w, 1.0);
    let b = body(&w, e);
    assert!(b.vel.x > 5.0, "still moving");
    assert!(
        (b.vel.x - b.ang_vel * 2.0).abs() < 0.5,
        "rolls without slipping: v={} ωr={}",
        b.vel.x,
        b.ang_vel * 2.0
    );
}

#[test]
fn momentum_is_conserved_between_bodies() {
    for restitution in [1.0f32, 0.0] {
        let mut w = world(Vec2::ZERO);
        let a = w.spawn((
            RigidBody::dynamic(2.0, inertia::disc(2.0, 2.0))
                .at(Vec2::new(0.0, 0.0))
                .with_velocity(Vec2::new(30.0, 0.0)),
            Collider::circle(2.0)
                .with_restitution(restitution)
                .with_friction(0.0),
        ));
        let b = w.spawn((
            RigidBody::dynamic(1.0, inertia::disc(1.0, 2.0))
                .at(Vec2::new(20.0, 0.0))
                .with_velocity(Vec2::new(-10.0, 0.0)),
            Collider::circle(2.0)
                .with_restitution(restitution)
                .with_friction(0.0),
        ));
        let p0 = body(&w, a).vel * 2.0 + body(&w, b).vel * 1.0;
        let ke0 = body(&w, a).kinetic_energy() + body(&w, b).kinetic_energy();
        run(&mut w, 1.0);
        let (va, vb) = (body(&w, a).vel, body(&w, b).vel);
        let p1 = va * 2.0 + vb * 1.0;
        assert!((p1 - p0).length() < 1e-3, "momentum {p0:?} -> {p1:?}");
        let ke1 = body(&w, a).kinetic_energy() + body(&w, b).kinetic_energy();
        if restitution == 1.0 {
            assert!((ke1 - ke0).abs() / ke0 < 0.01, "elastic: KE {ke0} -> {ke1}");
            assert!(vb.x > va.x, "they separate");
        } else {
            assert!(
                (va.x - vb.x).abs() < 0.05,
                "inelastic: move together {va:?} {vb:?}"
            );
        }
    }
}

#[test]
fn off_centre_hit_spins_the_target() {
    let mut w = world(Vec2::ZERO);
    // a dumbbell (two circles) hit on its upper circle spins clockwise (+angle, y down)
    let target = w.spawn((
        RigidBody::dynamic(2.0, 20.0).at(Vec2::new(20.0, 0.0)),
        Collider::compound(vec![
            Circle::new(Vec2::new(0.0, -4.0), 1.5),
            Circle::new(Vec2::new(0.0, 4.0), 1.5),
        ]),
    ));
    w.spawn((
        RigidBody::dynamic(1.0, 1.0)
            .at(Vec2::new(0.0, -4.0))
            .with_velocity(Vec2::new(40.0, 0.0)),
        Collider::circle(1.0),
    ));
    run(&mut w, 1.0);
    assert!(
        body(&w, target).ang_vel > 0.1,
        "spins: {}",
        body(&w, target).ang_vel
    );
}

#[test]
fn pile_settles_sleeps_and_stays_put() {
    let mut w = world(Vec2::new(0.0, 60.0));
    w.insert_resource(box_terrain(40, 80));
    let mut rng = Rng::seed_from_u64(4);
    let balls: Vec<Entity> = (0..30)
        .map(|i| {
            let r = 1.0 + rng.next_f32() * 1.5;
            ball(
                &mut w,
                Vec2::new(
                    6.0 + (i % 6) as f32 * 5.5 + rng.next_f32(),
                    5.0 + (i / 6) as f32 * 6.0,
                ),
                r,
            )
        })
        .collect();
    run(&mut w, 10.0);
    for &e in &balls {
        assert!(
            body(&w, e).is_sleeping(),
            "{e:?} still awake: v={:?}",
            body(&w, e).vel
        );
        assert!(terrain_overlap(&w, e) < 0.1, "{e:?} sunk into terrain");
    }
    for (i, &a) in balls.iter().enumerate() {
        for &b in &balls[i + 1..] {
            let (ra, rb) = (
                w.get::<Collider>(a).unwrap().circles[0].radius,
                w.get::<Collider>(b).unwrap().circles[0].radius,
            );
            let overlap = ra + rb - body(&w, a).pos.distance(body(&w, b).pos);
            assert!(overlap < 0.15, "{a:?} and {b:?} overlap by {overlap}");
        }
    }
    let snapshot: Vec<Vec2> = balls.iter().map(|e| body(&w, *e).pos).collect();
    run(&mut w, 3.0);
    for (e, p) in balls.iter().zip(snapshot) {
        assert!(
            (body(&w, *e).pos - p).length() < 1e-4,
            "pile shifted after settling"
        );
    }
}

#[test]
fn lander_on_two_feet_lands_upright_and_reports_impact() {
    let mut w = world(Vec2::new(0.0, 40.0));
    w.insert_resource(box_terrain(80, 60));
    let ship = w.spawn((
        RigidBody::dynamic(1.0, inertia::disc(1.0, 4.0)).at(Vec2::new(40.0, 20.0)),
        Collider::compound(vec![
            Circle::new(Vec2::new(0.0, -2.0), 2.5), // hull
            Circle::new(Vec2::new(-3.5, 3.5), 0.6), // left foot
            Circle::new(Vec2::new(3.5, 3.5), 0.6),  // right foot
        ])
        .with_restitution(0.1)
        .with_friction(0.8),
    ));
    let mut reader = EventReader::<CollisionEvent>::default();
    let mut impacts = Vec::new();
    for _ in 0..240 {
        step(&mut w);
        impacts.extend(
            reader
                .read(&w.resource::<Events<CollisionEvent>>())
                .copied(),
        );
        w.update_events();
    }
    let b = body(&w, ship);
    assert!(b.heading().abs() < 0.02, "upright: {}", b.heading());
    assert!(
        (b.pos.y - (56.0 - 3.5 - 0.6)).abs() < 0.1,
        "standing on its feet: y={}",
        b.pos.y
    );
    let first = impacts
        .iter()
        .find(|e| e.b.is_none())
        .expect("terrain impact reported");
    assert_eq!(first.a, ship);
    assert!(
        first.normal.y < -0.9,
        "normal points up out of the ground: {:?}",
        first.normal
    );
    assert!(
        first.impulse > 10.0,
        "impact impulse ≈ m·v: {}",
        first.impulse
    );
    assert!(first.speed > 20.0, "impact speed reported: {}", first.speed);
}

#[test]
fn ball_on_ball_events_name_both_bodies() {
    let mut w = world(Vec2::ZERO);
    let a = ball(&mut w, Vec2::new(0.0, 0.0), 1.0);
    let b = ball(&mut w, Vec2::new(5.0, 0.0), 1.0);
    w.get_mut::<RigidBody>(a).unwrap().vel = Vec2::new(20.0, 0.0);
    let mut reader = EventReader::<CollisionEvent>::default();
    let mut seen = Vec::new();
    for _ in 0..60 {
        step(&mut w);
        seen.extend(
            reader
                .read(&w.resource::<Events<CollisionEvent>>())
                .copied(),
        );
        w.update_events();
    }
    let ev = seen.first().expect("collision event");
    assert_eq!((ev.a, ev.b), (a, Some(b)));
    assert!(
        (ev.normal + Vec2::X).length() < 0.01,
        "normal = direction a was pushed: {:?}",
        ev.normal
    );
}

#[test]
fn layer_masks_filter_contacts() {
    let mut w = world(Vec2::new(0.0, 60.0));
    w.insert_resource(box_terrain(60, 40));
    // ghost ignores terrain: falls out of the bottom
    let ghost = w.spawn((
        RigidBody::dynamic(1.0, 1.0).at(Vec2::new(20.0, 10.0)),
        Collider::circle(1.0).with_layers(0b10, 0),
    ));
    // two balls on different layers pass through each other
    let a = w.spawn((
        RigidBody::dynamic(1.0, 1.0)
            .at(Vec2::new(10.0, 30.0))
            .with_gravity_scale(0.0)
            .with_velocity(Vec2::new(10.0, 0.0)),
        Collider::circle(1.0).with_layers(0b0100, 0b0001),
    ));
    let b = w.spawn((
        RigidBody::dynamic(1.0, 1.0)
            .at(Vec2::new(16.0, 30.0))
            .with_gravity_scale(0.0),
        Collider::circle(1.0).with_layers(0b1000, 0b0001),
    ));
    run(&mut w, 1.0);
    assert!(body(&w, ghost).pos.y > 40.0, "ghost fell through the floor");
    assert!(body(&w, a).pos.x > body(&w, b).pos.x, "a passed through b");
    assert_eq!(body(&w, b).vel, Vec2::ZERO);
}

#[test]
fn sleeping_bodies_wake_when_hit_or_pushed() {
    let mut w = world(Vec2::new(0.0, 60.0));
    w.insert_resource(box_terrain(60, 40));
    let sleeper = ball(&mut w, Vec2::new(30.0, 34.0), 2.0);
    run(&mut w, 3.0);
    assert!(body(&w, sleeper).is_sleeping());
    w.get_mut::<RigidBody>(sleeper)
        .unwrap()
        .apply_impulse(Vec2::new(5.0, 0.0));
    assert!(!body(&w, sleeper).is_sleeping(), "impulse wakes");
    run(&mut w, 4.0);
    assert!(body(&w, sleeper).is_sleeping());
    let x = body(&w, sleeper).pos.x;
    let striker = ball(&mut w, Vec2::new(x - 20.0, 34.0), 2.0);
    w.get_mut::<RigidBody>(striker).unwrap().vel = Vec2::new(40.0, 0.0);
    run(&mut w, 1.0);
    assert!(
        body(&w, sleeper).pos.x > x + 1.0,
        "hit sleeper woke and moved"
    );
}

#[test]
fn static_bodies_block_dynamic_ones() {
    let mut w = world(Vec2::new(0.0, 60.0));
    let post = w.spawn((
        RigidBody::fixed().at(Vec2::new(10.0, 30.0)),
        Collider::circle(5.0),
    ));
    let e = ball(&mut w, Vec2::new(10.0, 10.0), 1.0);
    run(&mut w, 2.0);
    let b = body(&w, e);
    assert!(
        b.pos.distance(Vec2::new(10.0, 30.0)) > 5.9,
        "resting on the post, not inside it"
    );
    assert_eq!(body(&w, post).pos, Vec2::new(10.0, 30.0));
}

#[test]
fn simulation_is_deterministic() {
    let sim = || {
        let mut w = world(Vec2::new(0.0, 60.0));
        w.insert_resource(box_terrain(50, 60));
        let mut rng = Rng::seed_from_u64(77);
        for i in 0..25 {
            let r = 0.8 + rng.next_f32();
            ball(
                &mut w,
                Vec2::new(8.0 + (i % 5) as f32 * 7.0, 5.0 + (i / 5) as f32 * 5.0),
                r,
            );
        }
        run(&mut w, 4.0);
        let mut v: Vec<(u32, u32, u32)> = w
            .query::<(Entity, &RigidBody)>()
            .iter()
            .map(|(e, b)| (e.index(), b.pos.x.to_bits(), b.pos.y.to_bits()))
            .collect();
        v.sort();
        v
    };
    assert_eq!(sim(), sim());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(std::env::var("PROPTEST_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(256)))]

    /// Nothing passes through a 1-dot wall, at any speed up to the cap, from any angle.
    #[test]
    fn no_tunneling_through_thin_walls(r in 0.5f32..3.0, speed in 0f32..2000.0, angle in -1.2f32..1.2, y in 160f32..240.0) {
        // the wall is tall enough that every launch angle hits it (60·tan 1.2 ≈ 154)
        let mut w = world(Vec2::ZERO);
        let mut t = Terrain::new(200, 400);
        t.fill(Rect::new(120, 0, 1, 400), true);
        w.insert_resource(t);
        let e = w.spawn((
            RigidBody::dynamic(1.0, 1.0).at(Vec2::new(60.0, y)).with_velocity(Vec2::from_angle(angle) * speed),
            Collider::circle(r).with_restitution(0.5),
        ));
        for _ in 0..120 {
            step(&mut w);
            let b = body(&w, e);
            prop_assert!(b.pos.x < 120.0, "crossed the wall: {:?} (r={r}, speed={speed})", b.pos);
            prop_assert!(terrain_overlap(&w, e) <= r * 0.5 + 0.05, "deep in the wall: {}", terrain_overlap(&w, e));
        }
    }

    /// In random rubble-strewn caves, bodies never end a step deep inside rock.
    #[test]
    fn bodies_stay_out_of_random_terrain(seed in any::<u64>()) {
        let mut rng = Rng::seed_from_u64(seed);
        let mut w = world(Vec2::new(0.0, 60.0));
        let mut t = box_terrain(80, 60);
        for _ in 0..40 {
            let p = Point::new(rng.range(3, 77), rng.range(15, 55));
            t.fill(Rect::new(p.x, p.y, rng.range(1, 6), rng.range(1, 4)), true);
        }
        w.insert_resource(t);
        let mut balls = Vec::new();
        for i in 0..12 {
            let pos = Vec2::new(6.0 + i as f32 * 6.0, 4.0);
            let e = ball(&mut w, pos, 0.7 + rng.next_f32() * 1.3);
            w.get_mut::<RigidBody>(e).unwrap().vel = Vec2::new(rng.range(-80, 80) as f32, rng.range(-20, 80) as f32);
            balls.push(e);
        }
        for _ in 0..240 {
            step(&mut w);
            for &e in &balls {
                let r = w.get::<Collider>(e).unwrap().circles[0].radius;
                prop_assert!(terrain_overlap(&w, e) <= r * 0.5 + 0.05, "deep overlap {} (r={r})", terrain_overlap(&w, e));
                prop_assert!(body(&w, e).pos.is_finite());
            }
        }
    }
}
