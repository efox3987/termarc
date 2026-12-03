//! Perf baseline (not gating). Run: `cargo bench -p termarc-grid`.
#![allow(missing_docs)]
use criterion::{Criterion, black_box, criterion_group, criterion_main};
use termarc_core::{Point, Rng};
use termarc_grid::{astar, fov, mapgen};

fn bench(c: &mut Criterion) {
    let map = mapgen::cellular_automata(80, 50, 0.42, 4, &mut Rng::seed_from_u64(7));
    let opaque = |p: Point| !map.is_floor(p);
    c.bench_function("fov radius 20 on 80x50 cave", |b| {
        b.iter(|| {
            let mut n = 0;
            fov(map.start, 20, opaque, |_| n += 1);
            black_box(n)
        })
    });
    let floors = map.floor_points();
    let goal = *floors.last().unwrap();
    c.bench_function("astar across 80x50 cave", |b| {
        b.iter(|| {
            black_box(astar(
                map.start,
                goal,
                |p| map.is_floor(p).then_some(1),
                true,
                100_000,
            ))
        })
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
