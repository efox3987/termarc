//! Perf baseline (not gating). Run: `cargo bench -p termarc-physics`.
#![allow(missing_docs)]
use criterion::{Criterion, black_box, criterion_group, criterion_main};
use termarc_core::{Rect, Rng, Vec2};
use termarc_ecs::World;
use termarc_engine::{App, Time};
use termarc_physics::{
    Collider, PhysicsPlugin, PhysicsSettings, RigidBody, Terrain, inertia, install, step,
};

fn bench(c: &mut Criterion) {
    let mut app = App::new().with_plugin(PhysicsPlugin::default());
    for i in 0..10_000 {
        let p = Vec2::new((i % 100) as f32, (i / 100) as f32);
        app.world_mut()
            .spawn((RigidBody::dynamic(1.0, 1.0).at(p).with_damping(0.1, 0.1),));
    }
    let w: &mut World = app.world_mut();
    w.resource_mut::<Time>();
    c.bench_function("integrate 10k bodies, no colliders (one fixed step)", |b| {
        b.iter(|| step(black_box(w)))
    });

    // 500 rubble circles tumbling in a 240x160 cave (Cavefall screen size in dots)
    let make = || {
        let mut w = World::new();
        install(&mut w, PhysicsSettings::default());
        let mut t = Terrain::new(240, 160);
        t.fill(Rect::new(0, 150, 240, 10), true);
        t.fill(Rect::new(0, 0, 4, 160), true);
        t.fill(Rect::new(236, 0, 4, 160), true);
        let mut rng = Rng::seed_from_u64(1);
        for _ in 0..40 {
            t.fill(
                Rect::new(
                    rng.range(10, 220),
                    rng.range(40, 140),
                    rng.range(2, 12),
                    rng.range(1, 4),
                ),
                true,
            );
        }
        w.insert_resource(t);
        for i in 0..500 {
            let r = 0.6 + rng.next_f32();
            w.spawn((
                RigidBody::dynamic(r * r, inertia::disc(r * r, r))
                    .at(Vec2::new(
                        8.0 + (i % 50) as f32 * 4.5,
                        4.0 + (i / 50) as f32 * 3.5,
                    ))
                    .with_velocity(Vec2::new(rng.range(-30, 30) as f32, 0.0)),
                Collider::circle(r),
            ));
        }
        w
    };
    c.bench_function(
        "500 rubble circles, first second of falling (60 steps)",
        |b| {
            b.iter_batched(
                make,
                |mut w| {
                    for _ in 0..60 {
                        step(&mut w);
                    }
                    w
                },
                criterion::BatchSize::LargeInput,
            )
        },
    );
    let mut settled = make();
    for _ in 0..900 {
        step(&mut settled);
    }
    c.bench_function("500 rubble circles, settled (one fixed step)", |b| {
        b.iter(|| step(black_box(&mut settled)))
    });
}

fn bench_destruction(c: &mut Criterion) {
    let mut t = Terrain::new(240, 160);
    t.fill(Rect::new(0, 0, 240, 160), true);
    let mut rng = Rng::seed_from_u64(2);
    for _ in 0..60 {
        t.carve_circle(
            Vec2::new(rng.range(5, 235) as f32, rng.range(5, 155) as f32),
            9.0,
        );
    }
    t.detach_floating();
    c.bench_function("blast + support check on a 240x160 cave", |b| {
        b.iter_batched(
            || t.clone(),
            |mut t| {
                t.carve_circle(Vec2::new(120.0, 80.0), 6.0);
                t.detach_floating()
            },
            criterion::BatchSize::LargeInput,
        )
    });
}

criterion_group!(benches, bench, bench_destruction);
criterion_main!(benches);
