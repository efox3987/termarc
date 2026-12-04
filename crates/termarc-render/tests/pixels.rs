//! Pixel graphics on backends without pixels: shapes, points and images fall back to Braille
//! dots or half-block pixels, inside the layer's clip, in draw order.
#![allow(missing_docs)]

use proptest::prelude::*;
use termarc_core::{Color, Glyph, Point, Rect, Size, Vec2};
use termarc_render::{
    Cap, CellBuffer, Frame, Image, ImageChange, PixelFallback, PixelSpace, Points, Shape,
};

fn v(x: f32, y: f32) -> Vec2 {
    Vec2::new(x, y)
}

fn shapes() -> Vec<(&'static str, Shape)> {
    vec![
        (
            "line",
            Shape::Line {
                a: v(2.0, 2.0),
                b: v(40.0, 26.0),
                width: 1.0,
                cap: Cap::Round,
            },
        ),
        (
            "thick square line",
            Shape::Line {
                a: v(6.0, 16.0),
                b: v(36.0, 16.0),
                width: 5.0,
                cap: Cap::Square,
            },
        ),
        (
            "polyline",
            Shape::Polyline {
                points: vec![v(2.0, 28.0), v(14.0, 4.0), v(26.0, 28.0), v(40.0, 4.0)],
                width: 1.5,
                closed: false,
            },
        ),
        (
            "circle",
            Shape::Circle {
                center: v(22.0, 16.0),
                radius: 12.0,
                width: 1.0,
            },
        ),
        (
            "disc",
            Shape::Disc {
                center: v(22.0, 16.0),
                radius: 10.0,
            },
        ),
        (
            "rect",
            Shape::Rect {
                min: v(4.0, 4.0),
                max: v(40.0, 28.0),
                radius: 0.0,
                stroke: None,
            },
        ),
        (
            "round rect outline",
            Shape::Rect {
                min: v(4.0, 4.0),
                max: v(40.0, 28.0),
                radius: 8.0,
                stroke: Some(1.5),
            },
        ),
        (
            "polygon",
            Shape::Polygon {
                points: vec![v(22.0, 2.0), v(42.0, 30.0), v(2.0, 30.0)],
            },
        ),
    ]
}

fn render(space: PixelSpace, f: impl FnOnce(&mut termarc_render::LayerMut<'_>)) -> CellBuffer {
    let mut frame = Frame::new(Size::new(24, 8));
    {
        let mut l = frame.layer(0);
        l.pixel_space(space);
        f(&mut l);
    }
    CellBuffer::rasterize(&frame)
}

#[test]
fn shapes_fall_back_to_braille() {
    let mut out = String::new();
    for (name, shape) in shapes() {
        let b = render(PixelSpace::braille_dots(), |l| {
            l.shape(shape, Color::WHITE);
        });
        out += &format!("--- {name}\n{}\n", b.to_text());
    }
    insta::assert_snapshot!(out);
}

#[test]
fn shapes_fall_back_to_half_blocks() {
    let mut out = String::new();
    for (name, shape) in shapes() {
        // the same shapes at half-block scale (1×2 units per cell)
        let scaled = PixelSpace {
            units_per_cell: v(2.0, 4.0),
            ..PixelSpace::half_blocks()
        };
        let b = render(scaled, |l| {
            l.shape(shape, Color::WHITE);
        });
        out += &format!("--- {name}\n{}\n", b.to_text());
    }
    insta::assert_snapshot!(out);
}

#[test]
fn half_blocks_keep_two_colours_per_cell() {
    let b = render(PixelSpace::half_blocks(), |l| {
        l.shape(
            Shape::Rect {
                min: v(0.0, 0.0),
                max: v(4.0, 1.0),
                radius: 0.0,
                stroke: None,
            },
            Color::RED,
        );
        l.shape(
            Shape::Rect {
                min: v(0.0, 1.0),
                max: v(4.0, 2.0),
                radius: 0.0,
                stroke: None,
            },
            Color::BLUE,
        );
    });
    let g = b.get(Point::new(1, 0)).unwrap();
    assert_eq!((g.ch, g.fg, g.bg), ('▀', Color::RED, Some(Color::BLUE)));
}

#[test]
fn points_always_show_even_when_tiny() {
    let b = render(PixelSpace::braille_dots(), |l| {
        l.points(Points {
            positions: vec![v(0.3, 0.3), v(10.0, 9.0), v(47.9, 31.9)],
            colors: vec![Color::RED, Color::GREEN, Color::BLUE],
            size: 0.1,
        });
    });
    assert_eq!(b.get(Point::new(0, 0)).unwrap().ch, '⠁');
    assert_eq!(b.get(Point::new(0, 0)).unwrap().fg, Color::RED);
    assert_ne!(b.get(Point::new(5, 2)).unwrap().ch, ' ');
    assert_eq!(b.get(Point::new(23, 7)).unwrap().fg, Color::BLUE);
}

#[test]
fn images_sample_nearest_and_skip_transparent_pixels() {
    let img = Image::new(4, 2);
    img.edit(|e| {
        e.fill((0, 0, 2, 2), [255, 0, 0, 255]);
        e.fill((2, 0, 2, 1), [0, 0, 255, 255]);
    });
    let b = render(PixelSpace::half_blocks(), |l| {
        l.image(&img, v(1.0, 0.0), v(8.0, 4.0));
    });
    // dest is 8 units wide over 4 image pixels: each image pixel is 2 cells by 2 half-rows
    let at = |x, y| *b.get(Point::new(x, y)).unwrap();
    assert_eq!((at(1, 0).ch, at(1, 0).fg), ('█', Color::rgb(255, 0, 0)));
    assert_eq!((at(5, 0).ch, at(5, 0).fg), ('█', Color::rgb(0, 0, 255)));
    assert_eq!(at(5, 1).ch, ' ', "transparent pixels leave the cell alone");
    assert_eq!(at(0, 0).ch, ' ');
    assert_eq!(at(9, 0).ch, ' ');
}

#[test]
fn pixel_and_cell_commands_keep_their_order() {
    let b = render(PixelSpace::braille_dots(), |l| {
        l.glyph(Point::new(1, 1), Glyph::new('A'));
        l.shape(
            Shape::Disc {
                center: v(3.0, 6.0),
                radius: 3.0,
            },
            Color::GREEN,
        );
        l.glyph(Point::new(2, 2), Glyph::new('B'));
    });
    assert!(
        termarc_render::canvas::braille_bits(b.get(Point::new(1, 1)).unwrap().ch).is_some(),
        "the disc covers A"
    );
    assert_eq!(
        b.get(Point::new(2, 2)).unwrap().ch,
        'B',
        "B is drawn after the disc"
    );
}

#[test]
fn pixel_space_follows_the_camera_offset_and_origin() {
    let mut frame = Frame::new(Size::new(10, 4));
    let cam = termarc_render::Camera::new(Point::new(50, 2), Rect::new(0, 0, 10, 4));
    {
        let mut l = frame.layer_with_camera(0, &cam);
        // world cell 50 is the camera's centre (screen x 5); unit (0,0) at world cell 50
        l.pixel_space(PixelSpace::braille_dots().at(v(50.0, 2.0)));
        l.points(Points {
            positions: vec![v(0.5, 0.5)],
            colors: vec![Color::RED],
            size: 0.5,
        });
    }
    let b = CellBuffer::rasterize(&frame);
    let p = cam.world_to_screen(Point::new(50, 2));
    assert_ne!(
        b.get(p).unwrap().ch,
        ' ',
        "the point lands on the camera-mapped cell {p:?}"
    );
}

#[test]
fn transforms_round_trip() {
    for space in [
        PixelSpace::braille_dots().at(v(3.5, -2.0)),
        PixelSpace::half_blocks(),
        PixelSpace::cells(PixelFallback::Braille),
    ] {
        for c in [v(0.0, 0.0), v(12.25, 7.5), v(-3.0, 100.0)] {
            let back = space.to_cells(space.to_units(c));
            assert!((back.x - c.x).abs() < 1e-4 && (back.y - c.y).abs() < 1e-4);
        }
    }
}

fn shape_strategy() -> impl Strategy<Value = Shape> {
    let c = -1.0e6f32..1.0e6;
    let p = (c.clone(), c.clone()).prop_map(|(x, y)| v(x, y));
    let small = 0.0f32..50.0;
    prop_oneof![
        (p.clone(), p.clone(), small.clone(), any::<bool>()).prop_map(|(a, b, width, sq)| {
            Shape::Line {
                a,
                b,
                width,
                cap: if sq { Cap::Square } else { Cap::Round },
            }
        }),
        (
            prop::collection::vec(p.clone(), 1..6),
            small.clone(),
            any::<bool>()
        )
            .prop_map(|(points, width, closed)| Shape::Polyline {
                points,
                width,
                closed
            }),
        (p.clone(), small.clone(), small.clone()).prop_map(|(center, radius, width)| {
            Shape::Circle {
                center,
                radius,
                width,
            }
        }),
        (p.clone(), 0.0f32..2000.0).prop_map(|(center, radius)| Shape::Disc { center, radius }),
        (
            p.clone(),
            p.clone(),
            small.clone(),
            prop::option::of(small.clone())
        )
            .prop_map(|(min, max, radius, stroke)| Shape::Rect {
                min,
                max,
                radius,
                stroke
            }),
        prop::collection::vec(p, 0..7).prop_map(|points| Shape::Polygon { points }),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    #[test]
    fn nothing_is_drawn_outside_the_clip(
        shape in shape_strategy(),
        clip in (0i32..20, 0i32..8, 0i32..20, 0i32..8),
        half in any::<bool>(),
        scale in 0.01f32..50.0,
    ) {
        let clip = Rect::new(clip.0, clip.1, clip.2, clip.3);
        let mut frame = Frame::new(Size::new(20, 8));
        {
            let mut l = frame.layer_clipped(0, clip);
            let fb = if half { PixelFallback::HalfBlock } else { PixelFallback::Braille };
            l.pixel_space(PixelSpace { units_per_cell: v(scale, scale * 2.0), origin: v(-3.0, 2.0), fallback: fb });
            l.shape(shape.clone(), Color::WHITE);
            l.points(Points { positions: vec![v(1.0e7, -1.0e7), v(0.0, 0.0)], colors: vec![Color::RED], size: 1.0e3 });
        }
        let b = CellBuffer::rasterize(&frame);
        for y in 0..8 {
            for x in 0..20 {
                let p = Point::new(x, y);
                if !clip.contains(p) {
                    prop_assert_eq!(b.get(p).unwrap().ch, ' ', "{:?} outside {:?}", p, clip);
                }
            }
        }
    }

    #[test]
    fn sdfs_agree_with_their_shapes(px in -30.0f32..30.0, py in -30.0f32..30.0) {
        let p = v(px, py);
        let d = Shape::Disc { center: v(1.0, 2.0), radius: 5.0 }.sdf(p);
        prop_assert!((d - (p.distance(v(1.0, 2.0)) - 5.0)).abs() < 1e-4);
        let r = Shape::Rect { min: v(-4.0, -2.0), max: v(6.0, 8.0), radius: 0.0, stroke: None }.sdf(p);
        let inside = px > -4.0 && px < 6.0 && py > -2.0 && py < 8.0;
        prop_assert_eq!(r < 0.0, inside);
        let tri = Shape::Polygon { points: vec![v(0.0, 0.0), v(10.0, 0.0), v(0.0, 10.0)] }.sdf(p);
        let in_tri = px > 0.0 && py > 0.0 && px + py < 10.0;
        prop_assert_eq!(tri < 0.0, in_tri);
        // everything a shape covers is inside its bounds
        for (_, s) in shapes() {
            let (lo, hi) = s.bounds();
            if s.sdf(p) <= 0.0 {
                prop_assert!(p.x >= lo.x - 1e-3 && p.x <= hi.x + 1e-3 && p.y >= lo.y - 1e-3 && p.y <= hi.y + 1e-3);
            }
        }
    }
}

#[test]
fn image_edits_bump_versions_and_track_regions() {
    let img = Image::new(16, 16);
    assert_eq!(img.version(), 1);
    assert_eq!(
        img.changes_since(0),
        ImageChange::All,
        "never seen: upload it all"
    );
    assert_eq!(img.changes_since(1), ImageChange::None);
    img.set(3, 4, [1, 2, 3, 255]);
    assert_eq!(img.version(), 2);
    img.set(3, 4, [1, 2, 3, 255]);
    assert_eq!(
        img.version(),
        2,
        "an edit that changes nothing is not a new version"
    );
    img.edit(|e| {
        e.set(10, 1, [9, 9, 9, 255]);
        e.set(5, 12, [9, 9, 9, 255]);
    });
    assert_eq!(img.version(), 3, "one edit, one version");
    assert_eq!(img.changes_since(2), ImageChange::Region((5, 1, 6, 12)));
    assert_eq!(
        img.changes_since(1),
        ImageChange::Region((3, 1, 8, 12)),
        "unions every edit since"
    );
    // two consumers at different versions each get their own answer
    let a = img.changes_since(1);
    let b = img.changes_since(3);
    assert_ne!(a, b);
    // a long history is trimmed: very old versions fall back to a full upload
    for i in 0..100u32 {
        img.set(i % 16, 0, [i as u8, 0, 0, 255]);
    }
    assert_eq!(img.changes_since(2), ImageChange::All);
    assert!(matches!(
        img.changes_since(img.version() - 1),
        ImageChange::Region(_)
    ));
    // clones share pixels and identity
    let c = img.clone();
    c.set(0, 15, [7, 7, 7, 255]);
    assert_eq!(img.version(), c.version());
    assert_eq!(img.read(|d| d.pixel(0, 15)), [7, 7, 7, 255]);
    assert_ne!(Image::new(1, 1).id(), Image::new(1, 1).id());
}

#[test]
fn frames_with_unchanged_images_compare_equal() {
    let img = Image::new(2, 2);
    let draw = |img: &Image| {
        let mut f = Frame::new(Size::new(4, 4));
        f.layer(0).image(img, v(0.0, 0.0), v(2.0, 2.0));
        f
    };
    let a = draw(&img);
    assert_eq!(a, draw(&img));
    img.set(0, 0, [255, 255, 255, 255]);
    assert_ne!(a, draw(&img), "an edited image makes a different frame");
}
