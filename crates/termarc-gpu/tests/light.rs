//! Ray-traced lighting on the GPU against the CPU tracer.
#![allow(missing_docs)]

use proptest::prelude::*;
use termarc_core::{Color, Glyph, Rect, Size, Vec2};
use termarc_gpu::cells::Layout;
use termarc_gpu::device::{self, Gpu, Offscreen, TARGET_FORMAT};
use termarc_gpu::font::{Fonts, cell_metrics};
use termarc_gpu::reference;
use termarc_gpu::renderer::{FrameRenderer, FrameStats};
use termarc_render::light::{Cone, Light, LightMode, LightScene, Occluders};
use termarc_render::{Frame, PixelSpace, Shape, Style};

const PX: f32 = 12.0;

fn v(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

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

fn renderer(gpu: &Gpu) -> FrameRenderer {
    FrameRenderer::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), PX)
}

fn check(gpu: &Gpu, r: &mut FrameRenderer, frame: &Frame) -> Vec<u8> {
    let (got, _) = render(gpu, r, frame);
    let down = r.light_downscale();
    let want = reference::render_frame_with(frame, layout_for(frame), r.cells().glyphs(), down);
    let d = reference::compare(&got, &want, 2);
    assert!(d.within(0.005), "GPU vs reference: {d:?}");
    got
}

/// A lit room: a bright floor of cells and a light scene in Braille-dot units.
fn room(occ: &Occluders, lights: Vec<Light>, mode: LightMode) -> Frame {
    let (w, h) = occ.size();
    let mut f = Frame::new(Size::new((w / 2) as u16, (h / 4) as u16));
    let all = Rect::new(0, 0, i32::from(f.size().w), i32::from(f.size().h));
    f.layer(0).fill(
        all,
        Glyph::new('·')
            .fg(Color::rgb(200, 190, 170))
            .bg(Color::rgb(170, 160, 150)),
    );
    {
        let mut l = f.layer(1);
        l.pixel_space(PixelSpace::braille_dots());
        occ.read(|d| {
            for y in 0..h {
                for x in 0..w {
                    if d.blocks(x as i32, y as i32) {
                        let min = v(x as f32, y as f32);
                        l.shape(
                            Shape::Rect {
                                min,
                                max: min + v(1.0, 1.0),
                                radius: 0.0,
                                stroke: None,
                            },
                            Color::rgb(90, 80, 70),
                        );
                    }
                }
            }
        });
        let mut scene = LightScene::new(occ.clone());
        scene.ambient = Color::rgb(25, 25, 35);
        scene.lights = lights;
        scene.mode = mode;
        l.light(scene);
    }
    f.layer(2).text(
        termarc_core::Point::new(1, 0),
        "HUD above light",
        Style::fg(Color::WHITE),
    );
    f
}

fn walls(w: u32, h: u32, cells: &[(u32, u32)]) -> Occluders {
    let o = Occluders::new(w, h);
    o.edit(|set| {
        for &(x, y) in cells {
            set(x, y, true);
        }
    });
    o
}

#[test]
fn hard_and_soft_shadows_match_the_cpu() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    let mut cells = Vec::new();
    for y in 8..30 {
        cells.push((30, y));
    }
    for x in 40..60 {
        cells.push((x, 20));
    }
    let occ = walls(80, 48, &cells);
    for size in [0.0, 1.5] {
        let f = room(
            &occ,
            vec![
                Light::point(v(14.0, 18.0), 60.0)
                    .size(size)
                    .color(Color::rgb(255, 210, 160)),
                Light::point(v(66.0, 36.0), 30.0)
                    .size(size)
                    .color(Color::rgb(120, 180, 255))
                    .intensity(1.6),
            ],
            LightMode::Multiply,
        );
        let img = check(gpu, &mut r, &f);
        // behind the wall from the first light is darker than in front of it
        let w = layout_for(&f).target.0;
        let lum = |x: u32, y: u32| {
            let i = ((y * w + x) * 4) as usize;
            u32::from(img[i]) + u32::from(img[i + 1]) + u32::from(img[i + 2])
        };
        let cell = cell_metrics(PX);
        let dot = |dx: f32, dy: f32| {
            (
                (dx / 2.0 * cell.width as f32) as u32,
                (dy / 4.0 * cell.height as f32) as u32,
            )
        };
        let (fx, fy) = dot(24.0, 18.0);
        let (bx, by) = dot(36.0, 18.0);
        assert!(
            lum(fx, fy) > lum(bx, by) + 60,
            "shadow: {} vs {}",
            lum(fx, fy),
            lum(bx, by)
        );
    }
}

#[test]
fn cones_add_mode_and_clips_match() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    let occ = walls(64, 32, &[(20, 10), (21, 10), (20, 11), (21, 11)]);
    let cone = Light::point(v(8.0, 12.0), 50.0).size(1.0).cone(Cone {
        direction: 0.2,
        half_angle: 0.35,
        softness: 0.2,
    });
    let f = room(&occ, vec![cone], LightMode::Multiply);
    check(gpu, &mut r, &f);
    let f = room(
        &occ,
        vec![Light::point(v(40.0, 16.0), 14.0).color(Color::rgb(80, 40, 10))],
        LightMode::Add,
    );
    check(gpu, &mut r, &f);
    // a clipped light layer only touches its clip
    let mut f = room(&occ, vec![], LightMode::Multiply);
    let mut scene = LightScene::new(occ.clone());
    scene.lights.push(Light::point(v(30.0, 16.0), 40.0));
    f.layer_clipped(3, Rect::new(4, 2, 10, 4))
        .pixel_space(PixelSpace::braille_dots())
        .light(scene);
    check(gpu, &mut r, &f);
}

#[test]
fn many_lights_cull_per_tile_and_keep_order() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    let mut cells = Vec::new();
    for x in (0..96).step_by(12) {
        for y in 6..40 {
            if y % 9 != 0 {
                cells.push((x, y));
            }
        }
    }
    let occ = walls(96, 48, &cells);
    let lights: Vec<Light> = (0..64)
        .map(|i| {
            let x = 3.0 + (i % 16) as f32 * 5.9;
            let y = 4.0 + (i / 16) as f32 * 11.0;
            let c = Color::rgb(
                80 + (i * 37 % 170) as u8,
                80 + (i * 53 % 170) as u8,
                80 + (i * 71 % 170) as u8,
            );
            Light::point(v(x, y), 9.0 + (i % 5) as f32 * 3.0)
                .size(0.8)
                .color(c)
                .intensity(0.7)
        })
        .collect();
    let f = room(&occ, lights, LightMode::Multiply);
    let (_, stats) = render(gpu, &mut r, &f);
    assert_eq!(stats.lights.maps, 1);
    check(gpu, &mut r, &f);
}

#[test]
fn occluder_edits_upload_only_their_region() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    let occ = walls(80, 48, &[(30, 10), (30, 11), (30, 12)]);
    let lights = vec![Light::point(v(20.0, 20.0), 50.0).size(1.0)];
    let f = room(&occ, lights.clone(), LightMode::Multiply);
    let (_, s) = render(gpu, &mut r, &f);
    assert_eq!(
        s.lights.occluder_bytes,
        80 * 48,
        "the first frame uploads everything"
    );
    let (_, s) = render(gpu, &mut r, &f);
    assert_eq!(s.lights.occluder_bytes, 0, "nothing changed");
    occ.edit(|set| {
        set(50, 30, true);
        set(52, 31, true);
    });
    let f = room(&occ, lights, LightMode::Multiply);
    let (partial, s) = render(gpu, &mut r, &f);
    assert_eq!(s.lights.occluder_bytes, 3 * 2);
    // the same as a fresh renderer uploading everything
    let mut fresh = renderer(gpu);
    let (full, _) = render(gpu, &mut fresh, &f);
    assert_eq!(partial, full);
    check(gpu, &mut r, &f);
}

#[test]
fn downscale_one_matches_too() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    r.set_light_downscale(1);
    let occ = walls(48, 24, &[(10, 4), (11, 5), (12, 6), (13, 7), (14, 8)]);
    let f = room(
        &occ,
        vec![Light::point(v(6.0, 12.0), 40.0).size(2.0)],
        LightMode::Multiply,
    );
    check(gpu, &mut r, &f);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(16))]

    #[test]
    fn random_lit_scenes_match_the_cpu(
        cells in prop::collection::vec((0u32..48, 0u32..24), 0..60),
        lights in prop::collection::vec((0f32..48.0, 0f32..24.0, 4f32..40.0, 0f32..2.5, 0u8..=255, 0u8..=255, 0u8..=255), 1..6),
        add in any::<bool>(),
    ) {
        let Some(gpu) = device::shared() else { return Ok(()) };
        let mut r = renderer(gpu);
        let occ = walls(48, 24, &cells);
        let lights = lights
            .into_iter()
            .map(|(x, y, rad, size, cr, cg, cb)| Light::point(v(x, y), rad).size(size).color(Color::rgb(cr, cg, cb)))
            .collect();
        let mode = if add { LightMode::Add } else { LightMode::Multiply };
        let f = room(&occ, lights, mode);
        let (got, _) = render(gpu, &mut r, &f);
        let down = r.light_downscale();
        let want = reference::render_frame_with(&f, layout_for(&f), r.cells().glyphs(), down);
        let d = reference::compare(&got, &want, 2);
        prop_assert!(d.within(0.005), "{:?}", d);
    }
}

#[test]
fn bench_64_lights_at_1440p() {
    let Some(gpu) = device::shared() else { return };
    if std::env::var_os("TERMARC_BENCH").is_none() {
        return;
    }
    let mut r = renderer(gpu);
    // a 2560x1440 target: 320x192 dots at 8x7.5 px per dot
    let mut cells = Vec::new();
    for x in (0..320).step_by(40) {
        for y in 0..192 {
            if y % 30 > 8 {
                cells.push((x, y));
            }
        }
    }
    let occ = walls(320, 192, &cells);
    let lights: Vec<Light> = (0..64)
        .map(|i| {
            Light::point(
                v(10.0 + (i % 16) as f32 * 19.0, 12.0 + (i / 16) as f32 * 45.0),
                40.0,
            )
            .size(1.5)
        })
        .collect();
    let t = Offscreen::new(gpu, 2560, 1440);
    let mut time = |f: &Frame| {
        let layout = Layout::centred(f.size(), (16, 30), (2560, 1440));
        r.render_to(gpu, f, layout, &t.view);
        let _ = t.read(gpu);
        let n = 20;
        let start = std::time::Instant::now();
        for _ in 0..n {
            r.render_to(gpu, f, layout, &t.view);
        }
        let _ = t.read(gpu);
        start.elapsed() / n
    };
    let unlit = time(&room(&occ, vec![], LightMode::Multiply));
    let lit = time(&room(&occ, lights, LightMode::Multiply));
    println!("64 soft lights at 2560x1440: {lit:?} per frame ({unlit:?} without lights)");
}
