//! Procedural caves with landing pads.
//!
//! Units are Braille dots (1 terrain tile = 1 dot; a terminal cell is 2×4 dots). Generation:
//! a coarse cellular-automaton cave (8×8-dot cells) → coarse A* tunnels that link the start,
//! fuel and target pads (tunnelling through rock where needed) → upscale with noisy, smoothed
//! edges → a 9-dot-radius flight corridor carved along the tunnels → pad chambers with flat
//! bedrock pads → a bedrock frame. Loose rock left by carving is removed, so a level starts
//! fully supported. Every level is checked flyable by [`flyable`].

use std::collections::VecDeque;
use termarc::grid::mapgen::{self, Tile as MapTile};
use termarc::prelude::*;

/// Level size in dots (two screens by two screens at 80×24).
pub const LEVEL_W: i32 = 320;
/// Level height in dots.
pub const LEVEL_H: i32 = 192;
const CELL: i32 = 8;
/// Corridor radius carved along the route between pads.
pub const CORRIDOR: f32 = 9.0;
/// Clearance the ship needs (dots from its centre to rock).
pub const SHIP_CLEARANCE: i32 = 5;
/// Half the width of a landing pad.
pub const PAD_HALF: i32 = 8;

/// What a pad is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PadKind {
    /// Where the ship starts.
    Start,
    /// Refuel stop.
    Fuel,
    /// Land here to finish the level (and to drop off rescued miners): the base.
    Target,
    /// Miners are stranded here.
    Rescue,
}

/// A landing pad: a flat bedrock strip.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Pad {
    /// Its role.
    pub kind: PadKind,
    /// Centre column (dots).
    pub x: i32,
    /// Row of the pad surface (the first solid row).
    pub top: i32,
}

impl Pad {
    /// The pad's surface tiles.
    pub fn rect(&self) -> Rect {
        Rect::new(self.x - PAD_HALF, self.top, 2 * PAD_HALF + 1, 2)
    }
    /// Where a ship standing on the pad has its centre.
    pub fn spawn(&self) -> Vec2 {
        Vec2::new(
            self.x as f32 + 0.5,
            self.top as f32 - crate::ship::FOOT_DEPTH - 0.05,
        )
    }
    /// A point in the air above the pad (for flight checks and pointers).
    pub fn approach(&self) -> Point {
        Point::new(self.x, self.top - 8)
    }
    /// Whether world-space `x` lies over the pad.
    pub fn covers_x(&self, x: f32) -> bool {
        x >= (self.x - PAD_HALF) as f32 && x <= (self.x + PAD_HALF + 1) as f32
    }
}

/// A generated level (a resource).
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    /// Level number (1-based).
    pub number: u32,
    /// Generation seed.
    pub seed: u64,
    /// Pads: start, fuel, target, then rescue pads.
    pub pads: Vec<Pad>,
    /// One entry per stranded miner: the index of the pad they wait on.
    pub miners: Vec<usize>,
}

impl Level {
    /// The pad of a kind (the first one).
    pub fn pad(&self, kind: PadKind) -> &Pad {
        self.pads
            .iter()
            .find(|p| p.kind == kind)
            .expect("every level has every pad kind")
    }
    /// Index of the pad of a kind.
    pub fn pad_index(&self, kind: PadKind) -> usize {
        self.pads
            .iter()
            .position(|p| p.kind == kind)
            .expect("every level has every pad kind")
    }
    /// Which pad, if any, is bedrock tile `p` part of.
    pub fn pad_at(&self, p: Point) -> Option<&Pad> {
        self.pads.iter().find(|pad| pad.rect().contains(p))
    }
}

/// Generate level `number` from `seed`.
pub fn generate(seed: u64, number: u32) -> (Terrain, Level) {
    let mut rng = Rng::seed_from_u64(seed ^ (u64::from(number) << 32));
    let (cw, ch) = (LEVEL_W / CELL, LEVEL_H / CELL);
    let mut coarse = mapgen::cellular_automata(cw, ch, 0.47, 4, &mut rng).tiles;
    let wall = |g: &Grid<MapTile>, p: Point| g.get(p).is_none_or(|t| *t == MapTile::Wall);

    // pad sites: floor with rock below and headroom, one per third of the map
    let thirds = [(2, cw / 3), (cw / 3, 2 * cw / 3), (2 * cw / 3, cw - 2)];
    let kinds = [PadKind::Start, PadKind::Fuel, PadKind::Target];
    let mut sites = Vec::new();
    for ((x0, x1), _) in thirds.iter().zip(kinds) {
        // keep pads well apart so one pad's chamber can't touch another (chambers are 25 wide)
        let min_x = sites.last().map_or(*x0, |p: &Point| (p.x + 4).max(*x0));
        let candidates: Vec<Point> = coarse
            .points()
            .filter(|p| (min_x..*x1).contains(&p.x) && p.y >= 3 && p.y <= ch - 3)
            .filter(|p| !wall(&coarse, *p) && !wall(&coarse, *p + Point::new(0, -1)))
            .filter(|p| wall(&coarse, *p + Point::new(0, 1)))
            .collect();
        let site = match rng.choose(&candidates) {
            Some(p) => *p,
            None => Point::new(rng.range(min_x.min(*x1 - 1), *x1), rng.range(4, ch - 3)),
        };
        sites.push(site);
    }
    let mut kinds = kinds.to_vec();
    // one or two rescue pads anywhere, as far from the other pads as those are from each other
    for _ in 0..2 {
        let apart = |p: &Point, sites: &[Point]| sites.iter().all(|s| (p.x - s.x).abs() >= 4);
        let candidates: Vec<Point> = coarse
            .points()
            .filter(|p| p.x >= 3 && p.x < cw - 3 && p.y >= 3 && p.y <= ch - 3)
            .filter(|p| apart(p, &sites))
            .filter(|p| !wall(&coarse, *p) && !wall(&coarse, *p + Point::new(0, -1)))
            .filter(|p| wall(&coarse, *p + Point::new(0, 1)))
            .collect();
        let site = match rng.choose(&candidates) {
            Some(p) => Some(*p),
            None => {
                let free: Vec<i32> = (3..cw - 3)
                    .filter(|x| apart(&Point::new(*x, 0), &sites))
                    .collect();
                rng.choose(&free)
                    .map(|x| Point::new(*x, rng.range(4, ch - 3)))
            }
        };
        if let Some(site) = site {
            sites.push(site);
            kinds.push(PadKind::Rescue);
        }
    }
    // make every site a floor cell with headroom and rock beneath, and link them
    for s in &sites {
        coarse.set(*s, MapTile::Floor);
        coarse.set(*s + Point::new(0, -1), MapTile::Floor);
        coarse.set(*s + Point::new(0, 1), MapTile::Wall);
    }
    // tunnels link every pad, left to right
    let mut ordered = sites.clone();
    ordered.sort_by_key(|p| (p.x, p.y));
    let mut route: Vec<Point> = vec![ordered[0]];
    for pair in ordered.windows(2) {
        let from = pair[0] + Point::new(0, -1);
        let to = pair[1] + Point::new(0, -1);
        let path = astar(
            from,
            to,
            |p| {
                let inside = p.x >= 1 && p.y >= 1 && p.x < cw - 1 && p.y < ch - 2;
                // never route through a pad or the rock its foundation will fill
                let under_pad = sites
                    .iter()
                    .any(|s| (p.x - s.x).abs() <= 2 && (s.y..=s.y + 1).contains(&p.y));
                (inside && !under_pad).then(|| if wall(&coarse, p) { 6 } else { 1 })
            },
            false,
            10_000,
        )
        .unwrap_or_default();
        route.push(from);
        route.extend(path);
    }

    // upscale with ragged, smoothed edges
    let mut solid = Grid::from_fn(LEVEL_W, LEVEL_H, |p| {
        wall(&coarse, Point::new(p.x / CELL, p.y / CELL))
    });
    let edge = solid.map(|p, s| {
        Rect::new(p.x - 3, p.y - 3, 7, 7)
            .points()
            .any(|q| solid.get(q).is_some_and(|t| t != s))
    });
    for p in solid.points().collect::<Vec<_>>() {
        if edge.get(p) == Some(&true) && rng.chance(0.4) {
            let v = !solid.get(p).copied().unwrap_or(true);
            solid.set(p, v);
        }
    }
    for _ in 0..3 {
        let prev = solid.clone();
        solid = Grid::from_fn(LEVEL_W, LEVEL_H, |p| {
            Rect::new(p.x - 1, p.y - 1, 3, 3)
                .points()
                .filter(|q| prev.get(*q).is_none_or(|t| *t))
                .count()
                >= 5
        });
    }

    let mut t = Terrain::new(LEVEL_W, LEVEL_H);
    for (p, s) in solid.iter() {
        if *s {
            t.set(p, true);
        }
    }
    // the flight corridor
    let centre = |c: Point| {
        Vec2::new(
            (c.x * CELL + CELL / 2) as f32,
            (c.y * CELL + CELL / 2) as f32,
        )
    };
    for w in route.windows(2) {
        let (a, b) = (centre(w[0]), centre(w[1]));
        let steps = (a.distance(b) / 2.0).ceil().max(1.0) as i32;
        for i in 0..=steps {
            t.carve_circle(a.lerp(b, i as f32 / steps as f32), CORRIDOR);
        }
    }
    // pads: a chamber above a flat bedrock strip on a rock foundation
    let pads: Vec<Pad> = sites
        .iter()
        .zip(kinds.iter().copied())
        .map(|(s, kind)| Pad {
            kind,
            x: s.x * CELL + CELL / 2,
            top: (s.y + 1) * CELL,
        })
        .collect();
    // chambers and foundations first, then every bedrock strip, so nearby pads can't
    // overwrite each other
    for pad in &pads {
        t.fill(Rect::new(pad.x - 12, pad.top - 22, 25, 22), false);
        t.fill(
            Rect::new(pad.x - PAD_HALF - 2, pad.top, 2 * PAD_HALF + 5, 8),
            true,
        );
    }
    for pad in &pads {
        t.fill(
            Rect::new(pad.x - PAD_HALF, pad.top - 12, 2 * PAD_HALF + 1, 12),
            false,
        );
        t.fill_tile(pad.rect(), termarc::physics::Tile::Bedrock);
    }
    // frame, then drop anything the carving left floating
    for r in [
        Rect::new(0, 0, LEVEL_W, 2),
        Rect::new(0, LEVEL_H - 2, LEVEL_W, 2),
        Rect::new(0, 0, 2, LEVEL_H),
        Rect::new(LEVEL_W - 2, 0, 2, LEVEL_H),
    ] {
        t.fill_tile(r, termarc::physics::Tile::Bedrock);
    }
    t.detach_floating();
    t.take_dirty();
    let mut miners = Vec::new();
    for (i, pad) in pads.iter().enumerate() {
        if pad.kind == PadKind::Rescue {
            for _ in 0..rng.range(1, 3) {
                miners.push(i);
            }
        }
    }
    (
        t,
        Level {
            number,
            seed,
            pads,
            miners,
        },
    )
}

/// Cells where the ship's centre can be: at least [`SHIP_CLEARANCE`] dots (Chebyshev) from rock.
pub fn clearance(t: &Terrain) -> Grid<bool> {
    let (w, h) = (t.width(), t.height());
    let mut dist = Grid::new(w, h, i32::MAX);
    let mut queue = VecDeque::new();
    for p in t.bounds().points() {
        if t.is_solid(p) {
            dist.set(p, 0);
            queue.push_back(p);
        }
    }
    while let Some(p) = queue.pop_front() {
        let d = dist.get(p).copied().unwrap_or(0);
        for q in Rect::new(p.x - 1, p.y - 1, 3, 3).points() {
            if dist.get(q).is_some_and(|e| *e > d + 1) {
                dist.set(q, d + 1);
                queue.push_back(q);
            }
        }
    }
    dist.map(|_, d| *d > SHIP_CLEARANCE)
}

/// Whether the ship can fly from the start pad to every other pad.
pub fn flyable(t: &Terrain, level: &Level) -> bool {
    let clear = clearance(t);
    let start = level.pad(PadKind::Start).approach();
    if clear.get(start) != Some(&true) {
        return false;
    }
    let mut seen = Grid::new(t.width(), t.height(), false);
    seen.set(start, true);
    let mut queue = VecDeque::from([start]);
    while let Some(p) = queue.pop_front() {
        for q in clear.neighbors4(p).collect::<Vec<_>>() {
            if clear.get(q) == Some(&true) && seen.get(q) == Some(&false) {
                seen.set(q, true);
                queue.push_back(q);
            }
        }
    }
    level
        .pads
        .iter()
        .all(|pad| seen.get(pad.approach()) == Some(&true))
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::{ProptestConfig, any, prop_assert, prop_assert_eq, proptest};

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(std::env::var("PROPTEST_CASES").ok().and_then(|v| v.parse().ok()).unwrap_or(48)))]
        #[test]
        fn every_level_is_flyable_and_well_formed(seed in any::<u64>(), number in 1u32..20) {
            let (t, level) = generate(seed, number);
            prop_assert!(flyable(&t, &level), "seed {seed} level {number} not flyable");
            let rescue = level.pads.iter().filter(|p| p.kind == PadKind::Rescue).count();
            prop_assert!((1..=2).contains(&rescue), "{rescue} rescue pads");
            prop_assert_eq!(level.pads.len(), 3 + rescue);
            prop_assert!(!level.miners.is_empty() && level.miners.len() <= 2 * rescue);
            prop_assert!(level.miners.iter().all(|i| level.pads[*i].kind == PadKind::Rescue));
            for (i, a) in level.pads.iter().enumerate() {
                for b in &level.pads[i + 1..] {
                    prop_assert!((a.x - b.x).abs() >= 32, "pads overlap: {a:?} {b:?}");
                }
            }
            prop_assert!(t.is_fully_supported(), "nothing floating at the start");
            for pad in &level.pads {
                // flat bedrock surface with open air above
                for p in pad.rect().points() {
                    prop_assert_eq!(t.tile(p), termarc::physics::Tile::Bedrock);
                }
                for x in pad.x - PAD_HALF..=pad.x + PAD_HALF {
                    for y in pad.top - 12..pad.top {
                        prop_assert!(!t.is_solid(Point::new(x, y)), "rock above pad at ({x},{y})");
                    }
                }
            }
            let (a, b, c) = (level.pad(PadKind::Start).x, level.pad(PadKind::Fuel).x, level.pad(PadKind::Target).x);
            prop_assert!(a < b && b < c, "pads run left to right: {a} {b} {c}");
            // the frame is bedrock
            prop_assert_eq!(t.tile(Point::new(0, 0)), termarc::physics::Tile::Bedrock);
            prop_assert_eq!(t.tile(Point::new(LEVEL_W - 1, LEVEL_H - 1)), termarc::physics::Tile::Bedrock);
        }
    }

    #[test]
    fn deterministic_and_varied() {
        assert_eq!(generate(5, 1), generate(5, 1));
        assert_ne!(generate(5, 1).0, generate(5, 2).0, "levels differ");
        assert_ne!(generate(5, 1).0, generate(6, 1).0, "seeds differ");
    }

    #[test]
    fn a_walled_off_pad_is_not_flyable() {
        let (mut t, level) = generate(9, 1);
        let target = *level.pad(PadKind::Target);
        t.fill(Rect::new(target.x - 30, target.top - 40, 61, 40), true);
        assert!(!flyable(&t, &level));
    }
}
