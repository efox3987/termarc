//! The CPU rasterizer at terminal and window sizes.
#![allow(missing_docs)]
use criterion::{Criterion, criterion_group, criterion_main};
use termarc_core::{Color, Mat4, Vec3};
use termarc_mesh::{
    Camera3, Environment, Fog3, Material, PointLight, Post, Quality, Scene3D, Shadows, prims,
    raster,
};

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

/// The capsule crowd lit the way a game will be: sun shadows, torches, sky light, height
/// fog with shafts, bloom and tone mapping.
fn lit(n: usize, quality: Quality) -> Scene3D {
    let mut s = scene(n);
    s.shadows = Shadows {
        enabled: true,
        cascades: 3,
        distance: 40.0,
        resolution: 1024,
    };
    s.environment = Some(Environment::gradient(
        [0.1, 0.12, 0.2],
        [0.3, 0.28, 0.3],
        [0.05, 0.04, 0.04],
    ));
    for i in 0..8 {
        s.lights.push(PointLight {
            pos: Vec3::new(i as f32 * 4.0, -3.0, 1.5),
            color: Color::rgb(255, 150, 60),
            intensity: 3.0,
            radius: 6.0,
        });
    }
    s.fog = Fog3 {
        color: Color::rgb(40, 44, 56),
        density: 0.05,
        falloff: 0.3,
        height: 0.0,
        shafts: 0.5,
    };
    s.post = Post {
        bloom: 0.4,
        tonemap: true,
        ..Default::default()
    };
    s.quality = quality;
    s
}

fn bench(c: &mut Criterion) {
    for (q, name) in [(Quality::Simple, "simple"), (Quality::Full, "full")] {
        let s = lit(1000, q);
        let mut t = raster::Target::default();
        c.bench_function(&format!("lit {name} 160x92, 1000 capsules"), |b| {
            b.iter(|| raster::render_into(&s, 160, 92, &mut t))
        });
    }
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
