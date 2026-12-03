//! Destructible terrain: blasts, falling rubble, and rubble settling back into rock.
//!
//! The cycle: something carves the [`Terrain`] (a [`blast`], or any `set`/`carve_circle`) →
//! the detach system (before [`PHYSICS`](crate::PHYSICS)) removes rock that lost its support
//! and [`spawn_rubble`]s it as circle bodies → they tumble and pile up → once a piece falls
//! asleep, the settle system (after `PHYSICS`) writes its tiles back into the terrain and
//! despawns it, so rubble never accumulates as live bodies.

use termarc_core::{Point, Vec2};
use termarc_ecs::{Entity, World};
use termarc_engine::{App, IntoSystemConfig, Label, Plugin, Stage};

use crate::terrain::{Chunk, Terrain, Tile};
use crate::{Collider, PHYSICS, RigidBody, inertia};

/// Label of the detach system (runs before `PHYSICS`).
pub const DETACH: Label = Label("physics-detach");
/// Label of the settle system (runs after `PHYSICS`).
pub const SETTLE: Label = Label("physics-settle");

/// A piece of rubble: the terrain tiles it carries, relative to its body's centre.
#[derive(Clone, Debug, PartialEq)]
pub struct Rubble {
    /// Tile centres in body-local space.
    pub tiles: Vec<Vec2>,
}

impl Rubble {
    /// World positions of the tile centres for a body pose.
    pub fn world_tiles(&self, pos: Vec2, angle: f32) -> impl Iterator<Item = Vec2> + '_ {
        self.tiles.iter().map(move |t| pos + t.rotate(angle))
    }
}

/// Settings for terrain destruction (a resource).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DestructionSettings {
    /// Floating chunks are cut into pieces of at most `block`×`block` tiles.
    pub block: i32,
    /// Write sleeping rubble back into the terrain.
    pub settle: bool,
    /// Friction of rubble pieces.
    pub rubble_friction: f32,
    /// Restitution of rubble pieces.
    pub rubble_restitution: f32,
    /// Rolling resistance of rubble pieces (round shapes standing in for lumpy rock).
    pub rubble_rolling: f32,
}

impl Default for DestructionSettings {
    fn default() -> Self {
        DestructionSettings {
            block: 3,
            settle: true,
            rubble_friction: 0.8,
            rubble_restitution: 0.1,
            rubble_rolling: 0.5,
        }
    }
}

/// Running totals (a resource).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DestructionStats {
    /// Tiles removed by blasts.
    pub tiles_carved: usize,
    /// Floating chunks detached.
    pub chunks: usize,
    /// Rubble bodies spawned.
    pub rubble_spawned: usize,
    /// Rubble bodies settled back into terrain.
    pub rubble_settled: usize,
    /// Tiles written back by settling.
    pub tiles_settled: usize,
    /// Tiles that found no free cell when settling (lost).
    pub tiles_lost: usize,
}

/// Registers [`DestructionSettings`], [`DestructionStats`] and the detach/settle systems.
/// Add after `PhysicsPlugin`.
#[derive(Default)]
pub struct DestructionPlugin {
    /// Initial settings.
    pub settings: DestructionSettings,
}

impl Plugin for DestructionPlugin {
    fn build(&self, app: &mut App) {
        install_destruction(app.world_mut(), self.settings);
        app.add_system(
            Stage::FixedUpdate,
            detach_system.label(DETACH).before(PHYSICS),
        );
        app.add_system(
            Stage::FixedUpdate,
            settle_system.label(SETTLE).after(PHYSICS),
        );
    }
}

/// Insert the destruction resources into a bare `World` (what the plugin does).
pub fn install_destruction(world: &mut World, settings: DestructionSettings) {
    world.insert_resource(settings);
    world.insert_resource(DestructionStats::default());
}

/// Turn a chunk into rubble bodies (one per piece), all moving at `vel`.
pub fn spawn_rubble(world: &mut World, chunk: &Chunk, vel: Vec2) -> Vec<Entity> {
    let settings = world
        .get_resource::<DestructionSettings>()
        .map(|s| *s)
        .unwrap_or_default();
    let pieces = chunk.pieces(settings.block);
    let mut out = Vec::with_capacity(pieces.len());
    for p in pieces {
        let mass = p.tiles.len() as f32;
        out.push(
            world.spawn((
                RigidBody::dynamic(mass, inertia::disc(mass, p.radius))
                    .at(p.center)
                    .with_velocity(vel),
                Collider::circle(p.radius)
                    .with_friction(settings.rubble_friction)
                    .with_restitution(settings.rubble_restitution)
                    .with_rolling_resistance(settings.rubble_rolling),
                Rubble { tiles: p.tiles },
            )),
        );
    }
    if let Some(mut stats) = world.get_resource_mut::<DestructionStats>() {
        stats.chunks += 1;
        stats.rubble_spawned += out.len();
    }
    out
}

/// What a [`blast`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Blast {
    /// Tiles carved out (e.g. to emit debris particles).
    pub carved: Vec<Point>,
    /// Rubble bodies spawned from rock the blast left unsupported.
    pub rubble: Vec<Entity>,
}

/// Carve a circle out of the terrain, drop whatever it leaves unsupported, and push dynamic
/// bodies within `2 × radius` away from the centre: their velocity changes by up to
/// `strength` units/s, falling off linearly with distance.
pub fn blast(world: &mut World, center: Vec2, radius: f32, strength: f32) -> Blast {
    let (carved, chunks) = match world.get_resource_mut::<Terrain>() {
        Some(mut t) => {
            let carved = t.carve_circle(center, radius);
            (carved, t.detach_floating())
        }
        None => (Vec::new(), Vec::new()),
    };
    if let Some(mut stats) = world.get_resource_mut::<DestructionStats>() {
        stats.tiles_carved += carved.len();
    }
    let mut rubble = Vec::new();
    for c in &chunks {
        rubble.extend(spawn_rubble(world, c, Vec2::ZERO));
    }
    let reach = 2.0 * radius;
    for body in world.query::<&mut RigidBody>().iter() {
        let d = body.pos - center;
        let dist = d.length();
        if dist < reach && body.inv_mass() > 0.0 {
            let dir = if dist > 1e-4 {
                d / dist
            } else {
                Vec2::new(0.0, -1.0)
            };
            let dv = dir * strength * (1.0 - dist / reach);
            body.apply_impulse(dv * body.mass());
        }
    }
    Blast { carved, rubble }
}

/// System: detach rock left floating by any terrain edit and spawn it as rubble.
pub fn detach_system(world: &mut World) {
    let chunks = match world.get_resource_mut::<Terrain>() {
        Some(mut t) => t.detach_floating(),
        None => return,
    };
    for c in &chunks {
        spawn_rubble(world, c, Vec2::ZERO);
    }
}

/// Whether the unit square at `tile` overlaps a circle by more than `tolerance`.
fn tile_hits_circle(tile: Point, center: Vec2, radius: f32, tolerance: f32) -> bool {
    let closest = Vec2::new(
        center.x.clamp(tile.x as f32, tile.x as f32 + 1.0),
        center.y.clamp(tile.y as f32, tile.y as f32 + 1.0),
    );
    closest.distance(center) < radius - tolerance
}

/// Free cells tried for a tile, nearest first (ties prefer up, then left).
const PLACE_OFFSETS: [(i32, i32); 13] = [
    (0, 0),
    (0, -1),
    (-1, 0),
    (1, 0),
    (-1, -1),
    (1, -1),
    (0, -2),
    (-2, 0),
    (2, 0),
    (-1, -2),
    (1, -2),
    (-2, -1),
    (2, -1),
];

/// System: write sleeping rubble back into the terrain and despawn it.
///
/// Each tile goes to the nearest free cell around its centre, then drops while the cell below
/// is free (up to 3 cells), so settled rock rests on what is beneath it. Cells overlapping
/// other bodies are never filled. A piece is written back only if some of its tiles end up
/// connected to supported rock; a piece resting only on bodies stays asleep as a body. Bits of
/// a written piece that end up unattached fall again on the next detach.
pub fn settle_system(world: &mut World) {
    let settle = world
        .get_resource::<DestructionSettings>()
        .is_some_and(|s| s.settle);
    if !settle || !world.contains_resource::<Terrain>() {
        return;
    }
    let mut sleeping: Vec<(Entity, Vec<Vec2>)> = Vec::new();
    // (owner, centre, radius, tolerance): every collider blocks cells, except a piece's own
    let mut obstacles: Vec<(Entity, Vec2, f32, f32)> = Vec::new();
    for (e, body, collider, rubble) in world
        .query::<(Entity, &RigidBody, &Collider, Option<&Rubble>)>()
        .iter()
    {
        if let Some(r) = rubble
            && body.is_sleeping()
        {
            sleeping.push((e, r.world_tiles(body.pos, body.angle).collect()));
        }
        // rubble tiles poke out past their circle, so neighbouring rubble may overlap a bit
        let tolerance = if rubble.is_some() { 0.25 } else { 0.05 };
        obstacles.extend(
            collider
                .circles
                .iter()
                .map(|c| (e, body.to_world(c.offset), c.radius, tolerance)),
        );
    }
    if sleeping.is_empty() {
        return;
    }
    sleeping.sort_by_key(|(e, _)| (e.index(), e.generation()));
    let blocked = |t: &Terrain, p: Point, me: Entity| {
        t.is_solid(p)
            || !t.bounds().contains(p)
            || obstacles
                .iter()
                .any(|(o, c, r, tol)| *o != me && tile_hits_circle(p, *c, *r, *tol))
    };

    // plan every piece on a scratch copy, then keep the pieces that touch supported rock
    let mut scratch = world.resource::<Terrain>().clone();
    let mut plans: Vec<(Entity, Vec<Point>, usize)> = Vec::new();
    for (e, tiles) in &sleeping {
        let mut cells: Vec<Point> = tiles.iter().map(|v| v.floor_point()).collect();
        cells.sort_by_key(|p| (-p.y, p.x)); // lowest first: the piece lands bottom-up
        let (mut placed, mut lost) = (Vec::new(), 0);
        for cell in cells {
            let Some(mut p) = PLACE_OFFSETS
                .iter()
                .map(|(dx, dy)| Point::new(cell.x + dx, cell.y + dy))
                .find(|p| !blocked(&scratch, *p, *e))
            else {
                lost += 1;
                continue;
            };
            for _ in 0..3 {
                let below = Point::new(p.x, p.y + 1);
                if blocked(&scratch, below, *e) {
                    break;
                }
                p = below;
            }
            scratch.set_tile(p, Tile::Rock);
            placed.push(p);
        }
        plans.push((*e, placed, lost));
    }
    let support = scratch.supported_mask();
    let attached = |p: &Point| scratch.tile_index(*p).is_some_and(|i| support[i]);

    let (mut settled, mut placed_total, mut lost_total, mut partial) = (0, 0, 0, false);
    {
        let mut terrain = world.resource_mut::<Terrain>();
        for (_, cells, lost) in &plans {
            if !cells.iter().any(attached) {
                continue;
            }
            partial |= !cells.iter().all(attached);
            for p in cells {
                terrain.set_tile(*p, Tile::Rock);
            }
            settled += 1;
            placed_total += cells.len();
            lost_total += lost;
        }
        if partial {
            terrain.request_support_check();
        }
    }
    for (e, cells, _) in &plans {
        if cells.iter().any(attached) {
            world.despawn(*e);
        }
    }
    if let Some(mut stats) = world.get_resource_mut::<DestructionStats>() {
        stats.rubble_settled += settled;
        stats.tiles_settled += placed_total;
        stats.tiles_lost += lost_total;
    }
}
