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
