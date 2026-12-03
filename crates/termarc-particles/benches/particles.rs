//! Perf baseline (not gating). Run: `cargo bench -p termarc-particles`.
#![allow(missing_docs)]
use criterion::{Criterion, black_box, criterion_group, criterion_main};
use termarc_core::{Point, Vec2};
use termarc_particles::{ColorRamp, OnHit, ParticleSpec, Particles};
use termarc_render::BrailleCanvas;

fn bench(c: &mut Criterion) {
    let mut p = Particles::new(10_000, 1);
    let fire = p.add_ramp(ColorRamp::fire());
    let spec = ParticleSpec::new(fire)
        .speed(10.0..80.0)
        .life(100.0..200.0)
        .gravity(1.0)
        .on_hit(OnHit::Bounce(0.5));
    p.burst(&spec, 10_000, Vec2::new(120.0, 80.0), Vec2::ZERO);
    let solid = |q: Point| q.x < 0 || q.y < 0 || q.x >= 240 || q.y >= 160;
    c.bench_function("update 10k colliding particles", |b| {
        b.iter_batched(
            || p.clone(),
            |mut q| {
                q.update(black_box(1.0 / 60.0), solid);
                q
            },
            criterion::BatchSize::LargeInput,
        )
    });
    assert_eq!(p.len(), 10_000);
    let mut canvas = BrailleCanvas::new(120, 40);
    c.bench_function("draw 10k particles to a 120x40 braille canvas", |b| {
        b.iter(|| {
            canvas.clear();
            p.draw_braille(&mut canvas, 0.5, Vec2::ZERO)
        })
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
