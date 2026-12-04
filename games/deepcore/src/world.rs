//! The deck as a grid world, its doors, and collision against it.

use termarc::prelude::*;
use termarc::render::raycast::{Cell, GridWorld, TextureSet, WorldData};

use crate::level::{Key, Level, Tile, Wall};
use crate::textures as tex;

/// How fast doors open and close (fraction per second).
pub const DOOR_SPEED: f32 = 1.6;
/// Seconds a door stays open before closing.
pub const DOOR_HOLD: f32 = 3.0;

/// A door.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Door {
    /// Its cell.
    pub cell: Point,
    /// The keycard it needs.
    pub key: Option<Key>,
    /// How open, 0..1.
    pub open: f32,
    /// Opening (`true`) or closing.
    pub opening: bool,
    /// Seconds left before it starts closing (while fully open).
    pub hold: f32,
}

/// The cell a level tile becomes, with a door `closed` fraction.
pub fn cell_for(level: &Level, p: Point, closed: f32) -> Cell {
    match level.tile(p) {
        Tile::Wall(w) => Cell::solid(match w {
            Wall::Rock => tex::ROCK,
            Wall::Panel => tex::PANEL,
            Wall::Grate => tex::GRATE,
            Wall::Pipes => tex::PIPES,
            Wall::Hazard => tex::HAZARD,
            Wall::Cracked => tex::CRACKED,
        }),
        Tile::Floor {
            height,
            ceiling,
            grate,
        } => {
            let wall = match level.door_at(p) {
                Some(None) => tex::DOOR,
                Some(Some(k)) => tex::DOOR_KEY[k as usize],
                None if height > 0.0 => tex::STEP_SIDE,
                None => tex::PANEL,
            };
            let floor_tex = if level.exits.contains(&p) {
                tex::EXIT
            } else if grate {
                tex::FLOOR_GRATE
            } else {
                tex::FLOOR
            };
            let ceil_tex = if level.lamps.contains(&p) {
                tex::LAMP
            } else {
                tex::CEILING
            };
            Cell {
                closed,
                ..Cell::open(height, ceiling, wall, floor_tex, ceil_tex)
            }
        }
    }
}

/// Build the grid world for a level (doors shut).
pub fn build(level: &Level) -> GridWorld {
    let w = GridWorld::new(
        level.width as u32,
        level.height as u32,
        Cell::solid(tex::ROCK),
    );
    w.edit(|set| {
        for y in 0..level.height {
            for x in 0..level.width {
                let p = Point::new(x, y);
                let closed = if level.door_at(p).is_some() { 1.0 } else { 0.0 };
                set(x as u32, y as u32, cell_for(level, p, closed));
            }
        }
    });
    w
}

/// Body radius of the player and enemies' default (world units).
pub const RADIUS: f32 = 0.25;
/// Head room a body needs.
pub const HEIGHT: f32 = 1.0;
/// The highest step a body walks up.
pub const STEP_UP: f32 = 0.3;

/// Whether a body standing at height `z` can't enter cell `c` (`None` = outside the grid).
pub fn blocks(c: Option<&Cell>, z: f32) -> bool {
    match c {
        None => true,
        Some(c) => c.is_solid() || c.floor - z > STEP_UP || c.top() - c.floor.max(z) < HEIGHT,
    }
}

fn overlapped(pos: Vec2, r: f32) -> impl Iterator<Item = Point> {
    let (x0, x1) = ((pos.x - r).floor() as i32, (pos.x + r).floor() as i32);
    let (y0, y1) = ((pos.y - r).floor() as i32, (pos.y + r).floor() as i32);
    (y0..=y1).flat_map(move |y| (x0..=x1).map(move |x| Point::new(x, y)))
}

/// Push a circle at `pos` out of every blocking cell (a few passes, so corners settle).
/// Returns the blocking cells it touched.
pub fn resolve(world: &WorldData, pos: &mut Vec2, z: f32, r: f32) -> Vec<Point> {
    let mut touched = Vec::new();
    for _ in 0..4 {
        let mut moved = false;
        for p in overlapped(*pos, r) {
            if !blocks(world.get(p.x, p.y), z) {
                continue;
            }
            let (lo, hi) = (
                Vec2::new(p.x as f32, p.y as f32),
                Vec2::new(p.x as f32 + 1.0, p.y as f32 + 1.0),
            );
            let q = Vec2::new(pos.x.clamp(lo.x, hi.x), pos.y.clamp(lo.y, hi.y));
            let d = *pos - q;
            let dist = d.length();
            if dist >= r {
                continue;
            }
            if !touched.contains(&p) {
                touched.push(p);
            }
            if dist > 1e-6 {
                *pos = q + d * (r / dist);
            } else {
                // the centre is inside the cell: leave by the nearest side
                let exits = [
                    (pos.x - lo.x, Vec2::new(lo.x - r, pos.y)),
                    (hi.x - pos.x, Vec2::new(hi.x + r, pos.y)),
                    (pos.y - lo.y, Vec2::new(pos.x, lo.y - r)),
                    (hi.y - pos.y, Vec2::new(pos.x, hi.y + r)),
                ];
                let best = exits
                    .iter()
                    .min_by(|a, b| a.0.total_cmp(&b.0))
                    .expect("four sides");
                *pos = best.1;
            }
            moved = true;
        }
        if !moved {
            break;
        }
    }
    touched
}

/// Move a circle by `delta` with sliding, in steps small enough that it can't tunnel.
/// Returns the blocking cells it bumped.
pub fn slide(world: &WorldData, pos: &mut Vec2, z: f32, r: f32, delta: Vec2) -> Vec<Point> {
    let n = (delta.length() / (r * 0.4)).ceil().max(1.0) as i32;
    let step = delta * (1.0 / n as f32);
    let mut bumped = Vec::new();
    for _ in 0..n {
        *pos += step;
        for p in resolve(world, pos, z, r) {
            if !bumped.contains(&p) {
                bumped.push(p);
            }
        }
    }
    bumped
}

/// The floor under a circle: the highest floor among the open cells it overlaps.
pub fn floor_under(world: &WorldData, pos: Vec2, z: f32, r: f32) -> f32 {
    overlapped(pos, r * 0.7)
        .filter_map(|p| {
            world
                .get(p.x, p.y)
                .filter(|c| !blocks(Some(c), z))
                .map(|c| c.floor)
        })
        .fold(f32::NEG_INFINITY, f32::max)
        .max(
            world
                .get(pos.x.floor() as i32, pos.y.floor() as i32)
                .map_or(0.0, |c| c.floor),
        )
}

/// The deck being played (a resource).
pub struct Deck {
    /// Number (1-based).
    pub n: usize,
    /// The parsed level.
    pub level: Level,
    /// The world the renderer and collision see.
    pub world: GridWorld,
    /// Textures.
    pub textures: TextureSet,
}

/// Doors of the current deck (a resource).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Doors(pub Vec<Door>);

impl Doors {
    /// The doors of a level, all shut.
    pub fn of(level: &Level) -> Doors {
        Doors(
            level
                .doors
                .iter()
                .map(|&(cell, key)| Door {
                    cell,
                    key,
                    open: 0.0,
                    opening: false,
                    hold: 0.0,
                })
                .collect(),
        )
    }
}

/// Advance doors by `dt`, keeping a door open while `occupied(cell)`, and write their state
/// into the world (only cells that changed).
pub fn step_doors(doors: &mut Doors, deck: &Deck, dt: f32, occupied: impl Fn(Point) -> bool) {
    let mut changed = Vec::new();
    for d in &mut doors.0 {
        let before = d.open;
        if d.opening {
            d.open = (d.open + DOOR_SPEED * dt).min(1.0);
            if d.open >= 1.0 {
                d.hold -= dt;
                if d.hold <= 0.0 && !occupied(d.cell) {
                    d.opening = false;
                }
            }
        } else if d.open > 0.0 {
            if occupied(d.cell) {
                d.opening = true;
                d.hold = DOOR_HOLD;
            } else {
                d.open = (d.open - DOOR_SPEED * dt).max(0.0);
            }
        }
        if d.open != before {
            changed.push((d.cell, d.open));
        }
    }
    if !changed.is_empty() {
        deck.world.edit(|set| {
            for (p, open) in changed {
                set(p.x as u32, p.y as u32, cell_for(&deck.level, p, 1.0 - open));
            }
        });
    }
}
