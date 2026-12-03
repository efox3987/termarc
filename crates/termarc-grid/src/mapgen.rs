//! Procedural map generation. Every generator is deterministic for a given [`Rng`] state,
//! surrounds the map with walls, and produces a single 4-connected floor region.

use crate::Grid;
use std::collections::VecDeque;
use termarc_core::{Point, Rect, Rng};

/// A generated tile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tile {
    /// Solid rock.
    Wall,
    /// Walkable floor.
    Floor,
}

/// A generated level.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Map {
    /// The tiles.
    pub tiles: Grid<Tile>,
    /// Rooms (empty for cave-like generators).
    pub rooms: Vec<Rect>,
    /// A suggested player start (always floor).
    pub start: Point,
}

impl Map {
    /// Whether `p` is floor.
    pub fn is_floor(&self, p: Point) -> bool {
        self.tiles.get(p) == Some(&Tile::Floor)
    }
    /// All floor points.
    pub fn floor_points(&self) -> Vec<Point> {
        self.tiles
            .iter()
            .filter(|(_, t)| **t == Tile::Floor)
            .map(|(p, _)| p)
            .collect()
    }
    /// `#`/`.` rendering.
    pub fn to_ascii(&self) -> String {
        self.tiles.map(|_, t| *t == Tile::Wall).to_ascii('#', '.')
    }
}

fn carve(tiles: &mut Grid<Tile>, r: Rect) {
    tiles.fill_rect(r, Tile::Floor);
}

fn carve_h(tiles: &mut Grid<Tile>, x0: i32, x1: i32, y: i32) {
    for x in x0.min(x1)..=x0.max(x1) {
        tiles.set(Point::new(x, y), Tile::Floor);
    }
}

fn carve_v(tiles: &mut Grid<Tile>, y0: i32, y1: i32, x: i32) {
    for y in y0.min(y1)..=y0.max(y1) {
        tiles.set(Point::new(x, y), Tile::Floor);
    }
}

fn corridor(tiles: &mut Grid<Tile>, a: Point, b: Point, rng: &mut Rng) {
    if rng.chance(0.5) {
        carve_h(tiles, a.x, b.x, a.y);
        carve_v(tiles, a.y, b.y, b.x);
    } else {
        carve_v(tiles, a.y, b.y, a.x);
        carve_h(tiles, a.x, b.x, b.y);
    }
}

fn interior(w: i32, h: i32) -> Rect {
    Rect::new(1, 1, w - 2, h - 2)
}

fn fallback(w: i32, h: i32) -> Map {
    let mut tiles = Grid::new(w, h, Tile::Wall);
    let r = interior(w, h);
    carve(&mut tiles, r);
    let start = if r.is_empty() {
        Point::ZERO
    } else {
        r.center()
    };
    if r.is_empty() {
        tiles.set(start, Tile::Floor);
    }
    Map {
        tiles,
        rooms: vec![r],
        start,
    }
}

/// Random non-overlapping rectangular rooms joined in sequence by L-shaped corridors.
pub fn rooms_and_corridors(
    w: i32,
    h: i32,
    max_rooms: usize,
    min_size: i32,
    max_size: i32,
    rng: &mut Rng,
) -> Map {
    let mut tiles = Grid::new(w, h, Tile::Wall);
    let mut rooms: Vec<Rect> = Vec::new();
    let min_size = min_size.max(1);
    let max_size = max_size.max(min_size);
    for _ in 0..max_rooms * 4 {
        if rooms.len() >= max_rooms {
            break;
        }
        let rw = rng.range_inclusive(min_size, max_size);
        let rh = rng.range_inclusive(min_size, max_size);
        if rw > w - 2 || rh > h - 2 {
            continue;
        }
        let x = rng.range_inclusive(1, w - rw - 1);
        let y = rng.range_inclusive(1, h - rh - 1);
        let room = Rect::new(x, y, rw, rh);
        let padded = Rect::new(x - 1, y - 1, rw + 2, rh + 2);
        if rooms.iter().any(|r| r.intersects(&padded)) {
            continue;
        }
        carve(&mut tiles, room);
        if let Some(prev) = rooms.last() {
            corridor(&mut tiles, prev.center(), room.center(), rng);
        }
        rooms.push(room);
    }
    if rooms.is_empty() {
        return fallback(w, h);
    }
    let start = rooms[0].center();
    Map {
        tiles,
        rooms,
        start,
    }
}

/// Binary space partitioning: recursively split the map, put a room in each leaf, connect
/// siblings. Produces evenly spread, tidy layouts.
pub fn bsp(w: i32, h: i32, min_leaf: i32, rng: &mut Rng) -> Map {
    let min_leaf = min_leaf.max(5);
    let mut tiles = Grid::new(w, h, Tile::Wall);
    let mut rooms = Vec::new();
    fn split(
        r: Rect,
        min_leaf: i32,
        rng: &mut Rng,
        tiles: &mut Grid<Tile>,
        rooms: &mut Vec<Rect>,
    ) -> Option<Point> {
        let can_h = r.h >= 2 * min_leaf;
        let can_v = r.w >= 2 * min_leaf;
        if !(can_h || can_v) || (r.w < min_leaf * 3 && r.h < min_leaf * 3 && rng.chance(0.25)) {
            // leaf: a room with a 1-cell margin inside the leaf
            let rw = rng.range_inclusive((r.w / 2).max(3).min(r.w - 2), r.w - 2);
            let rh = rng.range_inclusive((r.h / 2).max(3).min(r.h - 2), r.h - 2);
            if rw < 1 || rh < 1 {
                return None;
            }
            let x = rng.range_inclusive(r.x + 1, r.right() - rw - 1);
            let y = rng.range_inclusive(r.y + 1, r.bottom() - rh - 1);
            let room = Rect::new(x, y, rw, rh);
            carve(tiles, room);
            rooms.push(room);
            return Some(room.center());
        }
        let horizontal = if can_h && can_v {
            r.h > r.w || (r.h == r.w && rng.chance(0.5))
        } else {
            can_h
        };
        let (a, b) = if horizontal {
            let cut = rng.range_inclusive(min_leaf, r.h - min_leaf);
            r.split_top(cut)
        } else {
            let cut = rng.range_inclusive(min_leaf, r.w - min_leaf);
            r.split_left(cut)
        };
        let ca = split(a, min_leaf, rng, tiles, rooms);
        let cb = split(b, min_leaf, rng, tiles, rooms);
        match (ca, cb) {
            (Some(pa), Some(pb)) => {
                corridor(tiles, pa, pb, rng);
                Some(if rng.chance(0.5) { pa } else { pb })
            }
            (x, None) | (None, x) => x,
        }
    }
    let area = Rect::new(0, 0, w, h);
    if split(area, min_leaf, rng, &mut tiles, &mut rooms).is_none() || rooms.is_empty() {
        return fallback(w, h);
    }
    // corridors may run along the border row/col of a leaf; re-wall the map edge
    seal_border(&mut tiles);
    let mut map = Map {
        start: rooms[0].center(),
        tiles,
        rooms,
    };
    keep_largest_region(&mut map.tiles);
    if !map.is_floor(map.start) {
        map.start = map.floor_points()[0];
    }
    Map { ..map }
}

/// Cave-like maps from a cellular automaton (the "4-5 rule"), keeping the largest cave.
pub fn cellular_automata(w: i32, h: i32, fill: f32, iterations: u32, rng: &mut Rng) -> Map {
    let inner = interior(w, h);
    let mut tiles = Grid::from_fn(w, h, |p| {
        if inner.contains(p) && !rng.chance(fill) {
            Tile::Floor
        } else {
            Tile::Wall
        }
    });
    for _ in 0..iterations {
        let prev = tiles.clone();
        tiles = Grid::from_fn(w, h, |p| {
            if !inner.contains(p) {
                return Tile::Wall;
            }
            let walls = Rect::new(p.x - 1, p.y - 1, 3, 3)
                .points()
                .filter(|q| prev.get(*q).is_none_or(|t| *t == Tile::Wall))
                .count();
            if walls >= 5 { Tile::Wall } else { Tile::Floor }
        });
    }
    keep_largest_region(&mut tiles);
    let floors: Vec<Point> = tiles
        .iter()
        .filter(|(_, t)| **t == Tile::Floor)
        .map(|(p, _)| p)
        .collect();
    if floors.is_empty() {
        return fallback(w, h);
    }
    let c = Point::new(w / 2, h / 2);
    let start = *floors
        .iter()
        .min_by_key(|p| (p.distance_sq(c), p.y, p.x))
        .expect("non-empty");
    Map {
        tiles,
        rooms: Vec::new(),
        start,
    }
}

/// A random walk carving floor until `coverage` (0..1) of the interior is open.
pub fn drunkard_walk(w: i32, h: i32, coverage: f32, rng: &mut Rng) -> Map {
    let inner = interior(w, h);
    if inner.is_empty() {
        return fallback(w, h);
    }
    let mut tiles = Grid::new(w, h, Tile::Wall);
    let target = ((inner.area() as f32) * coverage.clamp(0.05, 0.9)) as usize;
    let start = inner.center();
    let mut p = start;
    tiles[p] = Tile::Floor;
    let mut open = 1;
    let mut steps = 0usize;
    let budget = (inner.area() as usize) * 400;
    while open < target && steps < budget {
        let d = termarc_core::Dir::CARDINAL[rng.index(4)];
        let n = p + d.offset();
        if inner.contains(n) {
            p = n;
            if tiles[p] == Tile::Wall {
                tiles[p] = Tile::Floor;
                open += 1;
            }
        }
        steps += 1;
    }
    Map {
        tiles,
        rooms: Vec::new(),
        start,
    }
}

fn seal_border(tiles: &mut Grid<Tile>) {
    let (w, h) = (tiles.width(), tiles.height());
    for x in 0..w {
        tiles.set(Point::new(x, 0), Tile::Wall);
        tiles.set(Point::new(x, h - 1), Tile::Wall);
    }
    for y in 0..h {
        tiles.set(Point::new(0, y), Tile::Wall);
        tiles.set(Point::new(w - 1, y), Tile::Wall);
    }
}

/// 4-connected floor regions, largest first.
pub fn regions(tiles: &Grid<Tile>) -> Vec<Vec<Point>> {
    let mut seen = Grid::new(tiles.width(), tiles.height(), false);
    let mut out = Vec::new();
    for (p, t) in tiles.iter() {
        if *t != Tile::Floor || seen[p] {
            continue;
        }
        let mut region = Vec::new();
        let mut q = VecDeque::from([p]);
        seen[p] = true;
        while let Some(c) = q.pop_front() {
            region.push(c);
            for n in c.neighbors4() {
                if tiles.get(n) == Some(&Tile::Floor) && !seen[n] {
                    seen[n] = true;
                    q.push_back(n);
                }
            }
        }
        out.push(region);
    }
    out.sort_by_key(|r| std::cmp::Reverse(r.len()));
    out
}

/// Fill every floor region except the largest with wall.
pub fn keep_largest_region(tiles: &mut Grid<Tile>) {
    for region in regions(tiles).into_iter().skip(1) {
        for p in region {
            tiles[p] = Tile::Wall;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::{
        ProptestConfig, TestCaseError, any, prop_assert, prop_assert_eq, proptest,
    };

    fn check(map: &Map) -> Result<(), TestCaseError> {
        let (w, h) = (map.tiles.width(), map.tiles.height());
        for p in map.tiles.rect().points() {
            if p.x == 0 || p.y == 0 || p.x == w - 1 || p.y == h - 1 {
                prop_assert_eq!(map.tiles[p], Tile::Wall, "border must be wall at {:?}", p);
            }
        }
        let regs = regions(&map.tiles);
        prop_assert_eq!(
            regs.len(),
            1,
            "floor must be one connected region\n{}",
            map.to_ascii()
        );
        prop_assert!(map.is_floor(map.start), "start must be floor");
        for (i, a) in map.rooms.iter().enumerate() {
            prop_assert!(
                Rect::new(1, 1, w - 2, h - 2).contains_rect(a),
                "room {:?} out of bounds",
                a
            );
            for b in &map.rooms[i + 1..] {
                prop_assert!(!a.intersects(b), "rooms overlap: {:?} {:?}", a, b);
            }
        }
        Ok(())
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        #[test]
        fn rooms_and_corridors_valid(seed in any::<u64>(), w in 10..90i32, h in 8..50i32) {
            let m = rooms_and_corridors(w, h, 12, 3, 9, &mut Rng::seed_from_u64(seed));
            check(&m)?;
            prop_assert_eq!(&m, &rooms_and_corridors(w, h, 12, 3, 9, &mut Rng::seed_from_u64(seed)));
        }

        #[test]
        fn bsp_valid(seed in any::<u64>(), w in 12..90i32, h in 12..50i32) {
            let m = bsp(w, h, 6, &mut Rng::seed_from_u64(seed));
            check(&m)?;
        }

        #[test]
        fn caves_valid(seed in any::<u64>(), w in 10..80i32, h in 8..40i32) {
            check(&cellular_automata(w, h, 0.45, 4, &mut Rng::seed_from_u64(seed)))?;
        }

        #[test]
        fn drunkard_valid(seed in any::<u64>(), w in 5..80i32, h in 5..40i32) {
            check(&drunkard_walk(w, h, 0.4, &mut Rng::seed_from_u64(seed)))?;
        }
    }

    #[test]
    fn tiny_maps_fall_back() {
        let m = rooms_and_corridors(5, 5, 5, 6, 8, &mut Rng::seed_from_u64(1));
        assert_eq!(m.rooms, [Rect::new(1, 1, 3, 3)]);
        assert!(m.is_floor(m.start));
    }

    #[test]
    fn golden_maps() {
        let mut rng = Rng::seed_from_u64(1234);
        insta::assert_snapshot!(
            "rooms_and_corridors",
            rooms_and_corridors(50, 20, 8, 3, 8, &mut rng).to_ascii()
        );
        insta::assert_snapshot!("bsp", bsp(50, 20, 6, &mut rng).to_ascii());
        insta::assert_snapshot!(
            "cave",
            cellular_automata(50, 20, 0.45, 4, &mut rng).to_ascii()
        );
        insta::assert_snapshot!("drunkard", drunkard_walk(50, 20, 0.35, &mut rng).to_ascii());
    }
}
