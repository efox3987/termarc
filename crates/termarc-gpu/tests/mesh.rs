//! Mesh scenes on the GPU against the CPU rasterizer.
#![allow(missing_docs)]

use std::sync::Arc;

use proptest::prelude::*;
use termarc_core::{Color, Mat4, Quat, Size, Vec2, Vec3};
use termarc_gpu::cells::Layout;
use termarc_gpu::device::{self, Gpu, Offscreen, TARGET_FORMAT};
use termarc_gpu::font::{Fonts, cell_metrics};
use termarc_gpu::reference;
use termarc_gpu::renderer::{FrameRenderer, FrameStats};
use termarc_render::mesh::{Camera3, Fog3, Material, MeshTexture, Scene3D, prims};
use termarc_render::{Frame, PixelFallback, PixelSpace, Style};

const PX: f32 = 12.0;

fn layout_for(frame: &Frame) -> Layout {
    let m = cell_metrics(PX);
    let s = frame.size();
    Layout::centred(
        s,
        (m.width, m.height),
        (u32::from(s.w) * m.width, u32::from(s.h) * m.height),
    )
}

fn render(gpu: &Gpu, r: &mut FrameRenderer, frame: &Frame) -> (Vec<u8>, FrameStats) {
    let layout = layout_for(frame);
    let t = Offscreen::new(gpu, layout.target.0, layout.target.1);
    let stats = r.render_to(gpu, frame, layout, &t.view);
    (t.read(gpu), stats)
}

fn check(gpu: &Gpu, r: &mut FrameRenderer, frame: &Frame) -> (Vec<u8>, FrameStats) {
    let (got, stats) = render(gpu, r, frame);
    let want = reference::render_frame(frame, layout_for(frame), r.cells().glyphs());
    let d = reference::compare(&got, &want, 2);
    assert!(d.within(0.005), "GPU vs reference: {d:?}");
    (got, stats)
}

fn renderer(gpu: &Gpu) -> FrameRenderer {
    FrameRenderer::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), PX)
}

/// Large smooth texels (comparisons are per pixel; texel boundaries are where float order
/// can flip a pixel, so keep them few).
fn checker() -> Arc<MeshTexture> {
    MeshTexture::from_fn(4, 4, |x, y| {
        let v = if (x + y) % 2 == 0 { 200 } else { 90 };
        [v, (v as u32 * 3 / 4) as u8, 60, 255]
    })
}

fn demo_scene() -> Scene3D {
    let mut s = Scene3D::new(Camera3 {
        pos: Vec3::new(-6.0, -3.0, 3.0),
        yaw: 0.45,
        pitch: -0.32,
        fov_y: 1.0,
        ..Default::default()
    });
    s.ambient = Color::rgb(50, 50, 60);
    s.sun.dir = Vec3::new(-0.4, 0.3, -1.0).normalize();
    s.sun.color = Color::rgb(255, 230, 200);
    s.fog = Fog3 {
        color: Color::rgb(30, 32, 40),
        density: 0.03,
        ..Default::default()
    };
    s.add(
        &prims::plane(40.0, 8.0),
        Material::textured(checker()),
        Mat4::IDENTITY,
    );
    let cube = prims::cube();
    let ball = prims::sphere(0.6, 24, 12);
    let body = prims::capsule(0.35, 1.8, 16, 6);
    for i in 0..6 {
        let p = Vec3::new(i as f32 * 1.6, (i % 3) as f32 * 1.4 - 1.0, 0.0);
        s.add(
            &cube,
            Material::color(Color::rgb(180, 80, 60)),
            Mat4::trs(
                p + Vec3::Z * 0.5,
                Quat::from_axis_angle(Vec3::Z, i as f32 * 0.4),
                Vec3::ONE,
            ),
        );
        s.add(
            &ball,
            Material::color(Color::rgb(90, 140, 200)),
            Mat4::translation(p + Vec3::new(0.0, 1.2, 0.6)),
        );
    }
    for i in 0..10 {
        s.add(
            &body,
            Material::color(Color::rgb(170, 160, 140)),
            Mat4::translation(Vec3::new(2.0 + i as f32 * 0.8, 3.0, 0.0)),
        );
    }
    let mut glow = Material::color(Color::rgb(255, 180, 60));
    glow.unlit = true;
    s.add(&ball, glow, Mat4::translation(Vec3::new(3.0, -1.5, 1.8)));
    s
}

fn frame_with(scene: Scene3D, pos: Vec2, size: Vec2) -> Frame {
    let mut f = Frame::new(Size::new(40, 14));
    f.layer(0)
        .pixel_space(PixelSpace::cells(PixelFallback::HalfBlock))
        .scene3d(scene, pos, size);
    f.layer(1).text(
        termarc_core::Point::new(0, 0),
        "HP 100",
        Style::fg(Color::WHITE),
    );
    f
}

#[test]
fn a_lit_textured_fogged_scene_matches_the_cpu() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    let f = frame_with(demo_scene(), Vec2::new(0.0, 1.0), Vec2::new(40.0, 13.0));
    let (img, stats) = check(gpu, &mut r, &f);
    if let Some(dir) = std::env::var_os("SCREENSHOT_DIR") {
        let l = layout_for(&f);
        termarc_gpu::image_io::save_png(
            std::path::Path::new(&dir).join("mesh.png"),
            l.target.0,
            l.target.1,
            &img,
        )
        .unwrap();
    }
    assert_eq!(stats.meshes.scenes, 1);
    assert_eq!(stats.meshes.instances, 24);
    // a few draws, not one per instance: instances are grouped by mesh and texture
    assert!(img.chunks(4).any(|p| p[..3] != img[..3]), "not blank");
}

#[test]
fn clipped_and_offscreen_views_match_and_keep_their_shape() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    // partly off the left and bottom of the screen, and under a clip
    let mut f = Frame::new(Size::new(40, 14));
    f.layer_clipped(0, termarc_core::Rect::new(3, 2, 30, 9))
        .pixel_space(PixelSpace::cells(PixelFallback::HalfBlock))
        .scene3d(demo_scene(), Vec2::new(-7.5, 4.25), Vec2::new(36.0, 13.0));
    check(gpu, &mut r, &f);
}

#[test]
fn meshes_and_textures_upload_once() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    let s = demo_scene();
    let (_, first) = render(
        gpu,
        &mut r,
        &frame_with(s.clone(), Vec2::new(0.0, 1.0), Vec2::new(40.0, 13.0)),
    );
    assert!(first.meshes.mesh_bytes > 0 && first.meshes.texture_bytes > 0);
    let mut moved = s.clone();
    moved.camera.yaw += 0.2;
    let (_, second) = render(
        gpu,
        &mut r,
        &frame_with(moved, Vec2::new(0.0, 1.0), Vec2::new(40.0, 13.0)),
    );
    assert_eq!(
        (second.meshes.mesh_bytes, second.meshes.texture_bytes),
        (0, 0),
        "cached"
    );
    assert_eq!(r.mesh_cache(), (4, 1));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    #[test]
    fn random_scenes_and_cameras_match_the_cpu(
        cx in -8f32..8.0, cy in -8f32..8.0, cz in 0.5f32..6.0,
        yaw in -3.1f32..3.1, pitch in -1.2f32..0.4, fov in 0.5f32..1.8,
        objs in proptest::collection::vec((-6f32..6.0, -6f32..6.0, 0f32..2.0, 0.3f32..2.0, -3f32..3.0, 0u8..255), 1..20),
    ) {
        let Some(gpu) = device::shared() else { return Ok(()) };
        let mut r = renderer(gpu);
        let mut s = Scene3D::new(Camera3 { pos: Vec3::new(cx, cy, cz), yaw, pitch, fov_y: fov, ..Default::default() });
        s.add(&prims::plane(60.0, 12.0), Material::textured(checker()), Mat4::IDENTITY);
        let c = prims::cube();
        for (x, y, z, sc, rot, hue) in objs {
            s.add(&c, Material::color(Color::rgb(hue, 255 - hue, 120)), Mat4::trs(Vec3::new(x, y, z), Quat::from_axis_angle(Vec3::new(0.1, 0.3, 1.0), rot), Vec3::splat(sc)));
        }
        let f = frame_with(s, Vec2::new(0.0, 1.0), Vec2::new(40.0, 13.0));
        let (got, _) = render(gpu, &mut r, &f);
        let want = reference::render_frame(&f, layout_for(&f), r.cells().glyphs());
        let d = reference::compare(&got, &want, 2);
        prop_assert!(d.within(0.005), "GPU vs reference: {:?}", d);
    }
}

/// `TERMARC_BENCH=1 cargo test --release -p termarc-gpu --test mesh bench -- --nocapture`
#[test]
fn bench_meshes_at_1440p() {
    let Some(gpu) = device::shared() else { return };
    if std::env::var_os("TERMARC_BENCH").is_none() {
        return;
    }
    let mut r = renderer(gpu);
    {
        let mut f = Frame::new(Size::new(40, 14));
        f.layer(0).scene3d(
            atmosphere_scene(),
            Vec2::new(0.0, 0.0),
            Vec2::new(40.0, 14.0),
        );
        let layout = Layout::centred(f.size(), (64, 103), (2560, 1440));
        let t = Offscreen::new(gpu, 2560, 1440);
        r.render_to(gpu, &f, layout, &t.view);
        let _ = t.read(gpu);
        let k = 20;
        let start = std::time::Instant::now();
        for _ in 0..k {
            r.render_to(gpu, &f, layout, &t.view);
        }
        let _ = t.read(gpu);
        println!(
            "lit scene (3 shadow cascades at 512, 3 lamps, IBL, fog, bloom) at 2560x1440: {:?} per frame",
            start.elapsed() / k
        );
    }
    {
        use termarc_render::mesh::{BakedAnim, Instance, Skinning, lod, rig};
        let h = rig::humanoid();
        let bake = BakedAnim::bake(
            &h.skeleton,
            &[
                (h.clip("walk").unwrap(), 30.0, true),
                (h.clip("run").unwrap(), 30.0, true),
            ],
        );
        let chain = lod::LodChain::build(&h.mesh, 12.0, &[(0.08, 30.0), (0.15, f32::INFINITY)]);
        let proxy = lod::simplify(&h.mesh, 0.25);
        let mut s = atmosphere_scene();
        for i in 0..5_000usize {
            let p = Vec3::new(
                2.0 + (i % 70) as f32 * 0.7,
                (i / 70) as f32 * 0.7 - 25.0,
                0.0,
            );
            let d = (p - s.camera.pos).length();
            s.instances.push(
                Instance::new(
                    chain.pick(d).clone(),
                    Material::color(Color::rgb(120, 110, 90)),
                    Mat4::trs(p, Quat::from_axis_angle(Vec3::Z, i as f32), Vec3::ONE),
                )
                .posed(Skinning::Baked {
                    anim: bake.clone(),
                    frame: bake.frame(i % 2, i as f32 * 0.071),
                })
                // near ones cast through a coarse proxy, far ones not at all
                .casting(if d < 15.0 {
                    termarc_render::mesh::ShadowCast::Proxy(proxy.clone())
                } else {
                    termarc_render::mesh::ShadowCast::Off
                }),
            );
        }
        let mut f = Frame::new(Size::new(40, 14));
        f.layer(0)
            .scene3d(s, Vec2::new(0.0, 0.0), Vec2::new(40.0, 14.0));
        let layout = Layout::centred(f.size(), (64, 103), (2560, 1440));
        let t = Offscreen::new(gpu, 2560, 1440);
        let stats = r.render_to(gpu, &f, layout, &t.view);
        let _ = t.read(gpu);
        let k = 20;
        let start = std::time::Instant::now();
        for _ in 0..k {
            r.render_to(gpu, &f, layout, &t.view);
        }
        let _ = t.read(gpu);
        println!(
            "5000 baked figures with LOD (shadow proxies within 15 m), lit (shadows, lamps, IBL, fog, bloom): {} visible, {} triangles, {:?} per frame",
            stats.meshes.instances,
            stats.meshes.triangles,
            start.elapsed() / k
        );
    }
    for n in [1_000usize, 5_000] {
        let mut s = demo_scene();
        let body = prims::capsule(0.35, 1.8, 16, 6);
        for i in 0..n {
            let p = Vec3::new(
                2.0 + (i % 70) as f32 * 0.7,
                (i / 70) as f32 * 0.7 - 20.0,
                0.0,
            );
            s.add(
                &body,
                Material::color(Color::rgb(150, 140, 120)),
                Mat4::translation(p),
            );
        }
        let mut f = Frame::new(Size::new(40, 14));
        f.layer(0)
            .scene3d(s, Vec2::new(0.0, 0.0), Vec2::new(40.0, 14.0));
        let layout = Layout::centred(f.size(), (64, 103), (2560, 1440));
        let t = Offscreen::new(gpu, 2560, 1440);
        let stats = r.render_to(gpu, &f, layout, &t.view);
        let _ = t.read(gpu);
        let k = 20;
        let start = std::time::Instant::now();
        for _ in 0..k {
            r.render_to(gpu, &f, layout, &t.view);
        }
        let _ = t.read(gpu);
        println!(
            "{n} capsules ({} visible instances, {} triangles) at 2560x1440: {:?} per frame",
            stats.meshes.instances,
            stats.meshes.triangles,
            start.elapsed() / k
        );
    }
}

/// Smooth bumps: a normal map whose slopes change slowly (so per-pixel float order rarely
/// matters), with an ARM map of rougher grooves.
fn stone() -> Material {
    let n = 32u32;
    let base = MeshTexture::from_fn(n, n, |x, y| {
        let v = 120 + ((x * 7 + y * 3) % 40) as u8;
        [v, v - 10, v - 25, 255]
    });
    let normal = MeshTexture::from_fn_linear(n, n, |x, y| {
        let a = (x as f32 / n as f32 * std::f32::consts::TAU).sin() * 0.35;
        let b = (y as f32 / n as f32 * std::f32::consts::TAU).cos() * 0.35;
        let z = (1.0 - a * a - b * b).sqrt();
        let enc = |v: f32| ((v * 0.5 + 0.5) * 255.0).round() as u8;
        [enc(a), enc(b), enc(z), 255]
    });
    let arm = MeshTexture::from_fn_linear(n, n, |x, _| [230, 150 + (x % 8) as u8 * 10, 0, 255]);
    Material::pbr(base, normal, arm)
}

/// Everything R2 adds at once: PBR texture sets, a metal, an environment, cascaded sun
/// shadows, torches, height fog with light shafts, bloom and a filmic grade.
fn atmosphere_scene() -> Scene3D {
    use termarc_render::mesh::{Environment, PointLight, Post, Shadows};
    let mut s = Scene3D::new(Camera3 {
        pos: Vec3::new(-7.0, -4.0, 2.6),
        yaw: 0.45,
        pitch: -0.2,
        fov_y: 1.1,
        ..Default::default()
    });
    s.sun.dir = Vec3::new(-0.35, -0.75, -0.45).normalize();
    s.sun.color = Color::rgb(190, 205, 255);
    s.sun.intensity = 2.2;
    s.shadows = Shadows {
        enabled: true,
        cascades: 3,
        distance: 40.0,
        resolution: 512,
    };
    s.environment = Some(Environment::gradient(
        [0.10, 0.13, 0.22],
        [0.30, 0.28, 0.30],
        [0.05, 0.04, 0.04],
    ));
    s.environment_intensity = 1.0;
    s.fog = Fog3 {
        color: Color::rgb(40, 44, 56),
        density: 0.05,
        falloff: 0.35,
        height: 0.0,
        shafts: 0.6,
    };
    s.post = Post {
        exposure: 1.2,
        bloom: 0.5,
        bloom_threshold: 1.0,
        tonemap: true,
        saturation: 0.9,
        tint: Color::rgb(255, 245, 235),
    };
    s.add(&prims::plane(60.0, 8.0), stone(), Mat4::IDENTITY);
    let pillar = prims::cuboid(Vec3::new(0.6, 0.6, 4.0));
    for i in 0..5 {
        s.add(
            &pillar,
            stone(),
            Mat4::translation(Vec3::new(i as f32 * 2.5, 1.5, 2.0)),
        );
    }
    let ball = prims::sphere(0.7, 32, 16);
    let mut gold = Material::color(Color::rgb(230, 180, 90));
    gold.metallic = 1.0;
    gold.roughness = 0.35;
    s.add(&ball, gold, Mat4::translation(Vec3::new(3.0, -1.0, 0.7)));
    let flame = prims::sphere(0.12, 8, 4);
    for (i, c) in [
        (0.0, Color::rgb(255, 150, 60)),
        (5.0, Color::rgb(255, 120, 40)),
        (9.0, Color::rgb(255, 170, 80)),
    ] {
        let p = Vec3::new(i, -0.5, 1.4);
        s.lights.push(PointLight {
            pos: p,
            color: c,
            intensity: 4.0,
            radius: 6.0,
        });
        let mut m = Material::glow(c);
        m.emissive = c;
        m.emissive_strength = 4.0;
        m.unlit = false;
        s.add(&flame, m, Mat4::translation(p));
    }
    s
}

#[test]
fn shadows_lights_environment_fog_and_bloom_match_the_cpu() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    let f = frame_with(
        atmosphere_scene(),
        Vec2::new(0.0, 1.0),
        Vec2::new(40.0, 13.0),
    );
    let (img, _) = check(gpu, &mut r, &f);
    if let Some(dir) = std::env::var_os("SCREENSHOT_DIR") {
        let l = layout_for(&f);
        termarc_gpu::image_io::save_png(
            std::path::Path::new(&dir).join("mesh_atmosphere.png"),
            l.target.0,
            l.target.1,
            &img,
        )
        .unwrap();
        // and a big one to look at
        let mut big = Frame::new(Size::new(160, 50));
        big.layer(0).scene3d(
            atmosphere_scene(),
            Vec2::new(0.0, 0.0),
            Vec2::new(160.0, 50.0),
        );
        let (img, _) = render(gpu, &mut r, &big);
        let l = layout_for(&big);
        termarc_gpu::image_io::save_png(
            std::path::Path::new(&dir).join("mesh_atmosphere_big.png"),
            l.target.0,
            l.target.1,
            &img,
        )
        .unwrap();
    }
    // the simple quality (the terminal's) matches too
    let mut s = atmosphere_scene();
    s.quality = termarc_render::mesh::Quality::Simple;
    check(
        gpu,
        &mut r,
        &frame_with(s, Vec2::new(0.0, 1.0), Vec2::new(40.0, 13.0)),
    );
}

/// Posed figures (their own skin matrices) and a baked crowd, lit and shadowed.
fn skinned_scene() -> Scene3D {
    use termarc_render::mesh::{BakedAnim, Shadows, Skinning, rig};
    let h = rig::humanoid();
    let mut s = Scene3D::new(Camera3 {
        pos: Vec3::new(-4.5, -1.2, 1.6),
        yaw: 0.25,
        pitch: -0.12,
        fov_y: 0.9,
        ..Default::default()
    });
    s.sun.dir = Vec3::new(0.3, 0.6, -0.7).normalize();
    s.shadows = Shadows {
        enabled: true,
        cascades: 2,
        distance: 30.0,
        resolution: 512,
    };
    s.add(
        &prims::plane(60.0, 8.0),
        Material::textured(checker()),
        Mat4::IDENTITY,
    );
    let skin = Material::color(Color::rgb(190, 160, 140));
    for (i, (clip, t)) in [
        ("walk", 0.3),
        ("run", 0.1),
        ("roll", 0.2),
        ("slide", 0.0),
        ("attack", 0.22),
        ("idle", 0.5),
    ]
    .into_iter()
    .enumerate()
    {
        let pose = h.clip(clip).unwrap().sample(&h.skeleton, t);
        s.instances.push(
            termarc_render::mesh::Instance::new(
                h.mesh.clone(),
                skin.clone(),
                Mat4::trs(
                    Vec3::new(i as f32 * 1.2, (i % 2) as f32 * 1.1 - 0.5, 0.0),
                    Quat::from_axis_angle(Vec3::Z, 0.4 * i as f32 - 1.0),
                    Vec3::ONE,
                ),
            )
            .posed(Skinning::Pose(pose.skin(&h.skeleton))),
        );
    }
    let walk = h.clip("walk").unwrap();
    let run = h.clip("run").unwrap();
    let bake = BakedAnim::bake(&h.skeleton, &[(walk, 30.0, true), (run, 30.0, true)]);
    // a cut-out fence (drawn by the discard pipeline, after the opaque ones)
    let fence = MeshTexture::from_fn(4, 4, |x, y| {
        if (x + y) % 2 == 0 {
            [90, 70, 50, 255]
        } else {
            [0, 0, 0, 0]
        }
    });
    assert!(fence.cutout && !checker().cutout);
    s.add(
        &prims::cuboid(Vec3::new(0.05, 2.0, 0.6)),
        Material::textured(fence),
        Mat4::translation(Vec3::new(2.5, 1.5, 0.6)),
    );
    let crowd = Material::color(Color::rgb(110, 120, 90));
    let proxy = termarc_render::mesh::lod::simplify(&h.mesh, 0.15);
    for i in 0..24 {
        // a third cast their own mesh, a third a coarse proxy, a third nothing
        let cast = match i % 3 {
            0 => termarc_render::mesh::ShadowCast::Mesh,
            1 => termarc_render::mesh::ShadowCast::Proxy(proxy.clone()),
            _ => termarc_render::mesh::ShadowCast::Off,
        };
        let clip = i % 2;
        let frame = bake.frame(clip, i as f32 * 0.13);
        s.instances.push(
            termarc_render::mesh::Instance::new(
                h.mesh.clone(),
                crowd.clone(),
                Mat4::trs(
                    Vec3::new(6.0 + (i % 6) as f32 * 1.1, (i / 6) as f32 * 1.3 - 2.0, 0.0),
                    Quat::from_axis_angle(Vec3::Z, std::f32::consts::PI),
                    Vec3::ONE,
                ),
            )
            .posed(Skinning::Baked {
                anim: bake.clone(),
                frame,
            })
            .casting(cast),
        );
    }
    s
}

#[test]
fn skinned_figures_and_baked_crowds_match_the_cpu() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    let f = frame_with(skinned_scene(), Vec2::new(0.0, 1.0), Vec2::new(40.0, 13.0));
    let (_, stats) = check(gpu, &mut r, &f);
    assert_eq!(stats.meshes.instances, 32);
    if let Some(dir) = std::env::var_os("SCREENSHOT_DIR") {
        let mut big = Frame::new(Size::new(160, 50));
        big.layer(0)
            .scene3d(skinned_scene(), Vec2::new(0.0, 0.0), Vec2::new(160.0, 50.0));
        let (img, _) = render(gpu, &mut r, &big);
        let l = layout_for(&big);
        termarc_gpu::image_io::save_png(
            std::path::Path::new(&dir).join("mesh_skinned_big.png"),
            l.target.0,
            l.target.1,
            &img,
        )
        .unwrap();
    }
}
