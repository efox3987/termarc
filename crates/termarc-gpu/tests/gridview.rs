//! Grid-world 3D on the GPU against the CPU caster.
#![allow(missing_docs)]

use proptest::prelude::*;
use termarc_core::{Color, Rect, Size, Vec2};
use termarc_gpu::cells::Layout;
use termarc_gpu::device::{self, Gpu, Offscreen, TARGET_FORMAT};
use termarc_gpu::font::{Fonts, cell_metrics};
use termarc_gpu::reference;
use termarc_gpu::renderer::{FrameRenderer, FrameStats};
use termarc_render::raycast::*;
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

fn check(gpu: &Gpu, r: &mut FrameRenderer, frame: &Frame) -> Vec<u8> {
    let (got, _) = render(gpu, r, frame);
    let want = reference::render_frame(frame, layout_for(frame), r.cells().glyphs());
    let d = reference::compare(&got, &want, 2);
    assert!(d.within(0.005), "GPU vs reference: {d:?}");
    got
}

fn renderer(gpu: &Gpu) -> FrameRenderer {
    FrameRenderer::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), PX)
}

/// Smooth-ish procedural textures (tests compare per pixel; texel edges are where tiny float
/// differences can pick a neighbouring texel).
fn textures() -> TextureSet {
    TextureSet::new(
        (0..6u32)
            .map(|i| {
                Texture::from_fn(move |x, y| {
                    let b = ((x / 16 + y / 16) % 2) as u8 * 40;
                    let glow = if i == 5 && (8..24).contains(&y) {
                        60
                    } else {
                        255
                    };
                    let a = if i == 4 && (x as i32 - 32).abs() + (y as i32 - 32).abs() > 28 {
                        0
                    } else {
                        glow
                    };
                    [60 + (i * 25) as u8 + b, 110 + b, 160 - (i * 20) as u8, a]
                })
            })
            .collect(),
    )
}

fn demo_world() -> GridWorld {
    let rows = [
        "################",
        "#..............#",
        "#..##....2222..#",
        "#..##....2222..#",
        "#.......D......#",
        "#..............#",
        "#....3333......#",
        "################",
    ];
    let w = GridWorld::new(16, 8, Cell::solid(1));
    w.edit(|set| {
        for (y, r) in rows.iter().enumerate() {
            for (x, ch) in r.chars().enumerate() {
                let c = match ch {
                    '#' => Cell::solid(1),
                    'D' => Cell {
                        closed: 0.6,
                        ..Cell::open(0.0, 1.6, 3, 2, 0)
                    },
                    '2' => Cell::open(0.4, 1.6, 2, 2, 0),
                    '3' => Cell {
                        flags: SKY,
                        ..Cell::open(0.0, 1.0, 5, 2, 0)
                    },
                    _ => Cell::open(0.0, 1.6, 1, 2, 0),
                };
                set(x as u32, y as u32, c);
            }
        }
    });
    w
}

fn scene_frame(view: GridView) -> Frame {
    let mut f = Frame::new(Size::new(40, 14));
    f.layer(0)
        .pixel_space(PixelSpace::cells(PixelFallback::HalfBlock))
        .grid_view(view, Vec2::new(0.0, 1.0), Vec2::new(40.0, 13.0));
    f.layer(1).text(
        termarc_core::Point::new(0, 0),
        "HEALTH 100   AMMO 24",
        Style::fg(Color::WHITE),
    );
    f
}

fn demo_view(world: GridWorld) -> GridView {
    let mut v = GridView::new(
        world,
        textures(),
        ViewCamera {
            pos: Vec3::new(1.6, 5.2, 0.8),
            yaw: -0.35,
            pitch: 0.05,
            fov: 1.5,
        },
    );
    v.ambient = Color::rgb(70, 70, 85);
    v.fog = Fog {
        color: Color::rgb(20, 18, 30),
        density: 0.06,
    };
    v.lights.push(
        Light3::new(Vec3::new(6.5, 4.5, 1.2), 9.0)
            .color(Color::rgb(255, 200, 140))
            .size(0.25),
    );
    v.lights.push(
        Light3::new(Vec3::new(12.5, 1.5, 1.0), 7.0)
            .color(Color::rgb(120, 180, 255))
            .intensity(1.5),
    );
    for (i, x) in [5.5f32, 9.0, 12.0].iter().enumerate() {
        v.sprites.push(Sprite {
            pos: Vec3::new(*x, 4.5 - i as f32 * 0.8, 0.0),
            width: 0.9,
            height: 1.1,
            tex: 4,
            tint: Color::rgb(255, 220, 200),
            bright: i == 2,
        });
    }
    v
}

#[test]
fn a_lit_scene_with_sprites_doors_steps_and_sky_matches_the_cpu() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    let f = scene_frame(demo_view(demo_world()));
    let img = check(gpu, &mut r, &f);
    if let Some(dir) = std::env::var_os("SCREENSHOT_DIR") {
        let l = layout_for(&f);
        termarc_gpu::image_io::save_png(
            std::path::Path::new(&dir).join("gridview.png"),
            l.target.0,
            l.target.1,
            &img,
        )
        .unwrap();
    }
    // the view isn't blank and the HUD cells draw over it
    assert!(img.chunks(4).any(|p| p[..3] != img[..3]));
}

#[test]
fn world_edits_upload_only_changed_rows() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    let world = demo_world();
    let f = scene_frame(demo_view(world.clone()));
    let (_, s) = render(gpu, &mut r, &f);
    assert_eq!(s.views.world_bytes, 16 * 8 * 16);
    assert!(s.views.texture_bytes > 0);
    let (_, s) = render(gpu, &mut r, &f);
    assert_eq!((s.views.world_bytes, s.views.texture_bytes), (0, 0));
    // open the door
    world.set(8, 4, Cell::open(0.0, 1.6, 3, 2, 0));
    let f = scene_frame(demo_view(world.clone()));
    let (partial, s) = render(gpu, &mut r, &f);
    assert_eq!(s.views.world_bytes, 16 * 16, "one row");
    let mut fresh = renderer(gpu);
    let (full, _) = render(gpu, &mut fresh, &f);
    assert_eq!(partial, full);
}

#[test]
fn clipped_views_and_hard_shadows_match() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    let mut v = demo_view(demo_world());
    v.lights[0].size = 0.0;
    v.shadows = true;
    let mut f = Frame::new(Size::new(40, 14));
    f.layer_clipped(0, Rect::new(5, 2, 20, 8))
        .pixel_space(PixelSpace::cells(PixelFallback::HalfBlock))
        .grid_view(v.clone(), Vec2::new(2.0, 0.0), Vec2::new(30.0, 12.0));
    check(gpu, &mut r, &f);
    v.shadows = false;
    check(gpu, &mut r, &scene_frame(v));
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(12))]

    #[test]
    fn random_worlds_and_cameras_match_the_cpu(
        cells in prop::collection::vec(any::<u8>(), 100),
        x in 1.2f32..8.8, y in 1.2f32..8.8, yaw in 0f32..std::f32::consts::TAU, pitch in -0.5f32..0.5,
        lights in prop::collection::vec((1.0f32..9.0, 1.0f32..9.0, 0.2f32..1.4, 0f32..0.4), 0..4),
    ) {
        let Some(gpu) = device::shared() else { return Ok(()) };
        let w = GridWorld::new(10, 10, Cell::solid(1));
        w.edit(|set| {
            for yy in 1..9u32 {
                for xx in 1..9u32 {
                    let k = cells[(yy * 10 + xx) as usize];
                    let c = match k % 7 {
                        0 => Cell::solid(1),
                        1 => Cell::open(0.3, 1.5, 2, 2, 0),
                        2 => Cell { closed: 0.5, ..Cell::open(0.0, 1.5, 3, 2, 0) },
                        3 => Cell { flags: SKY, ..Cell::open(0.0, 1.5, 1, 2, 0) },
                        _ => Cell::open(0.0, 1.5, 1, 2, 0),
                    };
                    set(xx, yy, c);
                }
            }
        });
        let open = w.cell(x.floor() as i32, y.floor() as i32).is_some_and(|c| !c.is_solid() && c.floor < 0.6 && c.top() > 0.8);
        prop_assume!(open);
        let mut v = GridView::new(w, textures(), ViewCamera { pos: Vec3::new(x, y, 0.7), yaw, pitch, fov: 1.3 });
        v.ambient = Color::rgb(60, 60, 60);
        for (lx, ly, lz, size) in lights {
            v.lights.push(Light3::new(Vec3::new(lx, ly, lz), 6.0).size(size));
        }
        let f = scene_frame(v);
        let mut r = renderer(gpu);
        let (got, _) = render(gpu, &mut r, &f);
        let want = reference::render_frame(&f, layout_for(&f), r.cells().glyphs());
        let d = reference::compare(&got, &want, 2);
        prop_assert!(d.within(0.005), "{:?}", d);
    }
}

#[test]
fn bench_view_at_1440p() {
    let Some(gpu) = device::shared() else { return };
    if std::env::var_os("TERMARC_BENCH").is_none() {
        return;
    }
    let mut r = renderer(gpu);
    let f = scene_frame(demo_view(demo_world()));
    let layout = Layout::centred(f.size(), (64, 110), (2560, 1440));
    let t = Offscreen::new(gpu, 2560, 1440);
    r.render_to(gpu, &f, layout, &t.view);
    let _ = t.read(gpu);
    let n = 20;
    let start = std::time::Instant::now();
    for _ in 0..n {
        r.render_to(gpu, &f, layout, &t.view);
    }
    let _ = t.read(gpu);
    println!(
        "grid view at 2560x1440: {:?} per frame",
        start.elapsed() / n
    );
}
