//! Pixel graphics on the GPU: bands, shapes, points and images against the CPU reference.
#![allow(missing_docs)]

use proptest::prelude::*;
use termarc_core::{Color, Glyph, Point, Rect, Size, Vec2};
use termarc_gpu::cells::Layout;
use termarc_gpu::device::{self, Gpu, Offscreen, TARGET_FORMAT};
use termarc_gpu::font::{Fonts, cell_metrics};
use termarc_gpu::frame::{Band, bands};
use termarc_gpu::reference;
use termarc_gpu::renderer::{FrameRenderer, FrameStats};
use termarc_render::{
    Cap, Frame, Image, PixelFallback, PixelSpace, Points, Sampling, Shape, Style,
};

fn v(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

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

fn renderer(gpu: &Gpu) -> FrameRenderer {
    FrameRenderer::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), PX)
}

/// GPU vs reference, with the project tolerance; returns the GPU image.
fn check(gpu: &Gpu, r: &mut FrameRenderer, frame: &Frame) -> Vec<u8> {
    let (got, _) = render(gpu, r, frame);
    let want = reference::render_frame(frame, layout_for(frame), r.cells().glyphs());
    let d = reference::compare(&got, &want, 2);
    assert!(d.within(0.005), "GPU vs reference: {d:?}");
    got
}

fn pixel(img: &[u8], frame: &Frame, x: u32, y: u32) -> [u8; 3] {
    let w = layout_for(frame).target.0;
    let i = ((y * w + x) * 4) as usize;
    [img[i], img[i + 1], img[i + 2]]
}

fn all_shapes() -> Vec<Shape> {
    vec![
        Shape::Line {
            a: v(2.0, 2.0),
            b: v(40.0, 26.0),
            width: 1.0,
            cap: Cap::Round,
        },
        Shape::Line {
            a: v(6.0, 16.0),
            b: v(36.0, 20.0),
            width: 5.0,
            cap: Cap::Square,
        },
        Shape::Polyline {
            points: vec![v(2.0, 28.0), v(14.0, 4.0), v(26.0, 28.0), v(40.0, 4.0)],
            width: 1.5,
            closed: false,
        },
        Shape::Polyline {
            points: vec![v(5.0, 5.0), v(20.0, 6.0), v(12.0, 20.0)],
            width: 2.0,
            closed: true,
        },
        Shape::Circle {
            center: v(22.0, 16.0),
            radius: 12.0,
            width: 1.0,
        },
        Shape::Disc {
            center: v(22.0, 16.0),
            radius: 10.0,
        },
        Shape::Rect {
            min: v(4.0, 4.0),
            max: v(40.0, 28.0),
            radius: 0.0,
            stroke: None,
        },
        Shape::Rect {
            min: v(4.0, 4.0),
            max: v(40.0, 28.0),
            radius: 8.0,
            stroke: Some(1.5),
        },
        Shape::Rect {
            min: v(10.0, 8.0),
            max: v(30.0, 24.0),
            radius: 4.0,
            stroke: None,
        },
        Shape::Polygon {
            points: vec![v(22.0, 2.0), v(42.0, 30.0), v(2.0, 30.0)],
        },
        Shape::Polygon {
            points: vec![v(5.0, 5.0), v(40.0, 8.0), v(10.0, 28.0), v(35.0, 26.0)],
        },
    ]
}

#[test]
fn frames_without_pixels_are_one_band_drawn_as_before() {
    let mut f = Frame::new(Size::new(10, 3));
    f.layer(0).text(Point::new(0, 0), "hi", Style::DEFAULT);
    f.layer(5).glyph(Point::new(2, 2), '#');
    let b = bands(&f);
    assert_eq!(b.len(), 1);
    assert!(
        matches!(&b[0], Band::Cells(c) if std::ptr::eq(c.frame(), &f)),
        "no copy"
    );
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    let (_, s) = render(gpu, &mut r, &f);
    assert_eq!((s.bands, s.cell_bands, s.draws, s.prims), (1, 1, 1, 0));
}

#[test]
fn bands_follow_z_order_and_command_order() {
    let mut f = Frame::new(Size::new(10, 3));
    f.layer(3).glyph(Point::new(0, 0), 'c');
    f.layer(1).shape(
        Shape::Disc {
            center: v(1.0, 1.0),
            radius: 1.0,
        },
        Color::RED,
    );
    {
        let mut l = f.layer(2);
        l.glyph(Point::new(1, 1), 'a');
        l.shape(
            Shape::Disc {
                center: v(2.0, 2.0),
                radius: 1.0,
            },
            Color::RED,
        );
        l.glyph(Point::new(1, 2), 'b');
    }
    f.layer(2).glyph(Point::new(3, 0), 'd');
    let kinds: Vec<&str> = bands(&f)
        .iter()
        .map(|b| match b {
            Band::Cells(_) => "cells",
            Band::Pixels(_) => "pixels",
        })
        .collect();
    // z1 disc | z2 'a' | z2 disc | z2 'b', z2 'd', z3 'c'
    assert_eq!(kinds, ["pixels", "cells", "pixels", "cells"]);
    let b = bands(&f);
    let Band::Cells(last) = &b[3] else {
        unreachable!()
    };
    let text = termarc_render::CellBuffer::rasterize(last.frame()).to_text();
    assert!(text.contains('b') && text.contains('c') && text.contains('d') && !text.contains('a'));
}

#[test]
fn every_shape_matches_the_reference_at_several_scales() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    for space in [
        PixelSpace::braille_dots(),
        PixelSpace::half_blocks(),
        PixelSpace {
            units_per_cell: v(6.0, 12.0),
            origin: v(1.5, 0.25),
            fallback: PixelFallback::Braille,
        },
    ] {
        for (i, shape) in all_shapes().into_iter().enumerate() {
            let mut f = Frame::new(Size::new(24, 8));
            f.layer(0)
                .pixel_space(space)
                .shape(shape.clone(), Color::rgb(250, 200, 40));
            // translucent copy on top, offset
            f.layer(1)
                .pixel_space(space.at(v(space.origin.x + 0.5, space.origin.y)))
                .shape_alpha(shape, Color::rgb(40, 120, 250), 128);
            let img = check(gpu, &mut r, &f);
            assert!(
                img.chunks(4).any(|p| p[0] > 200 && p[1] > 150),
                "shape {i} drew something in {space:?}"
            );
        }
    }
}

#[test]
fn clips_cut_shapes_at_the_layer_edge() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    let mut f = Frame::new(Size::new(20, 6));
    f.layer_clipped(0, Rect::new(5, 1, 6, 3))
        .pixel_space(PixelSpace::braille_dots())
        .shape(
            Shape::Disc {
                center: v(20.0, 12.0),
                radius: 30.0,
            },
            Color::RED,
        );
    let img = check(gpu, &mut r, &f);
    let m = cell_metrics(PX);
    let inside = pixel(&img, &f, 7 * m.width, 2 * m.height);
    let outside = pixel(&img, &f, 2 * m.width, 2 * m.height);
    assert!(inside[0] > 200, "{inside:?}");
    assert!(outside[0] < 30, "{outside:?}");
}

#[test]
fn cells_and_pixels_stack_in_every_order() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    let m = cell_metrics(PX);
    let centre = |x: u32, y: u32| (x * m.width + m.width / 2, y * m.height + m.height / 2);
    let disc = Shape::Rect {
        min: v(0.0, 0.0),
        max: v(10.0, 4.0),
        radius: 0.0,
        stroke: None,
    };
    // pixels over a coloured cell background
    let mut f = Frame::new(Size::new(10, 4));
    f.layer(0).fill(
        Rect::new(0, 0, 10, 4),
        Glyph::new(' ').bg(Color::rgb(0, 0, 200)),
    );
    f.layer(1)
        .pixel_space(PixelSpace::cells(PixelFallback::Braille))
        .shape(disc.clone(), Color::rgb(200, 0, 0));
    let img = check(gpu, &mut r, &f);
    let (x, y) = centre(4, 2);
    assert_eq!(pixel(&img, &f, x, y), [200, 0, 0], "pixels above cells");
    // a cell with its own background above pixels hides them; a default one shows them
    f.layer(2)
        .glyph(Point::new(4, 2), Glyph::new(' ').bg(Color::rgb(0, 200, 0)));
    f.layer(2).glyph(Point::new(6, 2), Glyph::new(' '));
    let img = check(gpu, &mut r, &f);
    assert_eq!(
        pixel(&img, &f, x, y),
        [0, 200, 0],
        "an opaque cell above pixels"
    );
    let (x6, y6) = centre(6, 2);
    assert_eq!(
        pixel(&img, &f, x6, y6),
        [200, 0, 0],
        "a default-background cell is see-through"
    );
    // text above pixels keeps its glyph ink
    f.layer(3)
        .text(Point::new(1, 1), "@@@", Style::fg(Color::WHITE));
    let img = check(gpu, &mut r, &f);
    let row = m.height + m.height / 2;
    let bright = (m.width..4 * m.width)
        .filter(|&x| pixel(&img, &f, x, row)[1] > 200)
        .count();
    assert!(bright > 0, "white text over the red rect");
}

#[test]
fn points_render_and_tiny_points_stay_visible() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    let mut f = Frame::new(Size::new(20, 6));
    let positions: Vec<Vec2> = (0..300)
        .map(|i| v((i % 37) as f32 * 1.07, (i / 37) as f32 * 2.9))
        .collect();
    let colors: Vec<Color> = (0..300)
        .map(|i| Color::rgb((i * 7) as u8, 200, (i * 3) as u8))
        .collect();
    f.layer(0)
        .pixel_space(PixelSpace::braille_dots())
        .points(Points {
            positions,
            colors,
            size: 0.01,
        });
    let img = check(gpu, &mut r, &f);
    assert!(
        img.chunks(4).filter(|p| p[1] > 60).count() >= 150,
        "tiny points are at least half a pixel"
    );
}

fn test_image() -> Image {
    let img = Image::new(8, 6);
    img.edit(|e| {
        for y in 0..6 {
            for x in 0..8 {
                let a = if (x + y) % 5 == 0 { 0 } else { 255 };
                e.set(x, y, [(x * 30) as u8, (y * 40) as u8, 200, a]);
            }
        }
    });
    img
}

#[test]
fn images_draw_nearest_and_linear() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    let img = test_image();
    for sampling in [Sampling::Nearest, Sampling::Linear] {
        for (dest, src) in [
            ((v(1.0, 1.0), v(16.0, 12.0)), None),
            ((v(3.5, 0.5), v(30.0, 20.0)), Some((2, 1, 4, 4))),
            ((v(0.0, 0.0), v(5.0, 3.0)), None),
        ] {
            let mut f = Frame::new(Size::new(20, 6));
            f.layer(0).pixel_space(PixelSpace::half_blocks()).push(
                termarc_render::DrawCmd::Image {
                    image: img.clone(),
                    version: img.version(),
                    dest,
                    src,
                    sampling,
                },
            );
            check(gpu, &mut r, &f);
        }
    }
}

#[test]
fn partial_image_uploads_match_full_ones() {
    let Some(gpu) = device::shared() else { return };
    let img = Image::new(64, 32);
    let mut incremental = renderer(gpu);
    let frame = |img: &Image| {
        let mut f = Frame::new(Size::new(32, 8));
        f.layer(0)
            .pixel_space(PixelSpace::half_blocks())
            .image(img, v(0.0, 0.0), v(32.0, 16.0));
        f
    };
    let (_, s) = render(gpu, &mut incremental, &frame(&img));
    assert_eq!(
        s.image_uploads.bytes,
        64 * 32 * 4,
        "first sight uploads everything"
    );
    for step in 0..20u32 {
        img.edit(|e| {
            e.fill(
                (step * 3 % 60, step % 28, 3, 2),
                [255, (step * 12) as u8, 0, 255],
            )
        });
        let (a, s) = render(gpu, &mut incremental, &frame(&img));
        assert_eq!(
            s.image_uploads.bytes,
            3 * 2 * 4,
            "only the edited region goes up"
        );
        let mut fresh = renderer(gpu);
        let (b, _) = render(gpu, &mut fresh, &frame(&img));
        assert_eq!(a, b, "step {step}");
    }
    let (_, s) = render(gpu, &mut incremental, &frame(&img));
    assert_eq!(
        s.image_uploads.bytes, 0,
        "nothing changed, nothing uploaded"
    );
}

#[test]
fn a_hundred_thousand_points() {
    let Some(gpu) = device::shared() else { return };
    let mut r = renderer(gpu);
    let mut f = Frame::new(Size::new(160, 48));
    let n = 100_000;
    let positions: Vec<Vec2> = (0..n)
        .map(|i| {
            let t = i as f32 * 0.618;
            v((t * 13.7) % 320.0, (t * 7.3) % 192.0)
        })
        .collect();
    f.layer(0)
        .pixel_space(PixelSpace::braille_dots())
        .points(Points {
            positions,
            colors: vec![Color::rgb(255, 160, 60)],
            size: 1.0,
        });
    let layout = layout_for(&f);
    let t = Offscreen::new(gpu, layout.target.0, layout.target.1);
    r.render_to(gpu, &f, layout, &t.view);
    t.read(gpu);
    let start = std::time::Instant::now();
    let frames = 10;
    for _ in 0..frames {
        let s = r.render_to(gpu, &f, layout, &t.view);
        assert_eq!(s.prims, n);
    }
    t.read(gpu); // wait for the GPU
    let per = start.elapsed() / frames;
    eprintln!(
        "100k points at {}x{}: {per:?} per frame (incl. CPU prep and upload)",
        layout.target.0, layout.target.1
    );
    let img = t.read(gpu);
    assert!(img.chunks(4).filter(|p| p[0] > 200).count() > 1000);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(24))]

    #[test]
    fn random_scenes_match_the_reference(
        items in prop::collection::vec((0u8..4, 0f32..48.0, 0f32..30.0, 1f32..12.0, any::<(u8, u8, u8)>(), 60u8..=255, -2i16..3), 1..12),
        half in any::<bool>(),
    ) {
        let Some(gpu) = device::shared() else { return Ok(()) };
        let mut r = renderer(gpu);
        let mut f = Frame::new(Size::new(24, 8));
        let space = if half { PixelSpace::half_blocks() } else { PixelSpace::braille_dots() };
        for (k, x, y, s, (cr, cg, cb), alpha, z) in items {
            let c = Color::rgb(cr, cg, cb);
            let mut l = f.layer(z);
            l.pixel_space(space);
            match k {
                0 => { l.shape_alpha(Shape::Disc { center: v(x, y), radius: s }, c, alpha); }
                1 => { l.shape_alpha(Shape::Line { a: v(x, y), b: v(y, x), width: s / 4.0, cap: Cap::Round }, c, alpha); }
                2 => { l.text(Point::new((x / 2.0) as i32, (y / 4.0) as i32), "ab#", Style::fg(c)); }
                _ => { l.shape_alpha(Shape::Rect { min: v(x, y), max: v(x + s * 2.0, y + s), radius: s / 3.0, stroke: None }, c, alpha); }
            }
        }
        let (got, _) = render(gpu, &mut r, &f);
        let want = reference::render_frame(&f, layout_for(&f), r.cells().glyphs());
        let d = reference::compare(&got, &want, 2);
        prop_assert!(d.within(0.005), "{:?}", d);
    }
}
