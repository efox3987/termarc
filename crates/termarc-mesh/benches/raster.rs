//! The CPU rasterizer at terminal and window sizes.
#![allow(missing_docs)]
use criterion::{Criterion, criterion_group, criterion_main};
use termarc_core::{Color, Mat4, Vec3};
use termarc_mesh::{Camera3, Material, Scene3D, prims, raster};

fn scene(n: usize) -> Scene3D {
    let mut s = Scene3D::new(Camera3 {
        pos: Vec3::new(-8.0, 0.0, 4.0),
        pitch: -0.3,
        fov_y: 1.0,
        ..Default::default()
    });
    s.add(
        &prims::plane(200.0, 50.0),
        Material::color(Color::rgb(90, 80, 70)),
        Mat4::IDENTITY,
    );
    let body = prims::capsule(0.35, 1.8, 10, 4);
    for i in 0..n {
        let p = Vec3::new(
            2.0 + (i % 40) as f32 * 0.9,
            ((i / 40) as f32 - 20.0) * 0.9,
            0.0,
        );
        s.add(
            &body,
            Material::color(Color::rgb(160, 140, 120)),
            Mat4::translation(p),
        );
    }
    s
}

fn bench(c: &mut Criterion) {
    for n in [100, 1000] {
        let s = scene(n);
        let mut t = raster::Target::default();
        c.bench_function(&format!("raster 160x92, {n} capsules"), |b| {
            b.iter(|| raster::render_into(&s, 160, 92, &mut t))
        });
        c.bench_function(&format!("raster 640x360, {n} capsules"), |b| {
            b.iter(|| raster::render_into(&s, 640, 360, &mut t))
        });
    }
}

criterion_group!(benches, bench);
criterion_main!(benches);
