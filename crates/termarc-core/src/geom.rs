use std::ops::{Add, AddAssign, Mul, Neg, Sub, SubAssign};

/// A position or offset on an integer cell grid. `x` grows right, `y` grows down.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Point {
    /// Column.
    pub x: i32,
    /// Row.
    pub y: i32,
}

impl Point {
    /// The origin `(0, 0)`.
    pub const ZERO: Point = Point { x: 0, y: 0 };

    /// Create a point.
    pub const fn new(x: i32, y: i32) -> Self {
        Point { x, y }
    }

    /// Chebyshev (king-move) distance: diagonal steps cost 1.
    pub fn chebyshev(self, other: Point) -> i32 {
        (self.x - other.x).abs().max((self.y - other.y).abs())
    }

    /// Manhattan distance: only orthogonal steps.
    pub fn manhattan(self, other: Point) -> i32 {
        (self.x - other.x).abs() + (self.y - other.y).abs()
    }

    /// Squared Euclidean distance (exact, no floats).
    pub fn distance_sq(self, other: Point) -> i64 {
        let dx = i64::from(self.x - other.x);
        let dy = i64::from(self.y - other.y);
        dx * dx + dy * dy
    }

    /// The 4 orthogonal neighbours (N, E, S, W).
    pub fn neighbors4(self) -> [Point; 4] {
        Dir::CARDINAL.map(|d| self + d.offset())
    }

    /// The 8 surrounding neighbours.
    pub fn neighbors8(self) -> [Point; 8] {
        Dir::ALL.map(|d| self + d.offset())
    }
}

impl From<(i32, i32)> for Point {
    fn from((x, y): (i32, i32)) -> Self {
        Point { x, y }
    }
}

impl Add for Point {
    type Output = Point;
    fn add(self, o: Point) -> Point {
        Point::new(self.x.wrapping_add(o.x), self.y.wrapping_add(o.y))
    }
}
impl Sub for Point {
    type Output = Point;
    fn sub(self, o: Point) -> Point {
        Point::new(self.x.wrapping_sub(o.x), self.y.wrapping_sub(o.y))
    }
}
impl AddAssign for Point {
    fn add_assign(&mut self, o: Point) {
        *self = *self + o;
    }
}
impl SubAssign for Point {
    fn sub_assign(&mut self, o: Point) {
        *self = *self - o;
    }
}
impl Neg for Point {
    type Output = Point;
    fn neg(self) -> Point {
        Point::new(self.x.wrapping_neg(), self.y.wrapping_neg())
    }
}
impl Mul<i32> for Point {
    type Output = Point;
    fn mul(self, k: i32) -> Point {
        Point::new(self.x.wrapping_mul(k), self.y.wrapping_mul(k))
    }
}

/// A width/height pair in cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Size {
    /// Width in cells.
    pub w: u16,
    /// Height in cells.
    pub h: u16,
}

impl Size {
    /// Create a size.
    pub const fn new(w: u16, h: u16) -> Self {
        Size { w, h }
    }
    /// Number of cells (`w * h`).
    pub fn area(self) -> usize {
        usize::from(self.w) * usize::from(self.h)
    }
    /// The rect at the origin with this size.
    pub fn rect(self) -> Rect {
        Rect::new(0, 0, i32::from(self.w), i32::from(self.h))
    }
}

/// An axis-aligned rectangle of cells. `x..x+w` by `y..y+h` (exclusive end).
///
/// Width and height are never negative; constructors clamp them to zero.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Rect {
    /// Left column.
    pub x: i32,
    /// Top row.
    pub y: i32,
    /// Width (>= 0).
    pub w: i32,
    /// Height (>= 0).
    pub h: i32,
}

impl Rect {
    /// Create a rect; negative sizes are clamped to 0.
    pub fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect {
            x,
            y,
            w: w.max(0),
            h: h.max(0),
        }
    }

    /// Rect spanning two corner points (inclusive of both).
    pub fn from_corners(a: Point, b: Point) -> Self {
        let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
        let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
        Rect::new(x0, y0, x1 - x0 + 1, y1 - y0 + 1)
    }

    /// Top-left corner.
    pub fn origin(&self) -> Point {
        Point::new(self.x, self.y)
    }
    /// Exclusive right edge.
    pub fn right(&self) -> i32 {
        self.x.saturating_add(self.w)
    }
    /// Exclusive bottom edge.
    pub fn bottom(&self) -> i32 {
        self.y.saturating_add(self.h)
    }
    /// Center cell (rounded toward the top-left).
    pub fn center(&self) -> Point {
        Point::new(self.x + self.w / 2, self.y + self.h / 2)
    }
    /// True when the rect has no cells.
    pub fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }
    /// Number of cells.
    pub fn area(&self) -> i64 {
        i64::from(self.w) * i64::from(self.h)
    }

    /// Whether `p` lies inside.
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.y >= self.y && p.x < self.right() && p.y < self.bottom()
    }

    /// Whether `other` lies entirely inside (empty rects are contained everywhere).
    pub fn contains_rect(&self, other: &Rect) -> bool {
        other.is_empty()
            || (other.x >= self.x
                && other.y >= self.y
                && other.right() <= self.right()
                && other.bottom() <= self.bottom())
    }

    /// Overlap of two rects (possibly empty).
    pub fn intersect(&self, o: &Rect) -> Rect {
        let x0 = self.x.max(o.x);
        let y0 = self.y.max(o.y);
        let x1 = self.right().min(o.right());
        let y1 = self.bottom().min(o.bottom());
        if x1 <= x0 || y1 <= y0 {
            Rect::new(x0, y0, 0, 0)
        } else {
            Rect::new(x0, y0, x1 - x0, y1 - y0)
        }
    }

    /// Whether the rects share at least one cell.
    pub fn intersects(&self, o: &Rect) -> bool {
        !self.intersect(o).is_empty()
    }

    /// Shrink by `margin` on every side.
    pub fn inner(&self, margin: i32) -> Rect {
        let m2 = margin.saturating_mul(2);
        Rect::new(
            self.x.saturating_add(margin),
            self.y.saturating_add(margin),
            self.w.saturating_sub(m2),
            self.h.saturating_sub(m2),
        )
    }

    /// Move by an offset.
    pub fn translate(&self, by: Point) -> Rect {
        Rect::new(
            self.x.saturating_add(by.x),
            self.y.saturating_add(by.y),
            self.w,
            self.h,
        )
    }

    /// The single row `i` (relative to the top) as a 1-high rect.
    pub fn row(&self, i: i32) -> Rect {
        Rect::new(
            self.x,
            self.y + i,
            self.w,
            if i >= 0 && i < self.h { 1 } else { 0 },
        )
    }

    /// The top `n` rows.
    pub fn top(&self, n: i32) -> Rect {
        Rect::new(self.x, self.y, self.w, n.clamp(0, self.h))
    }
    /// The bottom `n` rows.
    pub fn bottom_rows(&self, n: i32) -> Rect {
        let n = n.clamp(0, self.h);
        Rect::new(self.x, self.bottom() - n, self.w, n)
    }
    /// The left `n` columns.
    pub fn left(&self, n: i32) -> Rect {
        Rect::new(self.x, self.y, n.clamp(0, self.w), self.h)
    }
    /// The right `n` columns.
    pub fn right_cols(&self, n: i32) -> Rect {
        let n = n.clamp(0, self.w);
        Rect::new(self.right() - n, self.y, n, self.h)
    }

    /// Split into (left `n` columns, remainder).
    pub fn split_left(&self, n: i32) -> (Rect, Rect) {
        let l = self.left(n);
        (l, Rect::new(l.right(), self.y, self.w - l.w, self.h))
    }
    /// Split into (top `n` rows, remainder).
    pub fn split_top(&self, n: i32) -> (Rect, Rect) {
        let t = self.top(n);
        (t, Rect::new(self.x, t.bottom(), self.w, self.h - t.h))
    }

    /// A `w`×`h` rect centered inside this one.
    pub fn centered(&self, w: i32, h: i32) -> Rect {
        let w = w.clamp(0, self.w);
        let h = h.clamp(0, self.h);
        Rect::new(self.x + (self.w - w) / 2, self.y + (self.h - h) / 2, w, h)
    }

    /// Iterate all points row by row.
    pub fn points(&self) -> impl Iterator<Item = Point> + use<> {
        let r = *self;
        (r.y..r.bottom()).flat_map(move |y| (r.x..r.right()).map(move |x| Point::new(x, y)))
    }
}

/// One of the eight compass directions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dir {
    /// Up.
    N,
    /// Up-right.
    NE,
    /// Right.
    E,
    /// Down-right.
    SE,
    /// Down.
    S,
    /// Down-left.
    SW,
    /// Left.
    W,
    /// Up-left.
    NW,
}

impl Dir {
    /// All eight directions, clockwise from north.
    pub const ALL: [Dir; 8] = [
        Dir::N,
        Dir::NE,
        Dir::E,
        Dir::SE,
        Dir::S,
        Dir::SW,
        Dir::W,
        Dir::NW,
    ];
    /// The four orthogonal directions.
    pub const CARDINAL: [Dir; 4] = [Dir::N, Dir::E, Dir::S, Dir::W];

    /// Unit offset for this direction.
    pub const fn offset(self) -> Point {
        match self {
            Dir::N => Point::new(0, -1),
            Dir::NE => Point::new(1, -1),
            Dir::E => Point::new(1, 0),
            Dir::SE => Point::new(1, 1),
            Dir::S => Point::new(0, 1),
            Dir::SW => Point::new(-1, 1),
            Dir::W => Point::new(-1, 0),
            Dir::NW => Point::new(-1, -1),
        }
    }

    /// The opposite direction.
    pub const fn opposite(self) -> Dir {
        match self {
            Dir::N => Dir::S,
            Dir::NE => Dir::SW,
            Dir::E => Dir::W,
            Dir::SE => Dir::NW,
            Dir::S => Dir::N,
            Dir::SW => Dir::NE,
            Dir::W => Dir::E,
            Dir::NW => Dir::SE,
        }
    }

    /// Direction for a unit offset (components in -1..=1, not both zero).
    pub fn from_offset(p: Point) -> Option<Dir> {
        Dir::ALL.into_iter().find(|d| d.offset() == p)
    }

    /// Approximate direction from `from` toward `to` (`None` if equal).
    pub fn toward(from: Point, to: Point) -> Option<Dir> {
        Dir::from_offset(Point::new(
            (to.x - from.x).signum(),
            (to.y - from.y).signum(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn distances() {
        let a = Point::new(1, 2);
        let b = Point::new(4, -2);
        assert_eq!(a.chebyshev(b), 4);
        assert_eq!(a.manhattan(b), 7);
        assert_eq!(a.distance_sq(b), 25);
    }

    #[test]
    fn rect_edges_and_contains() {
        let r = Rect::new(2, 3, 4, 5);
        assert_eq!(r.right(), 6);
        assert_eq!(r.bottom(), 8);
        assert!(r.contains(Point::new(2, 3)));
        assert!(r.contains(Point::new(5, 7)));
        assert!(!r.contains(Point::new(6, 7)));
        assert!(!r.contains(Point::new(5, 8)));
        assert_eq!(r.points().count(), 20);
    }

    #[test]
    fn negative_size_clamped() {
        let r = Rect::new(0, 0, -5, 3);
        assert!(r.is_empty());
        assert_eq!(r.inner(10).w, 0);
    }

    #[test]
    fn splits() {
        let r = Rect::new(0, 0, 10, 6);
        let (l, rest) = r.split_left(3);
        assert_eq!(l, Rect::new(0, 0, 3, 6));
        assert_eq!(rest, Rect::new(3, 0, 7, 6));
        let (t, rest) = r.split_top(10);
        assert_eq!(t, r);
        assert!(rest.is_empty());
        assert_eq!(r.bottom_rows(2), Rect::new(0, 4, 10, 2));
        assert_eq!(r.right_cols(4), Rect::new(6, 0, 4, 6));
        assert_eq!(r.centered(4, 2), Rect::new(3, 2, 4, 2));
        assert_eq!(r.row(7).h, 0);
    }

    #[test]
    fn dirs() {
        for d in Dir::ALL {
            assert_eq!(d.offset() + d.opposite().offset(), Point::ZERO);
            assert_eq!(Dir::from_offset(d.offset()), Some(d));
        }
        assert_eq!(
            Dir::toward(Point::new(0, 0), Point::new(5, -3)),
            Some(Dir::NE)
        );
        assert_eq!(Dir::toward(Point::new(1, 1), Point::new(1, 1)), None);
        assert_eq!(Point::ZERO.neighbors8().len(), 8);
    }

    fn arb_rect() -> impl Strategy<Value = Rect> {
        (-50i32..50, -50i32..50, -5i32..40, -5i32..40)
            .prop_map(|(x, y, w, h)| Rect::new(x, y, w, h))
    }

    proptest! {
        #[test]
        fn intersect_commutative_and_contained(a in arb_rect(), b in arb_rect()) {
            let i = a.intersect(&b);
            let j = b.intersect(&a);
            prop_assert_eq!(i.area(), j.area());
            if !i.is_empty() {
                prop_assert_eq!(i, j);
            }
            prop_assert!(a.contains_rect(&i));
            prop_assert!(b.contains_rect(&i));
            // every point in the intersection is in both
            for p in i.points() {
                prop_assert!(a.contains(p) && b.contains(p));
            }
        }

        #[test]
        fn intersect_matches_pointwise(a in arb_rect(), b in arb_rect()) {
            let i = a.intersect(&b);
            let n = a.points().filter(|p| b.contains(*p)).count() as i64;
            prop_assert_eq!(i.area(), n);
        }

        #[test]
        fn point_add_sub_inverse(ax in any::<i32>(), ay in any::<i32>(), bx in any::<i32>(), by in any::<i32>()) {
            let a = Point::new(ax, ay);
            let b = Point::new(bx, by);
            prop_assert_eq!((a + b) - b, a);
            prop_assert_eq!(a + (-a), Point::ZERO);
        }

        #[test]
        fn split_partitions(r in arb_rect(), n in -5i32..50) {
            let (l, rest) = r.split_left(n);
            prop_assert_eq!(l.area() + rest.area(), r.area());
            let (t, rest) = r.split_top(n);
            prop_assert_eq!(t.area() + rest.area(), r.area());
        }
    }
}
