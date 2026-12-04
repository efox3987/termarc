//! Fault injection: lost surfaces, resize storms, degenerate sizes and font-size changes
//! mid-run. The renderer must recover by re-uploading and draw exactly what a fresh one would.
#![allow(missing_docs)]

use termarc_core::{Color, Glyph, Point, Rect, Size, Vec2};
use termarc_gpu::cells::Layout;
use termarc_gpu::device::{self, Gpu, Offscreen, TARGET_FORMAT};
use termarc_gpu::font::{Fonts, cell_metrics};
use termarc_gpu::reference;
use termarc_gpu::renderer::FrameRenderer;
use termarc_render::light::{Light, LightScene, Occluders};
use termarc_render::{Frame, Image, PixelSpace, Shape, Style};

fn layout(size: Size, px: f32) -> Layout {
    let m = cell_metrics(px);
    Layout::centred(
        size,
        (m.width, m.height),
        (
            u32::from(size.w).max(1) * m.width,
            u32::from(size.h).max(1) * m.height,
        ),
    )
}

fn render(gpu: &Gpu, r: &mut FrameRenderer, frame: &Frame, px: f32) -> Vec<u8> {
    let l = layout(frame.size(), px);
    let t = Offscreen::new(gpu, l.target.0, l.target.1);
    r.render_to(gpu, frame, l, &t.view);
    t.read(gpu)
}

/// Every kind of content: text, a shape, an image, and a light over all of it.
struct Scene {
    occ: Occluders,
    img: Image,
}

impl Scene {
    fn new() -> Scene {
        let occ = Occluders::new(40, 12);
        occ.edit(|set| {
            for y in 2..10 {
                set(20, y, true);
            }
        });
        Scene {
            occ,
            img: Image::new(16, 8),
        }
    }

    fn frame(&self, size: Size, i: u32) -> Frame {
        self.img
            .edit(|e| e.fill((i % 14, i % 6, 2, 2), [255, (i * 20) as u8, 40, 255]));
        let mut f = Frame::new(size);
        f.layer(0).fill(
            Rect::new(0, 0, i32::from(size.w), i32::from(size.h)),
            Glyph::new('░')
                .fg(Color::rgb(120, 110, 100))
                .bg(Color::rgb(60, 60, 70)),
        );
        f.layer(0).text(
            Point::new(1, 1),
            format!("frame {i}"),
            Style::fg(Color::WHITE),
        );
        f.layer(1)
            .pixel_space(PixelSpace::half_blocks())
            .shape(
                Shape::Disc {
                    center: Vec2::new(8.0 + i as f32, 10.0),
                    radius: 4.0,
                },
                Color::rgb(80, 200, 255),
            )
            .image(&self.img, Vec2::new(24.0, 2.0), Vec2::new(16.0, 8.0));
        let mut s = LightScene::new(self.occ.clone());
        s.ambient = Color::rgb(40, 40, 50);
        s.lights
            .push(Light::point(Vec2::new(6.0 + (i % 5) as f32, 6.0), 30.0).size(1.0));
        f.layer(2).light(s);
        f.layer(3)
            .text(Point::new(0, 0), "HUD", Style::fg(Color::rgb(255, 255, 0)));
        f
    }
}

#[test]
fn a_lost_surface_redraws_exactly() {
    let Some(gpu) = device::shared() else { return };
    let scene = Scene::new();
    let size = Size::new(40, 12);
    let mut steady = FrameRenderer::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), 12.0);
    let mut lossy = FrameRenderer::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), 12.0);
    for i in 0..12 {
        let f = scene.frame(size, i);
        let a = render(gpu, &mut steady, &f, 12.0);
        // what the window does on Lost/Outdated: forget every upload, draw the next frame
        // from scratch
        if i % 3 == 1 {
            lossy.invalidate();
        }
        let b = render(gpu, &mut lossy, &f, 12.0);
        assert_eq!(
            a, b,
            "frame {i}: recovery differs from an uninterrupted renderer"
        );
    }
}

#[test]
fn a_resize_storm_stays_correct() {
    let Some(gpu) = device::shared() else { return };
    let scene = Scene::new();
    let mut r = FrameRenderer::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), 12.0);
    let sizes = [
        (40, 12),
        (7, 3),
        (90, 30),
        (1, 1),
        (40, 12),
        (41, 13),
        (12, 40),
        (40, 12),
    ];
    for (i, &(w, h)) in sizes.iter().cycle().take(24).enumerate() {
        let size = Size::new(w, h);
        let f = scene.frame(size, i as u32);
        let got = render(gpu, &mut r, &f, 12.0);
        let want = reference::render_frame(&f, layout(size, 12.0), r.cells().glyphs());
        let d = reference::compare(&got, &want, 2);
        assert!(d.within(0.005), "step {i} at {w}x{h}: {d:?}");
    }
}

#[test]
fn degenerate_frames_do_not_panic() {
    let Some(gpu) = device::shared() else { return };
    let scene = Scene::new();
    let mut r = FrameRenderer::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), 12.0);
    // a zero-size grid (a minimised window reports no cells), then back to normal
    for (i, &(w, h)) in [(0, 0), (0, 5), (5, 0), (40, 12), (0, 0), (40, 12)]
        .iter()
        .enumerate()
    {
        let f = scene.frame(Size::new(w, h), i as u32);
        let _ = render(gpu, &mut r, &f, 12.0);
    }
    // the frame after is still right
    let f = scene.frame(Size::new(40, 12), 99);
    let got = render(gpu, &mut r, &f, 12.0);
    let want = reference::render_frame(&f, layout(f.size(), 12.0), r.cells().glyphs());
    assert!(reference::compare(&got, &want, 2).within(0.005));
}

#[test]
fn a_scale_change_mid_run_re_rasterises_glyphs() {
    let Some(gpu) = device::shared() else { return };
    let scene = Scene::new();
    let size = Size::new(40, 12);
    let mut r = FrameRenderer::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), 12.0);
    // what a move to a monitor with another scale factor does: a new font size, same grid
    for (i, px) in [12.0, 24.0, 12.0, 18.0, 30.0].into_iter().enumerate() {
        r.cells().set_font_px(px);
        let f = scene.frame(size, i as u32);
        let got = render(gpu, &mut r, &f, px);
        let mut fresh = FrameRenderer::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), px);
        let want = render(gpu, &mut fresh, &f, px);
        let d = reference::compare(&got, &want, 0);
        assert!(d.within(0.0), "{px}px after a change: {d:?}");
    }
}
