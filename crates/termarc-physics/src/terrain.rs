//! Destructible tile terrain: solid rock, indestructible bedrock, carving, and detection of
//! rock that has lost its support.

use std::collections::{BTreeMap, VecDeque};
use termarc_core::{Point, Rect, Vec2};

/// What a terrain tile is made of.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tile {
    /// Nothing.
    Empty,
    /// Solid, can be carved.
    Rock,
    /// Solid, never carved, and always supported (an anchor).
    Bedrock,
}

/// Solid/empty unit tiles: tile `(x, y)` covers `[x, x+1) × [y, y+1)` in world units.
/// Outside the bounds everything is empty. Insert it as a resource to collide bodies with it.
///
/// **Support:** rock stays put while it is 4-connected to an *anchor*: a bedrock tile or any
/// solid tile on the map's border. [`Terrain::detach_floating`] removes everything else and
/// returns it as [`Chunk`]s, which [`spawn_rubble`](crate::spawn_rubble) turns into falling
/// bodies.
#[derive(Clone, Debug, PartialEq)]
pub struct Terrain {
    width: i32,
    height: i32,
    tiles: Vec<Tile>,
    /// Friction of rock.
    pub friction: f32,
    /// Restitution of rock.
    pub restitution: f32,
    revision: u64,
    dirty: Option<Rect>,
    removed_since_check: bool,
}

fn union(a: Option<Rect>, b: Rect) -> Rect {
    match a {
        None => b,
        Some(a) => {
            let (x0, y0) = (a.x.min(b.x), a.y.min(b.y));
            let (x1, y1) = (a.right().max(b.right()), a.bottom().max(b.bottom()));
            Rect::new(x0, y0, x1 - x0, y1 - y0)
        }
    }
}

impl Terrain {
    /// An all-empty terrain.
    pub fn new(width: i32, height: i32) -> Self {
        assert!(
            width >= 0 && height >= 0,
            "terrain size must be non-negative"
        );
        Terrain {
            width,
            height,
            tiles: vec![Tile::Empty; (width * height) as usize],
            friction: 1.0,
            restitution: 0.0,
            revision: 0,
            dirty: None,
            // the first check covers whatever the level generator left floating
            removed_since_check: true,
        }
    }

    /// Width in tiles.
    pub fn width(&self) -> i32 {
        self.width
    }

    /// Height in tiles.
    pub fn height(&self) -> i32 {
        self.height
    }

    /// The whole map.
    pub fn bounds(&self) -> Rect {
        Rect::new(0, 0, self.width, self.height)
    }

    fn index(&self, p: Point) -> Option<usize> {
        (p.x >= 0 && p.y >= 0 && p.x < self.width && p.y < self.height)
            .then(|| (p.y * self.width + p.x) as usize)
    }

    /// The tile at `p` (`Empty` outside the map).
    pub fn tile(&self, p: Point) -> Tile {
        self.index(p).map_or(Tile::Empty, |i| self.tiles[i])
    }

    /// Whether tile `p` is solid (rock or bedrock).
    pub fn is_solid(&self, p: Point) -> bool {
        self.tile(p) != Tile::Empty
    }

    /// Whether the world-space point lies in rock.
    pub fn is_solid_at(&self, v: Vec2) -> bool {
        self.is_solid(v.floor_point())
    }

    /// Set one tile's kind (out-of-bounds writes are ignored). Returns whether it changed.
    pub fn set_tile(&mut self, p: Point, tile: Tile) -> bool {
        match self.index(p) {
            Some(i) if self.tiles[i] != tile => {
                if tile == Tile::Empty {
                    self.removed_since_check = true;
                }
                self.tiles[i] = tile;
                self.revision += 1;
                self.dirty = Some(union(self.dirty, Rect::new(p.x, p.y, 1, 1)));
                true
            }
            _ => false,
        }
    }

    /// Set one tile to rock (`true`) or empty (`false`). Returns whether it changed.
    pub fn set(&mut self, p: Point, solid: bool) -> bool {
        self.set_tile(p, if solid { Tile::Rock } else { Tile::Empty })
    }

    /// Set every tile in `rect` to rock or empty.
    pub fn fill(&mut self, rect: Rect, solid: bool) {
        for p in rect.intersect(&self.bounds()).points() {
            self.set(p, solid);
        }
    }

    /// Set every tile in `rect` to `tile`.
    pub fn fill_tile(&mut self, rect: Rect, tile: Tile) {
        for p in rect.intersect(&self.bounds()).points() {
            self.set_tile(p, tile);
        }
    }

    /// Remove the rock whose tile centres lie within `radius` of `center` (bedrock survives).
    /// Returns the tiles removed, in row order.
    pub fn carve_circle(&mut self, center: Vec2, radius: f32) -> Vec<Point> {
        let area = Rect::new(
            (center.x - radius).floor() as i32 - 1,
            (center.y - radius).floor() as i32 - 1,
            (2.0 * radius).ceil() as i32 + 3,
            (2.0 * radius).ceil() as i32 + 3,
        );
        let mut removed = Vec::new();
        for p in area.intersect(&self.bounds()).points() {
            let c = Vec2::new(p.x as f32 + 0.5, p.y as f32 + 0.5);
            if self.tile(p) == Tile::Rock && c.distance(center) <= radius {
                self.set_tile(p, Tile::Empty);
                removed.push(p);
            }
        }
        removed
    }

    /// Increases whenever a tile changes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The area changed since the last call (the solver calls this to wake bodies nearby).
    pub fn take_dirty(&mut self) -> Option<Rect> {
        self.dirty.take()
    }

    /// Number of solid tiles.
    pub fn solid_count(&self) -> usize {
        self.tiles.iter().filter(|t| **t != Tile::Empty).count()
    }

    fn is_anchor(&self, p: Point) -> bool {
        match self.tile(p) {
            Tile::Empty => false,
            Tile::Bedrock => true,
            Tile::Rock => p.x == 0 || p.y == 0 || p.x == self.width - 1 || p.y == self.height - 1,
        }
    }

    /// Make the next [`Terrain::detach_floating`] run a full support check (e.g. after adding
    /// rock that might not be attached to anything).
    pub fn request_support_check(&mut self) {
        self.removed_since_check = true;
    }

    /// Whether tile `p` is solid and connected to an anchor. Runs a full flood fill: call it
    /// rarely, or use [`Terrain::supported_mask`] for many tiles.
    pub fn is_supported(&self, p: Point) -> bool {
        self.index(p).is_some_and(|i| self.supported()[i])
    }

    /// Per-tile support (row-major, `width × height`): true for solid tiles connected to an
    /// anchor.
    pub fn supported_mask(&self) -> Vec<bool> {
        self.supported()
    }

    /// Row-major index of an in-bounds tile.
    pub fn tile_index(&self, p: Point) -> Option<usize> {
        self.index(p)
    }

    /// Whether every solid tile is connected to an anchor (true right after
    /// [`Terrain::detach_floating`]).
    pub fn is_fully_supported(&self) -> bool {
        let supported = self.supported();
        self.tiles
            .iter()
            .zip(&supported)
            .all(|(t, s)| *t == Tile::Empty || *s)
    }

    fn neighbors(p: Point) -> [Point; 4] {
        [
            Point::new(p.x + 1, p.y),
            Point::new(p.x - 1, p.y),
            Point::new(p.x, p.y + 1),
            Point::new(p.x, p.y - 1),
        ]
    }

    /// Flood fill from all anchors.
    fn supported(&self) -> Vec<bool> {
        let mut seen = vec![false; self.tiles.len()];
        let mut queue = VecDeque::new();
        for p in self.bounds().points() {
            if self.is_anchor(p) {
                let i = self.index(p).expect("in bounds");
                seen[i] = true;
                queue.push_back(p);
            }
        }
        while let Some(p) = queue.pop_front() {
            for q in Self::neighbors(p) {
                if let Some(i) = self.index(q)
                    && !seen[i]
                    && self.tiles[i] != Tile::Empty
                {
                    seen[i] = true;
                    queue.push_back(q);
                }
            }
        }
        seen
    }

    /// Remove every rock region that is no longer connected (4-way) to an anchor and return
    /// the regions, in row order of their first tile. Cheap no-op when nothing was removed
    /// since the last check.
    pub fn detach_floating(&mut self) -> Vec<Chunk> {
        if !self.removed_since_check {
            return Vec::new();
        }
        self.removed_since_check = false;
        let mut seen = self.supported();
        let mut chunks = Vec::new();
        for start in self.bounds().points() {
            let i = self.index(start).expect("in bounds");
            if seen[i] || self.tiles[i] == Tile::Empty {
                continue;
            }
            seen[i] = true;
            let mut tiles = vec![start];
            let mut queue = VecDeque::from([start]);
            while let Some(p) = queue.pop_front() {
                for q in Self::neighbors(p) {
                    if let Some(j) = self.index(q)
                        && !seen[j]
                        && self.tiles[j] != Tile::Empty
                    {
                        seen[j] = true;
                        tiles.push(q);
                        queue.push_back(q);
                    }
                }
            }
            tiles.sort_by_key(|p| (p.y, p.x));
            for p in &tiles {
                self.set_tile(*p, Tile::Empty);
            }
            chunks.push(Chunk { tiles });
        }
        // removing floating rock never unsupports anything else
        self.removed_since_check = false;
        chunks
    }
}

/// A connected region of rock that lost its support.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Chunk {
    /// Its tiles, in row order.
    pub tiles: Vec<Point>,
}

/// One rigid piece of rubble cut from a [`Chunk`]: a circle collider plus the tiles it carries
/// (for drawing and for settling back into the terrain).
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    /// Centre of mass (world space).
    pub center: Vec2,
    /// Tile centres relative to `center`.
    pub tiles: Vec<Vec2>,
    /// Collision radius.
    pub radius: f32,
}

impl Chunk {
    /// Number of tiles.
    pub fn len(&self) -> usize {
        self.tiles.len()
    }

    /// Whether it has no tiles.
    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    /// Cut into pieces of at most `block`×`block` tiles (grid-aligned), each approximated by a
    /// circle of about the same area, shrunk to fit its own bounding box so neighbouring pieces
    /// start apart.
    pub fn pieces(&self, block: i32) -> Vec<Piece> {
        let block = block.max(1);
        let mut groups: BTreeMap<(i32, i32), Vec<Point>> = BTreeMap::new();
        for p in &self.tiles {
            groups
                .entry((p.y.div_euclid(block), p.x.div_euclid(block)))
                .or_default()
                .push(*p);
        }
        groups
            .into_values()
            .map(|tiles| {
                let n = tiles.len() as f32;
                let centers: Vec<Vec2> = tiles
                    .iter()
                    .map(|p| Vec2::new(p.x as f32 + 0.5, p.y as f32 + 0.5))
                    .collect();
                let center = centers.iter().fold(Vec2::ZERO, |a, c| a + *c) / n;
                // stay inside the piece's own bounding box: boxes of different blocks are
                // disjoint, so pieces never start overlapping
                let (x0, x1) = tiles.iter().fold((i32::MAX, i32::MIN), |(a, b), p| {
                    (a.min(p.x), b.max(p.x + 1))
                });
                let (y0, y1) = tiles.iter().fold((i32::MAX, i32::MIN), |(a, b), p| {
                    (a.min(p.y), b.max(p.y + 1))
                });
                let inside = (center.x - x0 as f32)
                    .min(x1 as f32 - center.x)
                    .min(center.y - y0 as f32)
                    .min(y1 as f32 - center.y);
                let radius = (n / std::f32::consts::PI)
                    .sqrt()
                    .min(inside - 0.01)
                    .max(0.35);
                Piece {
                    center,
                    tiles: centers.iter().map(|c| *c - center).collect(),
                    radius,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terrain_basics() {
        let mut t = Terrain::new(4, 3);
        assert!(!t.is_solid(Point::new(1, 1)));
        assert!(t.set(Point::new(1, 1), true));
        assert!(!t.set(Point::new(1, 1), true), "no change");
        assert_eq!(t.revision(), 1);
        assert!(t.is_solid_at(Vec2::new(1.9, 1.01)));
        assert!(!t.is_solid(Point::new(-1, 0)) && !t.set(Point::new(9, 9), true));
        t.fill(Rect::new(0, 2, 40, 1), true); // clipped to the map
        assert_eq!(t.solid_count(), 5);
        assert_eq!(t.take_dirty(), Some(Rect::new(0, 1, 4, 2)));
        assert_eq!(t.take_dirty(), None);
    }

    #[test]
    fn carving_respects_bedrock() {
        let mut t = Terrain::new(20, 20);
        t.fill(Rect::new(0, 0, 20, 20), true);
        t.fill_tile(Rect::new(10, 0, 1, 20), Tile::Bedrock);
        let removed = t.carve_circle(Vec2::new(10.0, 10.0), 3.0);
        assert!(!removed.is_empty());
        assert!(removed.iter().all(|p| p.x != 10), "bedrock column survives");
        assert!(removed.iter().all(|p| {
            Vec2::new(p.x as f32 + 0.5, p.y as f32 + 0.5).distance(Vec2::new(10.0, 10.0)) <= 3.0
        }));
        assert_eq!(t.solid_count(), 400 - removed.len());
        assert_eq!(t.tile(Point::new(10, 10)), Tile::Bedrock);
        // carving at the edge of the map doesn't panic
        t.carve_circle(Vec2::new(-1.0, -1.0), 4.0);
    }

    #[test]
    fn severed_overhang_detaches() {
        // ceiling row anchored on the border, with a stalactite hanging from it
        let mut t = Terrain::new(30, 20);
        t.fill(Rect::new(0, 0, 30, 2), true);
        t.fill(Rect::new(10, 2, 3, 8), true); // stalactite rows 2..10
        assert!(t.detach_floating().is_empty(), "nothing removed yet");
        assert!(t.is_fully_supported());
        // cut through its neck
        for x in 10..13 {
            t.set(Point::new(x, 3), false);
        }
        let chunks = t.detach_floating();
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].len(), 3 * 6);
        assert_eq!(chunks[0].tiles[0], Point::new(10, 4));
        assert!(
            !t.is_solid(Point::new(11, 6)),
            "chunk removed from the terrain"
        );
        assert!(t.is_solid(Point::new(11, 2)), "stub still attached");
        assert!(t.is_fully_supported());
        assert!(t.detach_floating().is_empty(), "idempotent");
    }

    #[test]
    fn diagonal_contact_does_not_support_but_bedrock_does() {
        let mut t = Terrain::new(10, 10);
        t.fill(Rect::new(0, 9, 10, 1), true); // floor on the border
        t.set(Point::new(4, 8), true);
        t.set(Point::new(5, 7), true); // only diagonal to (4,8)
        t.set_tile(Point::new(8, 4), Tile::Bedrock); // floating bedrock: an anchor
        t.set(Point::new(8, 5), true);
        assert!(t.set(Point::new(9, 9), false)); // any removal triggers a check
        let chunks = t.detach_floating();
        assert_eq!(
            chunks,
            vec![Chunk {
                tiles: vec![Point::new(5, 7)]
            }]
        );
        assert!(t.is_solid(Point::new(8, 5)));
    }

    #[test]
    fn pieces_preserve_tiles() {
        let chunk = Chunk {
            tiles: Rect::new(3, 4, 7, 5).points().collect(),
        };
        let pieces = chunk.pieces(3);
        assert_eq!(pieces.iter().map(|p| p.tiles.len()).sum::<usize>(), 35);
        for p in &pieces {
            let centroid = p.tiles.iter().fold(Vec2::ZERO, |a, v| a + *v) / p.tiles.len() as f32;
            assert!(centroid.length() < 1e-4, "offsets are about the centre");
            assert!(p.radius >= 0.35 && p.radius <= 1.5);
            assert!(p.tiles.iter().all(|v| v.x.abs() <= 1.5 && v.y.abs() <= 1.5));
        }
        for (i, a) in pieces.iter().enumerate() {
            for b in &pieces[i + 1..] {
                assert!(
                    a.center.distance(b.center) >= a.radius + b.radius - 1e-4,
                    "pieces start apart"
                );
            }
        }
    }
}
