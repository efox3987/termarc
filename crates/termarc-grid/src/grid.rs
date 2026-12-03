use std::ops::{Index, IndexMut};
use termarc_core::{Point, Rect, Size};

/// A fixed-size, row-major 2D array addressed by [`Point`].
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Grid<T> {
    w: i32,
    h: i32,
    cells: Vec<T>,
}

impl<T: Clone> Grid<T> {
    /// A `w`×`h` grid filled with `fill`.
    pub fn new(w: i32, h: i32, fill: T) -> Self {
        let (w, h) = (w.max(0), h.max(0));
        Grid {
            w,
            h,
            cells: vec![fill; (w as usize) * (h as usize)],
        }
    }

    /// Fill a rect (clipped to the grid).
    pub fn fill_rect(&mut self, r: Rect, v: T) {
        for p in r.intersect(&self.rect()).points() {
            self[p] = v.clone();
        }
    }

    /// Fill everything.
    pub fn fill(&mut self, v: T) {
        self.cells.fill(v);
    }
}

impl<T> Grid<T> {
    /// A grid built from `f(point)`.
    pub fn from_fn(w: i32, h: i32, mut f: impl FnMut(Point) -> T) -> Self {
        let (w, h) = (w.max(0), h.max(0));
        let cells = Rect::new(0, 0, w, h).points().map(&mut f).collect();
        Grid { w, h, cells }
    }

    /// Width.
    pub fn width(&self) -> i32 {
        self.w
    }
    /// Height.
    pub fn height(&self) -> i32 {
        self.h
    }
    /// Size (saturating to `u16`).
    pub fn size(&self) -> Size {
        Size::new(self.w.clamp(0, 65535) as u16, self.h.clamp(0, 65535) as u16)
    }
    /// The rect `(0, 0, w, h)`.
    pub fn rect(&self) -> Rect {
        Rect::new(0, 0, self.w, self.h)
    }
    /// Whether `p` is inside.
    pub fn in_bounds(&self, p: Point) -> bool {
        p.x >= 0 && p.y >= 0 && p.x < self.w && p.y < self.h
    }
    fn idx(&self, p: Point) -> Option<usize> {
        self.in_bounds(p)
            .then(|| p.y as usize * self.w as usize + p.x as usize)
    }
    /// Shared access.
    pub fn get(&self, p: Point) -> Option<&T> {
        self.idx(p).map(|i| &self.cells[i])
    }
    /// Exclusive access.
    pub fn get_mut(&mut self, p: Point) -> Option<&mut T> {
        self.idx(p).map(|i| &mut self.cells[i])
    }
    /// Set `p` (ignored when out of bounds). Returns whether it was in bounds.
    pub fn set(&mut self, p: Point, v: T) -> bool {
        match self.get_mut(p) {
            Some(c) => {
                *c = v;
                true
            }
            None => false,
        }
    }
    /// Iterate `(point, &value)` row by row.
    pub fn iter(&self) -> impl Iterator<Item = (Point, &T)> {
        let w = self.w.max(1);
        self.cells
            .iter()
            .enumerate()
            .map(move |(i, v)| (Point::new(i as i32 % w, i as i32 / w), v))
    }
    /// All points, row by row.
    pub fn points(&self) -> impl Iterator<Item = Point> + use<T> {
        self.rect().points()
    }
    /// In-bounds orthogonal neighbours.
    pub fn neighbors4(&self, p: Point) -> impl Iterator<Item = Point> + '_ {
        p.neighbors4().into_iter().filter(|q| self.in_bounds(*q))
    }
    /// In-bounds neighbours including diagonals.
    pub fn neighbors8(&self, p: Point) -> impl Iterator<Item = Point> + '_ {
        p.neighbors8().into_iter().filter(|q| self.in_bounds(*q))
    }
    /// Transform every cell.
    pub fn map<U>(&self, mut f: impl FnMut(Point, &T) -> U) -> Grid<U> {
        Grid {
            w: self.w,
            h: self.h,
            cells: self.iter().map(|(p, v)| f(p, v)).collect(),
        }
    }
    /// Raw cells, row-major.
    pub fn cells(&self) -> &[T] {
        &self.cells
    }
    /// Count cells matching a predicate.
    pub fn count(&self, mut f: impl FnMut(&T) -> bool) -> usize {
        self.cells.iter().filter(|c| f(c)).count()
    }
}

impl<T> Index<Point> for Grid<T> {
    type Output = T;
    #[track_caller]
    fn index(&self, p: Point) -> &T {
        let i = self
            .idx(p)
            .unwrap_or_else(|| panic!("{p:?} out of bounds {}x{}", self.w, self.h));
        &self.cells[i]
    }
}

impl<T> IndexMut<Point> for Grid<T> {
    #[track_caller]
    fn index_mut(&mut self, p: Point) -> &mut T {
        let (w, h) = (self.w, self.h);
        let i = self
            .idx(p)
            .unwrap_or_else(|| panic!("{p:?} out of bounds {w}x{h}"));
        &mut self.cells[i]
    }
}

impl Grid<bool> {
    /// Render as `#` (true) / `.` (false) lines — handy in tests.
    pub fn to_ascii(&self, t: char, f: char) -> String {
        let mut s = String::new();
        for y in 0..self.h {
            if y > 0 {
                s.push('\n');
            }
            for x in 0..self.w {
                s.push(if self[Point::new(x, y)] { t } else { f });
            }
        }
        s
    }

    /// Parse from lines where `t` is true and anything else false.
    pub fn from_ascii(s: &str, t: char) -> Self {
        let lines: Vec<&str> = s.lines().collect();
        let h = lines.len() as i32;
        let w = lines.iter().map(|l| l.chars().count()).max().unwrap_or(0) as i32;
        Grid::from_fn(w, h, |p| {
            lines[p.y as usize].chars().nth(p.x as usize) == Some(t)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn basics() {
        let mut g = Grid::new(4, 3, 0);
        assert_eq!(g.rect(), Rect::new(0, 0, 4, 3));
        assert!(g.set(Point::new(3, 2), 7));
        assert!(!g.set(Point::new(4, 2), 7));
        assert_eq!(g[Point::new(3, 2)], 7);
        assert_eq!(g.get(Point::new(-1, 0)), None);
        g.fill_rect(Rect::new(-5, -5, 7, 7), 1);
        assert_eq!(g.count(|v| *v == 1), 4);
        assert_eq!(g.neighbors4(Point::ZERO).count(), 2);
        assert_eq!(g.neighbors8(Point::new(1, 1)).count(), 8);
        let doubled = g.map(|_, v| v * 2);
        assert_eq!(doubled[Point::new(3, 2)], 14);
        let pts: Vec<Point> = g.iter().map(|(p, _)| p).collect();
        assert_eq!(pts, g.points().collect::<Vec<_>>());
    }

    #[test]
    fn ascii_roundtrip() {
        let s = "#..#\n.##.";
        let g = Grid::from_ascii(s, '#');
        assert_eq!(g.to_ascii('#', '.'), s);
    }

    #[test]
    #[should_panic(expected = "out of bounds")]
    fn index_oob_panics() {
        let g = Grid::new(2, 2, 0);
        let _ = g[Point::new(2, 0)];
    }
}
