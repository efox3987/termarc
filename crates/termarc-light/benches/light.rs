//! The CPU tracer: a 320×192 map with 16 soft lights.
#![allow(missing_docs)]
use criterion::{Criterion, criterion_group, criterion_main};
use termarc_core::{Color, Vec2};
use termarc_light::{Light, LightScene, Occluders, light_map};

fn scene() -> LightScene {
    let occ = Occluders::new(320, 192);
    occ.edit(|set| {
        for y in 0..192 {
            for x in 0..320 {
                let wall = (x % 40 == 0 && y % 30 > 8) || (y % 48 == 0 && x % 52 > 10);
                set(x, y, wall);
            }
        }
    });
    let mut s = LightScene::new(occ);
    s.ambient = Color::rgb(20, 20, 30);
    for i in 0..16 {
        let p = Vec2::new(10.0 + (i % 8) as f32 * 39.0, 20.0 + (i / 8) as f32 * 90.0);
        s.lights.push(
            Light::point(p, 70.0)
                .size(1.5)
                .color(Color::rgb(255, 200, 150)),
        );
    }
    s
}

fn bench(c: &mut Criterion) {
    let s = scene();
    c.bench_function("light map 320x192, 16 soft lights", |b| {
        b.iter(|| {
            light_map(&s, 320, 192, |x, y| {
                Vec2::new(x as f32 + 0.5, y as f32 + 0.5)
            })
        })
    });
}

criterion_group!(benches, bench);
criterion_main!(benches);
