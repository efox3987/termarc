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

mod lighting {
    use termarc_core::{Color, Glyph, Point, Rect, Size, Vec2};
    use termarc_render::light::{Light, LightMode, LightScene, Occluders};
    use termarc_render::{CellBuffer, Frame, PixelFallback, PixelSpace};

    fn lit(scene: LightScene) -> CellBuffer {
        let mut f = Frame::new(Size::new(20, 6));
        f.layer(0).fill(
            Rect::new(0, 0, 20, 6),
            Glyph::new('.')
                .fg(Color::rgb(200, 200, 200))
                .bg(Color::rgb(100, 100, 100)),
        );
        f.layer(1)
            .pixel_space(PixelSpace::cells(PixelFallback::HalfBlock))
            .light(scene);
        CellBuffer::rasterize(&f)
    }

    fn bg(b: &CellBuffer, x: i32, y: i32) -> (u8, u8, u8) {
        b.get(Point::new(x, y))
            .unwrap()
            .bg
            .unwrap()
            .to_rgb()
            .unwrap()
    }

    fn on_32_levels(v: u8) -> bool {
        (0..32).any(|k| ((k as f32 / 31.0) * 255.0).round() as u8 == v)
    }

    #[test]
    fn cells_are_lit_shadowed_and_quantised() {
        let occ = Occluders::new(20, 6);
        occ.edit(|set| {
            for y in 0..6 {
                set(10, y, true);
            }
        });
        let mut s = LightScene::new(occ);
        s.lights
            .push(Light::point(Vec2::new(4.5, 3.5), 14.0).intensity(1.5));
        let b = lit(s);
        let near = bg(&b, 4, 3);
        let far_same_side = bg(&b, 8, 3);
        let behind = bg(&b, 13, 3);
        assert!(near.0 > 100, "brightened by intensity > 1: {near:?}");
        assert!(far_same_side.0 < near.0);
        assert_eq!(behind, (0, 0, 0), "black ambient behind the wall");
        for y in 0..6 {
            for x in 0..20 {
                let c = bg(&b, x, y);
                assert!(
                    on_32_levels(c.0) && on_32_levels(c.1) && on_32_levels(c.2),
                    "{c:?}"
                );
                let fg = b.get(Point::new(x, y)).unwrap().fg.to_rgb().unwrap();
                assert!(on_32_levels(fg.0), "{fg:?}");
            }
        }
    }

    #[test]
    fn add_mode_and_clip() {
        let mut s = LightScene::new(Occluders::new(20, 6));
        s.mode = LightMode::Add;
        s.ambient = Color::rgb(60, 0, 0);
        let mut f = Frame::new(Size::new(20, 6));
        f.layer(0).fill(
            Rect::new(0, 0, 20, 6),
            Glyph::new(' ').bg(Color::rgb(0, 0, 80)),
        );
        f.layer_clipped(1, Rect::new(0, 0, 5, 6))
            .pixel_space(PixelSpace::cells(PixelFallback::HalfBlock))
            .light(s);
        let b = CellBuffer::rasterize(&f);
        let inside = bg(&b, 2, 2);
        assert!(
            inside.0 > 0 && inside.2 > 0,
            "red added to blue: {inside:?}"
        );
        assert_eq!(bg(&b, 10, 2), (0, 0, 80), "outside the clip untouched");
    }

    #[test]
    fn lights_cover_pixels_drawn_before_them() {
        let mut s = LightScene::new(Occluders::new(20, 6));
        s.ambient = Color::rgb(0, 0, 0);
        let mut f = Frame::new(Size::new(20, 6));
        f.layer(0)
            .pixel_space(PixelSpace::cells(PixelFallback::HalfBlock))
            .shape(
                termarc_render::Shape::Rect {
                    min: Vec2::new(0.0, 0.0),
                    max: Vec2::new(20.0, 6.0),
                    radius: 0.0,
                    stroke: None,
                },
                Color::rgb(255, 255, 255),
            )
            .light(s);
        let b = CellBuffer::rasterize(&f);
        let g = b.get(Point::new(3, 3)).unwrap();
        assert_eq!(
            g.fg.to_rgb(),
            Some((0, 0, 0)),
            "the half-block fallback was darkened too"
        );
    }
}

mod grid_view {
    use termarc_core::{Color, Glyph, Point, Rect, Size, Vec2};
    use termarc_render::raycast::*;
    use termarc_render::{CellBuffer, Frame, PixelFallback, PixelSpace};

    fn view() -> GridView {
        let w = GridWorld::new(8, 8, Cell::solid(1));
        w.edit(|set| {
            for y in 1..7 {
                for x in 1..7 {
                    set(x, y, Cell::open(0.0, 1.5, 1, 2, 3));
                }
            }
        });
        let tex = TextureSet::new(
            (0..4u8)
                .map(|i| Texture::solid([40 * i + 60, 90, 200 - 40 * i, 255]))
                .collect(),
        );
        GridView::new(
            w,
            tex,
            ViewCamera {
                pos: Vec3::new(1.5, 4.0, 0.7),
                yaw: 0.2,
                pitch: 0.0,
                fov: 1.4,
            },
        )
    }

    #[test]
    fn half_blocks_carry_two_cast_pixels_per_cell() {
        let mut f = Frame::new(Size::new(30, 10));
        f.layer(0).fill(Rect::new(0, 0, 30, 10), Glyph::new('x'));
        f.layer_clipped(1, Rect::new(0, 0, 24, 10))
            .pixel_space(PixelSpace::cells(PixelFallback::Braille))
            .grid_view(view(), Vec2::new(2.0, 1.0), Vec2::new(24.0, 8.0));
        let b = CellBuffer::rasterize(&f);
        let px = render(&view(), 24, 16);
        let q = |c: [f32; 3]| {
            let v = |l: f32| {
                let s = if l <= 0.003_130_8 {
                    l * 12.92
                } else {
                    1.055 * l.powf(1.0 / 2.4) - 0.055
                };
                (((s.clamp(0.0, 1.0) * 31.0).round() / 31.0) * 255.0).round() as u8
            };
            Color::rgb(v(c[0]), v(c[1]), v(c[2]))
        };
        for y in 0..10 {
            for x in 0..30 {
                let g = b.get(Point::new(x, y)).unwrap();
                let inside = (2..26).contains(&x) && (1..9).contains(&y) && x < 24;
                if inside {
                    assert_eq!(g.ch, '▀', "({x},{y})");
                    let (cx, cy) = ((x - 2) as usize, (y - 1) as usize);
                    assert_eq!(g.fg, q(px[2 * cy * 24 + cx]));
                    assert_eq!(g.bg, Some(q(px[(2 * cy + 1) * 24 + cx])));
                } else {
                    assert_eq!(g.ch, 'x', "outside the view or the clip: ({x},{y})");
                }
            }
        }
        // the ceiling (texture 3) is at the top, the floor (texture 2) at the bottom
        let top = b.get(Point::new(14, 1)).unwrap().fg;
        let bottom = b.get(Point::new(14, 8)).unwrap().bg.unwrap();
        assert_ne!(top, bottom);
    }
}
