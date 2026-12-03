//! A* pathfinding on grids.

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};
use termarc_core::{Dir, Point};

/// Find a cheapest path from `start` to `goal`.
///
/// * `cost(p)` — cost of *entering* `p` (`None` = impassable). Costs must be ≥ 1.
///   The goal is always enterable if `cost` allows it; to path *next to* a blocked goal
///   (e.g. a monster), make `cost` return `Some(_)` for the goal.
/// * `diagonal` — allow 8-way movement (diagonal steps cost the same as orthogonal ones,
///   as in most roguelikes).
/// * `max_nodes` — stop exploring after this many expansions (bounds worst-case time).
///
/// Returns the path *excluding* `start` and *including* `goal`; an empty path if
/// `start == goal`; `None` if unreachable.
pub fn astar(
    start: Point,
    goal: Point,
    cost: impl Fn(Point) -> Option<u32>,
    diagonal: bool,
    max_nodes: usize,
) -> Option<Vec<Point>> {
    if start == goal {
        return Some(Vec::new());
    }
    let h = |p: Point| -> u64 {
        if diagonal {
            p.chebyshev(goal) as u64
        } else {
            p.manhattan(goal) as u64
        }
    };
    let dirs: &[Dir] = if diagonal { &Dir::ALL } else { &Dir::CARDINAL };
    let mut open: BinaryHeap<Reverse<(u64, u64, u64, Point)>> = BinaryHeap::new();
    let mut g: HashMap<Point, u64> = HashMap::new();
    let mut came: HashMap<Point, Point> = HashMap::new();
    let mut seq = 0u64;
    g.insert(start, 0);
    open.push(Reverse((h(start), h(start), seq, start)));
    let mut expanded = 0;
    while let Some(Reverse((_, _, _, cur))) = open.pop() {
        if cur == goal {
            let mut path = vec![cur];
            let mut p = cur;
            while let Some(&prev) = came.get(&p) {
                if prev == start {
                    break;
                }
                path.push(prev);
                p = prev;
            }
            path.reverse();
            return Some(path);
        }
        expanded += 1;
        if expanded > max_nodes {
            return None;
        }
        let gc = g[&cur];
        for d in dirs {
            let n = cur + d.offset();
            let Some(c) = cost(n) else { continue };
            let ng = gc + u64::from(c.max(1));
            if g.get(&n).is_none_or(|&old| ng < old) {
                g.insert(n, ng);
                came.insert(n, cur);
                seq += 1;
                let hn = h(n);
                open.push(Reverse((ng + hn, hn, seq, n)));
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Grid;
    use proptest::prelude::*;
    use std::collections::VecDeque;

    fn passable(map: &Grid<bool>) -> impl Fn(Point) -> Option<u32> + '_ {
        |p| map.get(p).and_then(|wall| (!wall).then_some(1))
    }

    fn bfs(map: &Grid<bool>, a: Point, b: Point, diagonal: bool) -> Option<usize> {
        let mut dist = Grid::new(map.width(), map.height(), usize::MAX);
        let mut q = VecDeque::from([a]);
        dist[a] = 0;
        while let Some(p) = q.pop_front() {
            if p == b {
                return Some(dist[p]);
            }
            let ns: Vec<Point> = if diagonal {
                map.neighbors8(p).collect()
            } else {
                map.neighbors4(p).collect()
            };
            for n in ns {
                if !map[n] && dist[n] == usize::MAX {
                    dist[n] = dist[p] + 1;
                    q.push_back(n);
                }
            }
        }
        None
    }

    #[test]
    fn simple_paths() {
        let map = Grid::from_ascii(".....\n.###.\n.....", '#');
        let p = astar(
            Point::new(0, 1),
            Point::new(4, 1),
            passable(&map),
            false,
            1000,
        )
        .unwrap();
        assert_eq!(p.len(), 6);
        assert_eq!(*p.last().unwrap(), Point::new(4, 1));
        let p = astar(
            Point::new(0, 1),
            Point::new(4, 1),
            passable(&map),
            true,
            1000,
        )
        .unwrap();
        assert_eq!(p.len(), 4);
        assert_eq!(
            astar(Point::ZERO, Point::ZERO, passable(&map), true, 10),
            Some(vec![])
        );
        let walled = Grid::from_ascii("..#..", '#');
        assert_eq!(
            astar(Point::ZERO, Point::new(4, 0), passable(&walled), true, 1000),
            None
        );
    }

    #[test]
    fn weighted_costs_are_respected() {
        // a "swamp" column costs 10; going around is cheaper
        let cost = |p: Point| -> Option<u32> {
            if !(0..5).contains(&p.x) || !(0..5).contains(&p.y) {
                None
            } else if p.x == 2 && p.y < 4 {
                Some(10)
            } else {
                Some(1)
            }
        };
        let path = astar(Point::new(0, 0), Point::new(4, 0), cost, false, 1000).unwrap();
        assert!(!path.iter().any(|p| p.x == 2 && p.y < 4), "{path:?}");
    }

    #[test]
    fn node_budget() {
        let map = Grid::new(100, 100, false);
        assert!(astar(Point::ZERO, Point::new(99, 99), passable(&map), false, 10).is_none());
    }

    fn arb_map() -> impl Strategy<Value = Grid<bool>> {
        proptest::collection::vec(proptest::bool::weighted(0.3), 20 * 12)
            .prop_map(|c| Grid::from_fn(20, 12, |p| c[(p.y * 20 + p.x) as usize]))
    }

    proptest! {
        #[test]
        fn optimal_and_valid(map in arb_map(), ax in 0..20i32, ay in 0..12i32, bx in 0..20i32, by in 0..12i32, diagonal in any::<bool>()) {
            let (a, b) = (Point::new(ax, ay), Point::new(bx, by));
            prop_assume!(!map[a] && !map[b]);
            let got = astar(a, b, passable(&map), diagonal, 100_000);
            let want = bfs(&map, a, b, diagonal);
            prop_assert_eq!(got.as_ref().map(Vec::len), want);
            if let Some(path) = got {
                let mut prev = a;
                for p in &path {
                    prop_assert!(!map[*p], "path crosses wall at {:?}", p);
                    let step = *p - prev;
                    prop_assert!(Dir::from_offset(step).is_some(), "non-adjacent step {:?}", step);
                    if !diagonal { prop_assert!(step.x == 0 || step.y == 0); }
                    prev = *p;
                }
            }
        }
    }
}
