//! Bresenham lines (projectiles, targeting, line of fire).

use termarc_core::Point;

/// All cells on the line from `a` to `b`, inclusive of both, each step moving to an adjacent
/// (8-way) cell. The line from `b` to `a` visits the same number of cells.
pub fn line(a: Point, b: Point) -> Vec<Point> {
    let dx = (b.x - a.x).abs();
    let dy = -(b.y - a.y).abs();
    let sx = if a.x < b.x { 1 } else { -1 };
    let sy = if a.y < b.y { 1 } else { -1 };
    let mut err = dx + dy;
    let mut p = a;
    let mut out = Vec::with_capacity(dx.max(-dy) as usize + 1);
    loop {
        out.push(p);
        if p == b {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            p.x += sx;
        }
        if e2 <= dx {
            err += dx;
            p.y += sy;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use termarc_core::Dir;

    #[test]
    fn known_lines() {
        assert_eq!(line(Point::ZERO, Point::ZERO), [Point::ZERO]);
        assert_eq!(
            line(Point::new(0, 0), Point::new(3, 1)),
            [
                Point::new(0, 0),
                Point::new(1, 0),
                Point::new(2, 1),
                Point::new(3, 1)
            ]
        );
    }

    proptest! {
        #[test]
        fn properties(ax in -50..50i32, ay in -50..50i32, bx in -50..50i32, by in -50..50i32) {
            let (a, b) = (Point::new(ax, ay), Point::new(bx, by));
            let l = line(a, b);
            prop_assert_eq!(l[0], a);
            prop_assert_eq!(*l.last().unwrap(), b);
            prop_assert_eq!(l.len() as i32, a.chebyshev(b) + 1);
            prop_assert_eq!(line(b, a).len(), l.len());
            for w in l.windows(2) {
                prop_assert!(Dir::from_offset(w[1] - w[0]).is_some());
            }
        }
    }
}
