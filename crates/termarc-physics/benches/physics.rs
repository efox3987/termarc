//! Perf baseline (not gating). Run: `cargo bench -p termarc-physics`.
#![allow(missing_docs)]
use criterion::{Criterion, black_box, criterion_group, criterion_main};
use termarc_core::Vec2;
use termarc_ecs::World;
use termarc_engine::{App, Time};
use termarc_physics::{PhysicsPlugin, RigidBody, step};

fn bench(c: &mut Criterion) {
    let mut app = App::new().with_plugin(PhysicsPlugin::default());
    for i in 0..10_000 {
        let p = Vec2::new((i % 100) as f32, (i / 100) as f32);
        app.world_mut()
            .spawn((RigidBody::dynamic(1.0, 1.0).at(p).with_damping(0.1, 0.1),));
    }
    let w: &mut World = app.world_mut();
    w.resource_mut::<Time>();
    c.bench_function("integrate 10k bodies (one fixed step)", |b| {
        b.iter(|| step(black_box(w)))
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
