//! Field of view by **symmetric shadowcasting** (Albert Ford, 2021).
//!
//! Properties: if floor tile B is visible from floor tile A then A is visible from B; there are
//! no gaps or artifacts around pillars; walls bordering visible floor are revealed. All slope
//! math is exact (integer fractions), so results are platform-independent.

use termarc_core::Point;

#[derive(Clone, Copy, Debug)]
struct Frac {
    num: i64,
    den: i64, // > 0
}

impl Frac {
    fn new(num: i64, den: i64) -> Self {
        Frac { num, den }
    }
}

fn floor_div(a: i64, b: i64) -> i64 {
    a.div_euclid(b)
}

/// `round_ties_up(depth * f)` = floor(depth*f + 1/2)
fn round_ties_up(depth: i64, f: Frac) -> i64 {
    floor_div(2 * depth * f.num + f.den, 2 * f.den)
}

/// `round_ties_down(depth * f)` = ceil(depth*f - 1/2)
fn round_ties_down(depth: i64, f: Frac) -> i64 {
    -floor_div(-(2 * depth * f.num - f.den), 2 * f.den)
}

#[derive(Clone, Copy)]
struct Row {
    depth: i64,
    start: Frac,
    end: Frac,
}

impl Row {
    fn cols(&self) -> std::ops::RangeInclusive<i64> {
        round_ties_up(self.depth, self.start)..=round_ties_down(self.depth, self.end)
    }
    fn next(&self) -> Row {
        Row {
            depth: self.depth + 1,
            ..*self
        }
    }
    fn is_symmetric(&self, col: i64) -> bool {
        // start <= col/depth <= end
        col * self.start.den >= self.depth * self.start.num
            && col * self.end.den <= self.depth * self.end.num
    }
}

fn slope(depth: i64, col: i64) -> Frac {
    Frac::new(2 * col - 1, 2 * depth)
}

/// Compute the field of view from `origin`.
///
/// * `radius` — maximum Euclidean distance (tiles with `dx²+dy² <= radius²` can be seen).
/// * `is_opaque(p)` — whether `p` blocks sight. **Return `true` outside the map.**
/// * `visible(p)` — called for every visible tile (possibly more than once).
pub fn fov(
    origin: Point,
    radius: i32,
    is_opaque: impl Fn(Point) -> bool,
    mut visible: impl FnMut(Point),
) {
    visible(origin);
    let r2 = i64::from(radius) * i64::from(radius);
    for quadrant in 0..4 {
        let transform = |depth: i64, col: i64| -> Point {
            let (d, c) = (depth as i32, col as i32);
            match quadrant {
                0 => Point::new(origin.x + c, origin.y - d), // north
                1 => Point::new(origin.x + d, origin.y + c), // east
                2 => Point::new(origin.x + c, origin.y + d), // south
                _ => Point::new(origin.x - d, origin.y + c), // west
            }
        };
        let in_range = |depth: i64, col: i64| depth * depth + col * col <= r2;
        let mut stack = vec![Row {
            depth: 1,
            start: Frac::new(-1, 1),
            end: Frac::new(1, 1),
        }];
        while let Some(mut row) = stack.pop() {
            if row.depth > i64::from(radius) {
                continue;
            }
            let mut prev: Option<bool> = None; // Some(is_wall) of previous tile
            for col in row.cols() {
                let p = transform(row.depth, col);
                let wall = is_opaque(p);
                if (wall || row.is_symmetric(col)) && in_range(row.depth, col) {
                    visible(p);
                }
                if prev == Some(true) && !wall {
                    row.start = slope(row.depth, col);
                }
                if prev == Some(false) && wall {
                    let mut next = row.next();
                    next.end = slope(row.depth, col);
                    stack.push(next);
                }
                prev = Some(wall);
            }
            if prev == Some(false) {
                stack.push(row.next());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Grid;
    use proptest::prelude::*;
    use std::collections::HashSet;

    fn visible_set(map: &Grid<bool>, origin: Point, radius: i32) -> HashSet<Point> {
        let mut s = HashSet::new();
        fov(
            origin,
            radius,
            |p| map.get(p).copied().unwrap_or(true),
            |p| {
                if map.in_bounds(p) {
                    s.insert(p);
                }
            },
        );
        s
    }

    fn render(map: &Grid<bool>, origin: Point, radius: i32) -> String {
        let vis = visible_set(map, origin, radius);
        let mut out = String::new();
        for y in 0..map.height() {
            for x in 0..map.width() {
                let p = Point::new(x, y);
                out.push(if p == origin {
                    '@'
                } else if !vis.contains(&p) {
                    ' '
                } else if map[p] {
                    '#'
                } else {
                    '.'
                });
            }
            out.push('\n');
        }
        out
    }

    #[test]
    fn open_room_sees_everything_in_radius() {
        let map = Grid::from_ascii("#########\n#.......#\n#.......#\n#.......#\n#########", '#');
        let vis = visible_set(&map, Point::new(4, 2), 20);
        assert_eq!(vis.len(), 45, "every tile of a convex room incl. walls");
    }

    #[test]
    fn radius_limits_view() {
        let map = Grid::new(41, 41, false);
        let vis = visible_set(&map, Point::new(20, 20), 5);
        for p in &vis {
            assert!(p.distance_sq(Point::new(20, 20)) <= 25);
        }
        assert!(vis.contains(&Point::new(25, 20)));
        assert!(vis.contains(&Point::new(23, 24)));
        assert!(!vis.contains(&Point::new(24, 24)));
    }

    #[test]
    fn pillars_and_corridor_snapshot() {
        let map = Grid::from_ascii(
            "####################\n\
             #..................#\n\
             #...#.......#......#\n\
             #..................#\n\
             #.......#..........#\n\
             #########.##########\n\
             ........#.#.........\n\
             ........#.#.........",
            '#',
        );
        insta::assert_snapshot!(render(&map, Point::new(9, 3), 30));
    }

    fn arb_map() -> impl Strategy<Value = Grid<bool>> {
        proptest::collection::vec(proptest::bool::weighted(0.3), 15 * 15)
            .prop_map(|cells| Grid::from_fn(15, 15, |p| cells[(p.y * 15 + p.x) as usize]))
    }

    proptest! {
        #[test]
        fn symmetric_between_floor_tiles(map in arb_map(), ax in 0..15i32, ay in 0..15i32, bx in 0..15i32, by in 0..15i32, radius in 1..20i32) {
            let a = Point::new(ax, ay);
            let b = Point::new(bx, by);
            prop_assume!(!map[a] && !map[b]);
            let a_sees_b = visible_set(&map, a, radius).contains(&b);
            let b_sees_a = visible_set(&map, b, radius).contains(&a);
            prop_assert_eq!(a_sees_b, b_sees_a);
        }

        #[test]
        fn origin_visible_and_neighbors_visible(map in arb_map(), ox in 0..15i32, oy in 0..15i32) {
            let o = Point::new(ox, oy);
            let vis = visible_set(&map, o, 10);
            prop_assert!(vis.contains(&o));
            // every adjacent tile (wall or floor) is visible
            for n in map.neighbors8(o) {
                prop_assert!(vis.contains(&n), "neighbor {:?} of {:?} not visible", n, o);
            }
        }

        #[test]
        fn never_sees_through_a_closed_box(ox in 2..13i32, oy in 2..13i32) {
            let mut map = Grid::new(15, 15, false);
            for p in termarc_core::Rect::new(ox - 1, oy - 1, 3, 3).points() {
                if p != Point::new(ox, oy) { map[p] = true; }
            }
            let vis = visible_set(&map, Point::new(ox, oy), 20);
            prop_assert_eq!(vis.len(), 9);
        }
    }
}
