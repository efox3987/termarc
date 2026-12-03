//! Destructible terrain end to end: carve → detach → rubble falls → settles back into rock.
#![allow(missing_docs)]

use proptest::prelude::*;
use std::time::Duration;
use termarc_core::{Point, Rect, Rng, Vec2};
use termarc_ecs::{Entity, World};
use termarc_engine::{App, ManualClock};
use termarc_physics::{
    Collider, DestructionPlugin, DestructionSettings, DestructionStats, PhysicsPlugin,
    PhysicsSettings, RigidBody, Rubble, Terrain, Tile, blast, detach_system, inertia, install,
    install_destruction, settle_system, step,
};

/// Run the same pipeline the plugins schedule: detach → physics → settle.
fn tick(w: &mut World) {
    detach_system(w);
    step(w);
    settle_system(w);
    w.update_events();
}

fn run(w: &mut World, seconds: f32) {
    for _ in 0..(seconds * 60.0).round() as usize {
        tick(w);
    }
}

fn world() -> World {
    let mut w = World::new();
    install(
        &mut w,
        PhysicsSettings {
            gravity: Vec2::new(0.0, 60.0),
            ..Default::default()
        },
    );
    install_destruction(&mut w, DestructionSettings::default());
    w
}

/// 80×60 cave: 3-thick border walls, a floor, and a 6×10 stalactite hanging from the ceiling.
fn cave() -> Terrain {
    let mut t = Terrain::new(80, 60);
    t.fill(Rect::new(0, 0, 80, 3), true);
    t.fill(Rect::new(0, 54, 80, 6), true);
    t.fill(Rect::new(0, 0, 3, 60), true);
    t.fill(Rect::new(77, 0, 3, 60), true);
    t.fill(Rect::new(37, 3, 6, 10), true);
    t
}

fn rubble_count(w: &World) -> usize {
    w.query::<&Rubble>().iter().count()
}

fn rubble_tiles(w: &World) -> usize {
    w.query::<&Rubble>().iter().map(|r| r.tiles.len()).sum()
}

#[test]
fn severed_stalactite_falls_and_settles_on_the_floor() {
    let mut w = world();
    w.insert_resource(cave());
    let before = w.resource::<Terrain>().solid_count();
    // cut the neck (row 4) without touching the rest
    let carved = blast(&mut w, Vec2::new(40.0, 4.5), 3.2, 0.0);
    let cut = carved.carved.len();
    assert!(cut > 0);
    assert!(!carved.rubble.is_empty(), "the hanging part came loose");
    let falling = rubble_tiles(&w);
    assert_eq!(
        w.resource::<Terrain>().solid_count() + cut + falling,
        before
    );
    let ys: Vec<f32> = carved
        .rubble
        .iter()
        .map(|e| w.get::<RigidBody>(*e).unwrap().pos.y)
        .collect();
    run(&mut w, 1.0);
    let still: Vec<f32> = carved
        .rubble
        .iter()
        .filter_map(|e| w.get::<RigidBody>(*e).map(|b| b.pos.y))
        .collect();
    assert!(
        still.iter().zip(&ys).all(|(a, b)| a > b) || still.len() < ys.len(),
        "it fell"
    );

    run(&mut w, 8.0);
    assert_eq!(rubble_count(&w), 0, "all rubble settled back into terrain");
    let stats = *w.resource::<DestructionStats>();
    assert!(
        stats.tiles_lost * 10 <= falling,
        "at most 10% lost: {stats:?}"
    );
    let t = w.resource::<Terrain>();
    assert_eq!(t.solid_count(), before - cut - stats.tiles_lost);
    // the rubble now lies on the floor: new rock just above row 54 near the middle
    let on_floor = (20..60).filter(|&x| t.is_solid(Point::new(x, 53))).count();
    assert!(
        on_floor >= 4,
        "a heap on the floor ({on_floor} cells on row 53)"
    );
    assert!(
        (13..50).all(|y| (20..60).all(|x| !t.is_solid(Point::new(x, y)))),
        "nothing left mid-air"
    );
}

#[test]
fn carving_wakes_only_nearby_sleepers() {
    let mut w = world();
    let mut t = cave();
    t.fill(Rect::new(10, 30, 10, 2), true); // a ledge, attached to the left wall
    t.fill(Rect::new(3, 30, 7, 2), true);
    w.insert_resource(t);
    let ball = |w: &mut World, x: f32, y: f32| {
        w.spawn((
            RigidBody::dynamic(1.0, inertia::disc(1.0, 1.0)).at(Vec2::new(x, y)),
            Collider::circle(1.0),
        ))
    };
    let on_ledge = ball(&mut w, 15.0, 29.0);
    let far = ball(&mut w, 65.0, 53.0);
    run(&mut w, 3.0);
    assert!(w.get::<RigidBody>(on_ledge).unwrap().is_sleeping());
    assert!(w.get::<RigidBody>(far).unwrap().is_sleeping());
    // cut the ledge off at the wall: it falls, and the ball with it
    w.resource_mut::<Terrain>()
        .fill(Rect::new(3, 30, 2, 2), false);
    tick(&mut w);
    assert!(
        !w.get::<RigidBody>(on_ledge).unwrap().is_sleeping(),
        "sleeper above the edit woke"
    );
    assert!(
        w.get::<RigidBody>(far).unwrap().is_sleeping(),
        "distant sleeper untouched"
    );
    run(&mut w, 2.0);
    assert!(
        w.get::<RigidBody>(on_ledge).unwrap().pos.y > 45.0,
        "fell with the ledge"
    );
}

#[test]
fn blast_pushes_bodies_away_with_falloff() {
    let mut w = world();
    w.resource_mut::<PhysicsSettings>().gravity = Vec2::ZERO;
    w.insert_resource(Terrain::new(100, 100));
    let at =
        |w: &mut World, x: f32| w.spawn((RigidBody::dynamic(2.0, 1.0).at(Vec2::new(x, 50.0)),));
    let near = at(&mut w, 52.0);
    let mid = at(&mut w, 56.0);
    let left = at(&mut w, 46.0);
    let far = at(&mut w, 70.0);
    let b = blast(&mut w, Vec2::new(50.0, 50.0), 5.0, 100.0);
    assert!(
        b.carved.is_empty() && b.rubble.is_empty(),
        "nothing to carve in empty space"
    );
    let v = |w: &World, e: Entity| w.get::<RigidBody>(e).unwrap().vel;
    assert!(
        (v(&w, near) - Vec2::new(80.0, 0.0)).length() < 1e-3,
        "{:?}",
        v(&w, near)
    );
    assert!((v(&w, mid) - Vec2::new(40.0, 0.0)).length() < 1e-3);
    assert!(v(&w, left).x < -50.0);
    assert_eq!(v(&w, far), Vec2::ZERO);
}

#[test]
fn settling_never_fills_cells_under_other_bodies() {
    let mut w = world();
    let mut t = cave();
    t.fill(Rect::new(30, 3, 20, 8), true); // a big slab under the ceiling
    w.insert_resource(t);
    // a fixed post directly beneath: rubble piles onto and around it
    let post_pos = Vec2::new(40.0, 48.0);
    w.spawn((RigidBody::fixed().at(post_pos), Collider::circle(4.0)));
    w.resource_mut::<Terrain>()
        .fill(Rect::new(30, 3, 20, 1), false); // sever the slab
    run(&mut w, 12.0);
    // pieces lying on the post itself can't become terrain (nothing would hold them up):
    // they stay as sleeping bodies
    for (b, _) in w.query::<(&RigidBody, &Rubble)>().iter() {
        assert!(b.is_sleeping(), "leftover rubble is at rest");
        assert!(
            b.pos.distance(post_pos) < 4.0 + 4.0,
            "only pieces resting on the post remain"
        );
    }
    let t = w.resource::<Terrain>();
    for p in Rect::new(34, 42, 13, 13).points() {
        if t.is_solid(p) && p.y < 54 {
            let closest = Vec2::new(
                post_pos.x.clamp(p.x as f32, p.x as f32 + 1.0),
                post_pos.y.clamp(p.y as f32, p.y as f32 + 1.0),
            );
            assert!(
                closest.distance(post_pos) >= 4.0 - 0.05,
                "settled rock at {p:?} overlaps the post"
            );
        }
    }
}

#[test]
fn bedrock_survives_and_anchors() {
    let mut w = world();
    let mut t = cave();
    t.fill_tile(Rect::new(39, 3, 2, 10), Tile::Bedrock); // a bedrock core in the stalactite
    w.insert_resource(t);
    let b = blast(&mut w, Vec2::new(40.0, 6.0), 6.0, 0.0);
    assert!(b.rubble.is_empty(), "rock beside bedrock stays attached");
    let t = w.resource::<Terrain>();
    assert!((3..13).all(|y| t.tile(Point::new(39, y)) == Tile::Bedrock));
}

#[test]
fn plugins_run_the_cycle_in_an_app() {
    let clock = ManualClock::new();
    let mut app = App::headless(10, 4)
        .clock(clock.clone())
        .with_plugin(PhysicsPlugin {
            settings: PhysicsSettings {
                gravity: Vec2::new(0.0, 60.0),
                ..Default::default()
            },
        })
        .with_plugin(DestructionPlugin::default());
    app.insert_resource(cave());
    app.step().unwrap();
    // an edit made by game code (not a blast) is picked up by the detach system
    app.world()
        .resource_mut::<Terrain>()
        .fill(Rect::new(37, 4, 6, 1), false);
    clock.advance(Duration::from_millis(17));
    app.step().unwrap();
    assert!(rubble_count(app.world()) > 0);
    for _ in 0..600 {
        clock.advance(Duration::from_millis(17));
        app.step().unwrap();
    }
    assert_eq!(rubble_count(app.world()), 0);
    assert!(app.world().resource::<DestructionStats>().rubble_settled > 0);
}

#[test]
fn deterministic() {
    let sim = || {
        let mut w = world();
        w.insert_resource(cave());
        let mut rng = Rng::seed_from_u64(3);
        for i in 0..6 {
            blast(
                &mut w,
                Vec2::new(10.0 + rng.next_f32() * 60.0, 4.0 + rng.next_f32() * 8.0),
                3.0,
                30.0,
            );
            run(&mut w, 0.5 + i as f32 * 0.1);
        }
        run(&mut w, 3.0);
        let t = w.resource::<Terrain>();
        let rock: Vec<Point> = t.bounds().points().filter(|p| t.is_solid(*p)).collect();
        (rock, *w.resource::<DestructionStats>())
    };
    assert_eq!(sim(), sim());
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(std::env::var("PROPTEST_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(48)))]

    /// Random caves blasted at random: tiles are accounted for, terrain left after each
    /// detach is fully supported, and no rubble ends a step deep in rock.
    #[test]
    fn random_blasts_keep_invariants(seed in any::<u64>()) {
        let mut rng = Rng::seed_from_u64(seed);
        let mut w = world();
        let mut t = cave();
        for _ in 0..12 {
            t.fill(Rect::new(rng.range(4, 70), rng.range(3, 50), rng.range(2, 10), rng.range(2, 8)), true);
        }
        w.insert_resource(t);
        detach_system(&mut w); // anything generated floating falls first
        let total = w.resource::<Terrain>().solid_count() + rubble_tiles(&w);
        let mut carved = 0;
        for _ in 0..5 {
            let at = Vec2::new(4.0 + rng.next_f32() * 72.0, 3.0 + rng.next_f32() * 50.0);
            carved += blast(&mut w, at, 1.5 + rng.next_f32() * 4.0, 40.0).carved.len();
            prop_assert!(w.resource::<Terrain>().is_fully_supported());
            for _ in 0..45 {
                tick(&mut w);
                for (b, c) in w.query::<(&RigidBody, &Collider)>().iter() {
                    prop_assert!(b.pos.is_finite());
                    let r = c.circles[0].radius;
                    let center = b.pos;
                    let t = w.resource::<Terrain>();
                    let deep = t.is_solid_at(center) && Rect::new(center.x as i32 - 1, center.y as i32 - 1, 3, 3)
                        .points().all(|p| t.is_solid(p));
                    prop_assert!(!deep || r < 0.5, "rubble buried at {center:?}");
                }
            }
            let stats = *w.resource::<DestructionStats>();
            prop_assert_eq!(
                w.resource::<Terrain>().solid_count() + rubble_tiles(&w) + carved + stats.tiles_lost,
                total
            );
        }
    }
}
