//! Perf baseline (not gating). Run: `cargo bench -p termarc-ecs`.
#![allow(missing_docs)]
use criterion::{Criterion, black_box, criterion_group, criterion_main};
use termarc_ecs::*;

struct Pos(f32, f32);
struct Vel(f32, f32);

fn bench(c: &mut Criterion) {
    c.bench_function("spawn 100k (Pos, Vel)", |b| {
        b.iter(|| {
            let mut w = World::new();
            for i in 0..100_000 {
                w.spawn((Pos(i as f32, 0.0), Vel(1.0, 1.0)));
            }
            black_box(w.len())
        })
    });
    let mut w = World::new();
    for i in 0..100_000 {
        if i % 2 == 0 {
            w.spawn((Pos(i as f32, 0.0), Vel(1.0, 1.0)));
        } else {
            w.spawn((Pos(i as f32, 0.0),));
        }
    }
    c.bench_function("iterate (&mut Pos, &Vel) over 100k/50k", |b| {
        b.iter(|| {
            for (p, v) in w.query::<(&mut Pos, &Vel)>().iter() {
                p.0 += v.0;
                p.1 += v.1;
            }
        })
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
