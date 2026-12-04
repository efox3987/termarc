//! The CPU caster: a terminal-sized (160×92) and a small window-sized (320×180) frame.
#![allow(missing_docs)]
use criterion::{Criterion, criterion_group, criterion_main};
use termarc_core::Color;
use termarc_raycast::*;

fn view() -> GridView {
    let w = GridWorld::new(48, 48, Cell::solid(1));
    w.edit(|set| {
        for y in 1..47u32 {
            for x in 1..47u32 {
                if (x % 8 == 0 && y % 6 != 3) || (y % 12 == 0 && x % 5 == 2) {
                    continue;
                }
                let floor = if (x / 8 + y / 8) % 3 == 0 { 0.25 } else { 0.0 };
                set(x, y, Cell::open(floor, 1.5, 1, 2, 3));
            }
        }
    });
    let tex = TextureSet::new(
        (0..4)
            .map(|i| Texture::from_fn(|x, y| [(x * 4) as u8, (y * 4) as u8, 60 * i as u8, 255]))
            .collect(),
    );
    let mut v = GridView::new(
        w,
        tex,
        ViewCamera {
            pos: Vec3::new(4.5, 4.5, 0.6),
            yaw: 0.6,
            pitch: 0.0,
            fov: 1.4,
        },
    );
    v.ambient = Color::rgb(40, 40, 50);
    for i in 0..8 {
        v.lights.push(
            Light3::new(
                Vec3::new(3.5 + i as f32 * 5.0, 5.5 + (i % 3) as f32 * 9.0, 1.2),
                10.0,
            )
            .size(0.2),
        );
    }
    v
}

fn bench(c: &mut Criterion) {
    let v = view();
    c.bench_function("cast 160x92, 8 soft lights", |b| {
        b.iter(|| render(&v, 160, 92))
    });
    c.bench_function("cast 320x180, 8 soft lights", |b| {
        b.iter(|| render(&v, 320, 180))
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
