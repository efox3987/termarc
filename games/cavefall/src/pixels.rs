//! The cave drawn with real pixels, for backends that have them (the GPU window). The
//! terminal keeps its hand-tuned Braille path in `ui.rs`; gameplay is identical either way.
//!
//! Units are world dots. The terrain is a world-sized [`Image`], updated by diffing the
//! visible tiles each frame (only changed pixels count as edits, so the GPU uploads only what
//! a blast or landslide changed); ships, miners, charges and rubble are vector shapes, and
//! particles one point batch.

use termarc::prelude::*;

use crate::camera::Camera;
use crate::level::Level;
use crate::rescue::Miner;
use crate::ship::{OUTLINE, Ship};
use crate::ui::{CHARGE, CRACKED, FRAME, MINER, ROCK, RUBBLE, pad_color};

/// The terrain as an image, kept in step with [`Terrain`].
pub struct TerrainImage {
    image: Image,
}

impl TerrainImage {
    /// The image.
    pub fn image(&self) -> &Image {
        &self.image
    }
}

fn rgba(c: Color) -> [u8; 4] {
    let (r, g, b) = c.to_rgb().unwrap_or((255, 255, 255));
    [r, g, b, 255]
}

/// Rock with a little per-tile variation, so the cave has texture at pixel resolution.
fn rock_shade(p: Point, base: Color) -> [u8; 4] {
    let h = (p.x as u32).wrapping_mul(0x9e37_79b1) ^ (p.y as u32).wrapping_mul(0x85eb_ca77);
    let h = h ^ (h >> 15);
    let f = 0.86 + (h % 29) as f32 / 100.0;
    let (r, g, b) = base.to_rgb().unwrap_or((255, 255, 255));
    let s = |v: u8| (f32::from(v) * f).round().clamp(0.0, 255.0) as u8;
    [s(r), s(g), s(b), 255]
}

/// The colour of world tile `p` (transparent where empty).
pub fn tile_rgba(t: &Terrain, level: &Level, p: Point) -> [u8; 4] {
    match t.tile(p) {
        termarc::physics::Tile::Empty => [0, 0, 0, 0],
        termarc::physics::Tile::Rock => {
            if level.plugs.iter().any(|plug| plug.contains(p)) {
                rock_shade(p, CRACKED)
            } else {
                rock_shade(p, ROCK)
            }
        }
        termarc::physics::Tile::Bedrock => {
            rgba(level.pad_at(p).map_or(FRAME, |pad| pad_color(pad.kind)))
        }
    }
}

/// Bring the terrain image up to date for the area `view` (dots) around `cam`, recreating it
/// if the world changed size. Returns the image.
pub fn sync_terrain(w: &mut World, cam: Camera, view: Size) -> Image {
    let (tw, th) = {
        let t = w.resource::<Terrain>();
        (t.width() as u32, t.height() as u32)
    };
    let stale = w
        .get_resource::<TerrainImage>()
        .is_none_or(|ti| ti.image.size() != (tw, th));
    if stale {
        w.insert_resource(TerrainImage {
            image: Image::new(tw, th),
        });
    }
    let image = w.resource::<TerrainImage>().image.clone();
    let t = w.resource::<Terrain>();
    let level = w.resource::<Level>();
    // a fresh image is filled once; afterwards only the visible area (plus a margin, for
    // smooth scrolling) is compared each frame
    let (x0, y0, x1, y1) = if stale {
        (0, 0, tw as i32, th as i32)
    } else {
        (
            (cam.x - 16).max(0),
            (cam.y - 16).max(0),
            (cam.x + i32::from(view.w) + 16).min(tw as i32),
            (cam.y + i32::from(view.h) + 16).min(th as i32),
        )
    };
    image.edit(|e| {
        for y in y0..y1 {
            for x in x0..x1 {
                let p = Point::new(x, y);
                e.set(x as u32, y as u32, tile_rgba(&t, &level, p));
            }
        }
    });
    image
}

/// Draw the world (everything but the HUD and overlays) with pixel commands.
pub fn draw_world(
    w: &mut World,
    size: Size,
    view: Size,
    cam: Camera,
    ship: Option<(RigidBody, Ship)>,
    alpha: f32,
) {
    let image = sync_terrain(w, cam, view);
    let blink = (w.resource::<Time>().elapsed.as_millis() / 300).is_multiple_of(2);
    let space =
        PixelSpace::braille_dots().at(Vec2::new(-cam.x as f32 / 2.0, 1.0 - cam.y as f32 / 4.0));
    let mut shapes: Vec<(Shape, Color, u8)> = Vec::new();
    for (b, _) in w.query::<(&RigidBody, &crate::charges::Charge)>().iter() {
        let (pos, _) = b.interpolated(alpha);
        let c = pos.floor_point();
        let center = Vec2::new(c.x as f32 + 1.0, c.y as f32 + 1.0);
        shapes.push((
            Shape::Disc {
                center,
                radius: 1.1,
            },
            CHARGE,
            255,
        ));
    }
    for (b, r) in w.query::<(&RigidBody, &Rubble)>().iter() {
        let (pos, angle) = b.interpolated(alpha);
        for tile in r.world_tiles(pos, angle) {
            let min = Vec2::new(tile.x.floor(), tile.y.floor());
            shapes.push((
                Shape::Rect {
                    min,
                    max: min + Vec2::new(1.0, 1.0),
                    radius: 0.0,
                    stroke: None,
                },
                RUBBLE,
                255,
            ));
        }
    }
    {
        let level = w.resource::<Level>();
        for m in w.query::<&Miner>().iter() {
            let top = level.pads[m.pad].top as f32;
            // feet sit on the pad surface; the figure is three dots tall
            let feet = Vec2::new(m.x.floor() + 0.5, top - 0.5);
            let line = |a: Vec2, b: Vec2| Shape::Line {
                a,
                b,
                width: 0.6,
                cap: Cap::Round,
            };
            shapes.push((
                Shape::Disc {
                    center: feet + Vec2::new(0.0, -2.3),
                    radius: 0.6,
                },
                MINER,
                255,
            ));
            shapes.push((
                line(feet + Vec2::new(0.0, -1.7), feet + Vec2::new(0.0, -0.6)),
                MINER,
                255,
            ));
            let (arm, spread) = if m.walking {
                (-1.0, if blink { 0.9 } else { 0.2 })
            } else {
                (if blink { -2.2 } else { -1.2 }, 0.9)
            };
            shapes.push((
                line(feet + Vec2::new(0.0, -1.3), feet + Vec2::new(0.9, arm)),
                MINER,
                255,
            ));
            shapes.push((
                line(feet + Vec2::new(0.0, -0.6), feet + Vec2::new(-spread, 0.3)),
                MINER,
                255,
            ));
            shapes.push((
                line(feet + Vec2::new(0.0, -0.6), feet + Vec2::new(spread, 0.3)),
                MINER,
                255,
            ));
        }
    }
    if let Some((b, s)) = &ship {
        let (pos, angle) = b.interpolated(alpha);
        let color = if s.fuel < 20.0 {
            Color::YELLOW
        } else {
            Color::WHITE
        };
        let points: Vec<Vec2> = OUTLINE.iter().map(|v| pos + v.rotate(angle)).collect();
        shapes.push((
            Shape::Polygon {
                points: points.clone(),
            },
            color,
            50,
        ));
        shapes.push((
            Shape::Polyline {
                points,
                width: 0.7,
                closed: true,
            },
            color,
            255,
        ));
    }
    let particles = w.resource::<Particles>().to_points(alpha, Vec2::ZERO, 0.9);
    let (tw, th) = image.size();
    let mut frame = w.resource_mut::<Frame>();
    let mut l = frame.layer_clipped(0, Rect::new(0, 1, i32::from(size.w), i32::from(size.h) - 1));
    l.pixel_space(space);
    l.image(&image, Vec2::ZERO, Vec2::new(tw as f32, th as f32));
    l.points(particles);
    for (shape, color, alpha) in shapes {
        l.shape_alpha(shape, color, alpha);
    }
}
