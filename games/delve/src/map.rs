//! The dungeon map resource, level generation and visibility.

use crate::components::*;
use crate::spawn;
use crate::{GameMeta, MAX_DEPTH, TurnOrder};
use termarc::grid::mapgen::{self, Tile as GenTile};
use termarc::prelude::*;

/// Map width in cells.
pub const MAP_W: i32 = 80;
/// Map height in cells.
pub const MAP_H: i32 = 40;
/// How far the player can see.
pub const SIGHT_RADIUS: i32 = 8;

/// A dungeon tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tile {
    /// Rock.
    Wall,
    /// Open floor.
    Floor,
    /// Stairs to the next depth.
    Stairs,
}

/// The current level.
#[derive(Clone, Debug)]
pub struct DungeonMap {
    /// Tiles.
    pub tiles: Grid<Tile>,
    /// Tiles the player has ever seen.
    pub revealed: Grid<bool>,
    /// Tiles the player sees right now.
    pub visible: Grid<bool>,
    /// Depth (1-based).
    pub depth: i32,
}

impl DungeonMap {
    /// An all-wall map.
    pub fn new(depth: i32) -> Self {
        DungeonMap {
            tiles: Grid::new(MAP_W, MAP_H, Tile::Wall),
            revealed: Grid::new(MAP_W, MAP_H, false),
            visible: Grid::new(MAP_W, MAP_H, false),
            depth,
        }
    }
    /// Whether creatures can stand on `p` (ignoring other creatures).
    pub fn is_walkable(&self, p: Point) -> bool {
        matches!(self.tiles.get(p), Some(Tile::Floor | Tile::Stairs))
    }
    /// Whether `p` blocks sight (out of bounds does).
    pub fn is_opaque(&self, p: Point) -> bool {
        !self.is_walkable(p)
    }
    /// Whether the player currently sees `p`.
    pub fn is_visible(&self, p: Point) -> bool {
        self.visible.get(p) == Some(&true)
    }
    /// The map's bounds.
    pub fn rect(&self) -> Rect {
        self.tiles.rect()
    }
}

/// The player entity (panics if missing — callers run only while a game is active).
pub fn player(world: &World) -> Entity {
    world
        .query::<Entity>()
        .with::<Player>()
        .single()
        .expect("player exists")
}

/// The player's position.
pub fn player_pos(world: &World) -> Point {
    world
        .query::<&Position>()
        .with::<Player>()
        .single()
        .expect("player exists")
        .0
}

/// The blocking entity on `p`, if any.
pub fn blocker_at(world: &World, p: Point) -> Option<Entity> {
    world
        .query::<(Entity, &Position)>()
        .with::<BlocksTile>()
        .iter()
        .find(|(_, pos)| pos.0 == p)
        .map(|(e, _)| e)
}

/// Recompute the player's field of view and reveal what they see.
pub fn update_visibility(world: &mut World) {
    let origin = player_pos(world);
    let mut map = world.resource_mut::<DungeonMap>();
    let map = &mut *map;
    map.visible.fill(false);
    let tiles = &map.tiles;
    let (visible, revealed) = (&mut map.visible, &mut map.revealed);
    fov(
        origin,
        SIGHT_RADIUS,
        |p| !matches!(tiles.get(p), Some(Tile::Floor | Tile::Stairs)),
        |p| {
            visible.set(p, true);
            revealed.set(p, true);
        },
    );
}

/// Build the map for `depth`, move the player to its start, and populate it.
/// Everything on the old level (except the player and their pack) is removed.
pub fn generate_level(world: &mut World, depth: i32) {
    let player = player(world);
    let on_level: Vec<Entity> = world
        .query::<Entity>()
        .with::<Position>()
        .iter()
        .filter(|e| *e != player)
        .collect();
    for e in on_level {
        world.despawn(e);
    }

    let mut rng = world.remove_resource::<Rng>().expect("rng");
    let generated = match depth % 3 {
        1 => mapgen::rooms_and_corridors(MAP_W, MAP_H, 14, 4, 10, &mut rng),
        2 => mapgen::bsp(MAP_W, MAP_H, 8, &mut rng),
        _ => mapgen::cellular_automata(MAP_W, MAP_H, 0.45, 4, &mut rng),
    };
    let mut map = DungeonMap::new(depth);
    map.tiles = generated.tiles.map(|_, t| {
        if *t == GenTile::Floor {
            Tile::Floor
        } else {
            Tile::Wall
        }
    });

    // The exit goes on the reachable floor tile farthest from the start.
    let dm = DijkstraMap::new(
        MAP_W,
        MAP_H,
        &[generated.start],
        |p| generated.is_floor(p),
        true,
    );
    let exit = generated
        .floor_points()
        .into_iter()
        .filter(|p| dm.get(*p) != termarc::grid::dijkstra::UNREACHABLE)
        .max_by_key(|p| (dm.get(*p), p.y, p.x))
        .unwrap_or(generated.start);
    if depth < MAX_DEPTH {
        map.tiles[exit] = Tile::Stairs;
    }

    world.insert_resource(map);
    world
        .get_mut::<Position>(player)
        .expect("player position")
        .0 = generated.start;
    world.resource_mut::<GameMeta>().depth = depth;

    let mut order = TurnOrder::default();
    order
        .0
        .add_ready(player, world.get::<Speed>(player).map_or(10, |s| s.0));
    world.insert_resource(order);

    spawn::populate(world, &generated, depth, exit, &mut rng);
    if depth >= MAX_DEPTH {
        spawn::amulet(world, exit);
    }
    world.insert_resource(rng);
    update_visibility(world);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::new_game_world;

    #[test]
    fn every_depth_is_connected_and_has_an_exit() {
        for seed in 0..10 {
            let mut w = new_game_world(seed);
            for depth in 1..=MAX_DEPTH {
                generate_level(&mut w, depth);
                let map = w.resource::<DungeonMap>().clone();
                let start = player_pos(&w);
                assert!(map.is_walkable(start));
                let dm = DijkstraMap::new(MAP_W, MAP_H, &[start], |p| map.is_walkable(p), true);
                let stairs: Vec<Point> = map
                    .tiles
                    .iter()
                    .filter(|(_, t)| **t == Tile::Stairs)
                    .map(|(p, _)| p)
                    .collect();
                if depth < MAX_DEPTH {
                    assert_eq!(stairs.len(), 1, "seed {seed} depth {depth}");
                    assert!(dm.get(stairs[0]) < termarc::grid::dijkstra::UNREACHABLE);
                } else {
                    assert!(stairs.is_empty());
                    assert_eq!(w.query::<&Amulet>().count(), 1);
                }
                // all monsters and items stand on reachable floor
                for pos in w.query::<&Position>().iter() {
                    assert!(map.is_walkable(pos.0));
                    assert!(dm.get(pos.0) < termarc::grid::dijkstra::UNREACHABLE);
                }
            }
        }
    }

    #[test]
    fn visibility_reveals_around_player() {
        let w = new_game_world(3);
        let map = w.resource::<DungeonMap>();
        let p = player_pos(&w);
        assert!(map.is_visible(p));
        assert!(map.revealed[p]);
        assert!(map.visible.count(|v| *v) > 1);
        for (q, v) in map.visible.iter() {
            if *v {
                assert!(q.distance_sq(p) <= i64::from(SIGHT_RADIUS * SIGHT_RADIUS));
            }
        }
    }
}
