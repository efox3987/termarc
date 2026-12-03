//! Dijkstra maps ("distance fields"): for every tile, the cost to reach the nearest goal.
//!
//! Monsters roll *downhill* to chase, and roll downhill on a [`DijkstraMap::flee`] map to
//! run away intelligently (they don't get cornered).

use crate::Grid;
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use termarc_core::{Dir, Point};

/// Value for unreachable tiles.
pub const UNREACHABLE: i32 = i32::MAX;

/// A grid of distances to the nearest goal.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DijkstraMap {
    values: Grid<i32>,
    diagonal: bool,
}

impl DijkstraMap {
    /// Distances from `goals` over tiles where `passable(p)` holds (unit step cost).
    pub fn new(
        w: i32,
        h: i32,
        goals: &[Point],
        passable: impl Fn(Point) -> bool,
        diagonal: bool,
    ) -> Self {
        let mut values = Grid::new(w, h, UNREACHABLE);
        for &g in goals {
            values.set(g, 0);
        }
        let mut m = DijkstraMap { values, diagonal };
        m.relax(&passable);
        m
    }

    /// Run Dijkstra from the current values (any finite value is a seed).
    fn relax(&mut self, passable: &impl Fn(Point) -> bool) {
        let mut heap: BinaryHeap<Reverse<(i32, Point)>> = self
            .values
            .iter()
            .filter(|(_, v)| **v != UNREACHABLE)
            .map(|(p, v)| Reverse((*v, p)))
            .collect();
        let dirs: &[Dir] = if self.diagonal {
            &Dir::ALL
        } else {
            &Dir::CARDINAL
        };
        while let Some(Reverse((d, p))) = heap.pop() {
            if d > self.values[p] {
                continue;
            }
            for dir in dirs {
                let n = p + dir.offset();
                if !self.values.in_bounds(n) || !passable(n) {
                    continue;
                }
                let nd = d.saturating_add(1);
                if nd < self.values[n] {
                    self.values[n] = nd;
                    heap.push(Reverse((nd, n)));
                }
            }
        }
    }

    /// A map for fleeing from the goals of `self`: values are scaled by `-coefficient`
    /// (typically 1.2) and re-relaxed, so walking downhill moves away from the goals while
    /// still preferring escape routes over dead ends.
    pub fn flee(&self, coefficient: f32, passable: impl Fn(Point) -> bool) -> DijkstraMap {
        let values = self.values.map(|_, &v| {
            if v == UNREACHABLE {
                UNREACHABLE
            } else {
                (-(v as f32) * coefficient).round() as i32
            }
        });
        let mut m = DijkstraMap {
            values,
            diagonal: self.diagonal,
        };
        m.relax(&passable);
        m
    }

    /// Distance at `p` ([`UNREACHABLE`] if unreachable or out of bounds).
    pub fn get(&self, p: Point) -> i32 {
        self.values.get(p).copied().unwrap_or(UNREACHABLE)
    }

    /// The neighbour of `from` with the lowest value, if strictly lower than `from`'s.
    /// Ties go to the first direction in clockwise order from north (deterministic).
    pub fn downhill(&self, from: Point, allowed: impl Fn(Point) -> bool) -> Option<Point> {
        let dirs: &[Dir] = if self.diagonal {
            &Dir::ALL
        } else {
            &Dir::CARDINAL
        };
        let here = self.get(from);
        dirs.iter()
            .map(|d| from + d.offset())
            .filter(|p| self.get(*p) < here && allowed(*p))
            .min_by_key(|p| self.get(*p))
    }

    /// Underlying grid.
    pub fn values(&self) -> &Grid<i32> {
        &self.values
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::collections::VecDeque;

    #[test]
    fn distances_and_downhill() {
        let map = Grid::from_ascii("......\n.####.\n......", '#');
        let pass = |p: Point| map.get(p).is_some_and(|w| !w);
        let dm = DijkstraMap::new(6, 3, &[Point::new(0, 0)], pass, false);
        assert_eq!(dm.get(Point::new(5, 2)), 7);
        assert_eq!(dm.get(Point::new(2, 1)), UNREACHABLE);
        let mut p = Point::new(5, 2);
        let mut steps = 0;
        while let Some(n) = dm.downhill(p, |_| true) {
            p = n;
            steps += 1;
        }
        assert_eq!((p, steps), (Point::new(0, 0), 7));
    }

    #[test]
    fn flee_moves_away() {
        let map = Grid::new(20, 1, false);
        let pass = |p: Point| map.in_bounds(p);
        let chase = DijkstraMap::new(20, 1, &[Point::new(5, 0)], pass, false);
        let flee = chase.flee(1.2, pass);
        let next = flee.downhill(Point::new(7, 0), |_| true).unwrap();
        assert_eq!(next, Point::new(8, 0));
    }

    proptest! {
        #[test]
        fn matches_bfs(cells in proptest::collection::vec(proptest::bool::weighted(0.25), 16 * 10),
                       gx in 0..16i32, gy in 0..10i32, diagonal in any::<bool>()) {
            let map = Grid::from_fn(16, 10, |p| cells[(p.y * 16 + p.x) as usize]);
            let goal = Point::new(gx, gy);
            prop_assume!(!map[goal]);
            let pass = |p: Point| map.get(p).is_some_and(|w| !w);
            let dm = DijkstraMap::new(16, 10, &[goal], pass, diagonal);
            let mut dist = Grid::new(16, 10, UNREACHABLE);
            dist[goal] = 0;
            let mut q = VecDeque::from([goal]);
            while let Some(p) = q.pop_front() {
                let ns: Vec<Point> = if diagonal { map.neighbors8(p).collect() } else { map.neighbors4(p).collect() };
                for n in ns {
                    if pass(n) && dist[n] == UNREACHABLE { dist[n] = dist[p] + 1; q.push_back(n); }
                }
            }
            prop_assert_eq!(dm.values(), &dist);
        }
    }
}
