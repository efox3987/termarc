//! Sub-cell canvases for smooth motion on a character grid.
//!
//! * [`BrailleCanvas`]: 2×4 dots per cell using Unicode Braille patterns (U+2800–U+28FF).
//!   Highest resolution; one foreground color per cell.
//! * [`HalfBlockCanvas`]: 1×2 pixels per cell using `▀`/`▄`/`█`. Lower resolution, but each
//!   pixel has its own color — better for colorful smoke, fire and fields.
//!
//! Both are plain off-screen buffers: draw into them with pixel coordinates, then
//! [`draw`](BrailleCanvas::draw) them onto a layer at a cell position. Empty cells are skipped,
//! so canvases are transparent and compose with everything else on the layer stack.

use crate::LayerMut;
use termarc_core::{Color, Glyph, Point, Rect};

/// Braille bit for the dot at (`dx`, `dy`) within a cell (`dx` 0..2, `dy` 0..4).
pub const fn braille_bit(dx: u8, dy: u8) -> u8 {
    match (dx, dy) {
        (0, 0) => 0x01,
        (0, 1) => 0x02,
        (0, 2) => 0x04,
        (1, 0) => 0x08,
        (1, 1) => 0x10,
        (1, 2) => 0x20,
        (0, 3) => 0x40,
        (1, 3) => 0x80,
        _ => 0,
    }
}

/// The Braille character for a dot pattern.
pub fn braille_char(bits: u8) -> char {
    char::from_u32(0x2800 + u32::from(bits)).expect("U+2800..=U+28FF are valid chars")
}

/// The dot pattern of a Braille character, if it is one.
pub fn braille_bits(c: char) -> Option<u8> {
    let v = c as u32;
    (0x2800..=0x28FF).contains(&v).then(|| (v - 0x2800) as u8)
}

/// Visit every point of the line from `a` to `b` (inclusive; Bresenham).
fn line_points(a: Point, b: Point, mut f: impl FnMut(Point)) {
    let (dx, dy) = ((b.x - a.x).abs(), -(b.y - a.y).abs());
    let (sx, sy) = (
        if a.x < b.x { 1 } else { -1 },
        if a.y < b.y { 1 } else { -1 },
    );
    let (mut err, mut p) = (dx + dy, a);
    loop {
        f(p);
        if p == b {
            return;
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
}

/// Visit the outline of a circle (midpoint algorithm), each point once per octant.
fn circle_points(c: Point, r: i32, mut f: impl FnMut(Point)) {
    if r < 0 {
        return;
    }
    let (mut x, mut y, mut d) = (r, 0, 1 - r);
    while x >= y {
        for (px, py) in [
            (x, y),
            (y, x),
            (-y, x),
            (-x, y),
            (-x, -y),
            (-y, -x),
            (y, -x),
            (x, -y),
        ] {
            f(Point::new(c.x + px, c.y + py));
        }
        y += 1;
        if d < 0 {
            d += 2 * y + 1;
        } else {
            x -= 1;
            d += 2 * (y - x) + 1;
        }
    }
}

/// Points of a filled disc (all points with `dx²+dy² <= r²`).
fn disc_points(c: Point, r: i32, mut f: impl FnMut(Point)) {
    if r < 0 {
        return;
    }
    let r2 = i64::from(r) * i64::from(r);
    for dy in -r..=r {
        for dx in -r..=r {
            if i64::from(dx * dx + dy * dy) <= r2 {
                f(Point::new(c.x + dx, c.y + dy));
            }
        }
    }
}

/// A 2×4-dots-per-cell drawing surface.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BrailleCanvas {
    cols: i32,
    rows: i32,
    bits: Vec<u8>,
    colors: Vec<Color>,
}

impl BrailleCanvas {
    /// A canvas covering `cols`×`rows` cells (`2*cols` × `4*rows` dots).
    pub fn new(cols: u16, rows: u16) -> Self {
        let (cols, rows) = (i32::from(cols), i32::from(rows));
        let n = (cols * rows) as usize;
        BrailleCanvas {
            cols,
            rows,
            bits: vec![0; n],
            colors: vec![Color::Reset; n],
        }
    }

    /// Size in cells.
    pub fn cells(&self) -> (i32, i32) {
        (self.cols, self.rows)
    }

    /// Size in dots.
    pub fn dots(&self) -> (i32, i32) {
        (self.cols * 2, self.rows * 4)
    }

    /// Remove every dot.
    pub fn clear(&mut self) {
        self.bits.fill(0);
        self.colors.fill(Color::Reset);
    }

    fn locate(&self, p: Point) -> Option<(usize, u8)> {
        let (w, h) = self.dots();
        if p.x < 0 || p.y < 0 || p.x >= w || p.y >= h {
            return None;
        }
        let cell = (p.y / 4 * self.cols + p.x / 2) as usize;
        Some((cell, braille_bit((p.x % 2) as u8, (p.y % 4) as u8)))
    }

    /// Light the dot at `p` (dot coordinates). The cell takes `color` (last writer wins).
    /// Out-of-range points are ignored.
    pub fn set(&mut self, p: Point, color: Color) {
        if let Some((i, bit)) = self.locate(p) {
            self.bits[i] |= bit;
            self.colors[i] = color;
        }
    }

    /// Turn the dot at `p` off.
    pub fn unset(&mut self, p: Point) {
        if let Some((i, bit)) = self.locate(p) {
            self.bits[i] &= !bit;
        }
    }

    /// Whether the dot at `p` is lit.
    pub fn get(&self, p: Point) -> bool {
        self.locate(p)
            .is_some_and(|(i, bit)| self.bits[i] & bit != 0)
    }

    /// Light the dot containing a fractional position (for physics coordinates in dots).
    pub fn plot(&mut self, x: f32, y: f32, color: Color) {
        if x.is_finite() && y.is_finite() {
            self.set(Point::new(x.floor() as i32, y.floor() as i32), color);
        }
    }

    /// A line between two dots (inclusive, no gaps).
    pub fn line(&mut self, a: Point, b: Point, color: Color) {
        line_points(a, b, |p| self.set(p, color));
    }

    /// A circle outline.
    pub fn circle(&mut self, center: Point, r: i32, color: Color) {
        circle_points(center, r, |p| self.set(p, color));
    }

    /// A filled disc.
    pub fn fill_circle(&mut self, center: Point, r: i32, color: Color) {
        disc_points(center, r, |p| self.set(p, color));
    }

    /// A filled rectangle (dot coordinates).
    pub fn fill_rect(&mut self, r: Rect, color: Color) {
        let (w, h) = self.dots();
        for p in r.intersect(&Rect::new(0, 0, w, h)).points() {
            self.set(p, color);
        }
    }

    /// The glyph for a cell, or `None` if it has no dots.
    pub fn cell_glyph(&self, col: i32, row: i32) -> Option<Glyph> {
        if col < 0 || row < 0 || col >= self.cols || row >= self.rows {
            return None;
        }
        let i = (row * self.cols + col) as usize;
        (self.bits[i] != 0).then(|| Glyph::new(braille_char(self.bits[i])).fg(self.colors[i]))
    }

    /// Draw every non-empty cell onto `layer` with the canvas's top-left at `origin` (cells).
    pub fn draw(&self, layer: &mut LayerMut<'_>, origin: Point) {
        for row in 0..self.rows {
            for col in 0..self.cols {
                if let Some(g) = self.cell_glyph(col, row) {
                    layer.glyph(Point::new(origin.x + col, origin.y + row), g);
                }
            }
        }
    }
}

/// A 1×2-pixels-per-cell surface where every pixel has its own color.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HalfBlockCanvas {
    cols: i32,
    rows: i32,
    px: Vec<Option<Color>>,
}

impl HalfBlockCanvas {
    /// A canvas covering `cols`×`rows` cells (`cols` × `2*rows` pixels).
    pub fn new(cols: u16, rows: u16) -> Self {
        let (cols, rows) = (i32::from(cols), i32::from(rows));
        HalfBlockCanvas {
            cols,
            rows,
            px: vec![None; (cols * rows * 2) as usize],
        }
    }

    /// Size in pixels.
    pub fn pixels(&self) -> (i32, i32) {
        (self.cols, self.rows * 2)
    }

    /// Remove every pixel.
    pub fn clear(&mut self) {
        self.px.fill(None);
    }

    fn idx(&self, p: Point) -> Option<usize> {
        let (w, h) = self.pixels();
        (p.x >= 0 && p.y >= 0 && p.x < w && p.y < h).then(|| (p.y * w + p.x) as usize)
    }

    /// Color a pixel. Out-of-range points are ignored.
    pub fn set(&mut self, p: Point, color: Color) {
        if let Some(i) = self.idx(p) {
            self.px[i] = Some(color);
        }
    }

    /// Clear a pixel.
    pub fn unset(&mut self, p: Point) {
        if let Some(i) = self.idx(p) {
            self.px[i] = None;
        }
    }

    /// A pixel's color.
    pub fn get(&self, p: Point) -> Option<Color> {
        self.idx(p).and_then(|i| self.px[i])
    }

    /// Color the pixel containing a fractional position.
    pub fn plot(&mut self, x: f32, y: f32, color: Color) {
        if x.is_finite() && y.is_finite() {
            self.set(Point::new(x.floor() as i32, y.floor() as i32), color);
        }
    }

    /// A line between two pixels.
    pub fn line(&mut self, a: Point, b: Point, color: Color) {
        line_points(a, b, |p| self.set(p, color));
    }

    /// A filled disc.
    pub fn fill_circle(&mut self, center: Point, r: i32, color: Color) {
        disc_points(center, r, |p| self.set(p, color));
    }

    /// The glyph for a cell, or `None` if both pixels are empty.
    pub fn cell_glyph(&self, col: i32, row: i32) -> Option<Glyph> {
        if col < 0 || row < 0 || col >= self.cols || row >= self.rows {
            return None;
        }
        let top = self.get(Point::new(col, row * 2));
        let bottom = self.get(Point::new(col, row * 2 + 1));
        match (top, bottom) {
            (None, None) => None,
            (Some(t), None) => Some(Glyph::new('▀').fg(t)),
            (None, Some(b)) => Some(Glyph::new('▄').fg(b)),
            (Some(t), Some(b)) if t == b => Some(Glyph::new('█').fg(t)),
            (Some(t), Some(b)) => Some(Glyph::new('▀').fg(t).bg(b)),
        }
    }

    /// Draw every non-empty cell onto `layer` at `origin` (cells).
    pub fn draw(&self, layer: &mut LayerMut<'_>, origin: Point) {
        for row in 0..self.rows {
            for col in 0..self.cols {
                if let Some(g) = self.cell_glyph(col, row) {
                    layer.glyph(Point::new(origin.x + col, origin.y + row), g);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CellBuffer, Frame};
    use proptest::prelude::*;
    use std::collections::HashSet;
    use termarc_core::Size;

    fn render_braille(c: &BrailleCanvas) -> String {
        let (w, h) = c.cells();
        let mut f = Frame::new(Size::new(w as u16, h as u16));
        c.draw(&mut f.layer(0), Point::ZERO);
        CellBuffer::rasterize(&f).to_text()
    }

    #[test]
    fn bit_layout_matches_unicode() {
        // Unicode numbers dots 1-8: left column 1,2,3,7 and right column 4,5,6,8.
        let all: u8 = (0..2)
            .flat_map(|x| (0..4).map(move |y| braille_bit(x, y)))
            .fold(0, |a, b| a | b);
        assert_eq!(all, 0xFF);
        assert_eq!(braille_char(braille_bit(0, 0)), '⠁');
        assert_eq!(braille_char(braille_bit(1, 3)), '⢀');
        assert_eq!(braille_char(braille_bit(0, 3)), '⡀');
        assert_eq!(braille_char(0xFF), '⣿');
        assert_eq!(braille_bits('⣿'), Some(0xFF));
        assert_eq!(braille_bits('a'), None);
    }

    #[test]
    fn shapes_snapshot() {
        let mut c = BrailleCanvas::new(16, 4);
        c.line(Point::new(0, 0), Point::new(31, 15), Color::GREEN);
        c.circle(Point::new(24, 7), 6, Color::YELLOW);
        c.fill_rect(Rect::new(0, 12, 6, 4), Color::RED);
        insta::assert_snapshot!(render_braille(&c));
    }

    #[test]
    fn empty_cells_are_transparent() {
        let mut f = Frame::new(Size::new(3, 1));
        f.layer(0).text(Point::ZERO, "abc", crate::Style::DEFAULT);
        let mut c = BrailleCanvas::new(3, 1);
        c.set(Point::new(2, 0), Color::RED); // middle cell only
        c.draw(&mut f.layer(1), Point::ZERO);
        assert_eq!(CellBuffer::rasterize(&f).to_text(), "a⠁c");
    }

    #[test]
    fn plot_handles_fractions_and_garbage() {
        let mut c = BrailleCanvas::new(2, 1);
        c.plot(1.9, 3.2, Color::RED);
        assert!(c.get(Point::new(1, 3)));
        c.plot(f32::NAN, 0.0, Color::RED);
        c.plot(-0.5, 0.0, Color::RED);
        c.plot(1e30, 1e30, Color::RED);
        assert_eq!(c.bits.iter().map(|b| b.count_ones()).sum::<u32>(), 1);
        c.unset(Point::new(1, 3));
        assert!(c.cell_glyph(0, 0).is_none());
        c.set(Point::ZERO, Color::RED);
        c.clear();
        assert!(!c.get(Point::ZERO));
    }

    #[test]
    fn half_block_glyph_choice() {
        let mut c = HalfBlockCanvas::new(4, 1);
        c.set(Point::new(0, 0), Color::RED);
        c.set(Point::new(1, 1), Color::BLUE);
        c.set(Point::new(2, 0), Color::GREEN);
        c.set(Point::new(2, 1), Color::GREEN);
        c.set(Point::new(3, 0), Color::RED);
        c.set(Point::new(3, 1), Color::BLUE);
        let g: Vec<Option<Glyph>> = (0..4).map(|x| c.cell_glyph(x, 0)).collect();
        assert_eq!(g[0], Some(Glyph::new('▀').fg(Color::RED)));
        assert_eq!(g[1], Some(Glyph::new('▄').fg(Color::BLUE)));
        assert_eq!(g[2], Some(Glyph::new('█').fg(Color::GREEN)));
        assert_eq!(g[3], Some(Glyph::new('▀').fg(Color::RED).bg(Color::BLUE)));
        assert_eq!(c.cell_glyph(4, 0), None);
    }

    #[test]
    fn half_block_composes_over_layers() {
        let mut f = Frame::new(Size::new(2, 1));
        f.layer(0)
            .fill(Rect::new(0, 0, 2, 1), Glyph::new(' ').bg(Color::DARK_GREY));
        let mut c = HalfBlockCanvas::new(2, 1);
        c.set(Point::new(0, 0), Color::ORANGE);
        c.draw(&mut f.layer(1), Point::ZERO);
        let b = CellBuffer::rasterize(&f);
        let cell = b.get(Point::ZERO).unwrap();
        assert_eq!(
            (cell.ch, cell.fg, cell.bg),
            ('▀', Color::ORANGE, Some(Color::DARK_GREY))
        );
    }

    proptest! {
        /// Setting one dot lights exactly that dot, in the right cell, with the right bit.
        #[test]
        fn single_dot_roundtrip(cols in 1u16..20, rows in 1u16..10, x in -5i32..45, y in -5i32..45) {
            let mut c = BrailleCanvas::new(cols, rows);
            let p = Point::new(x, y);
            c.set(p, Color::RED);
            let (w, h) = c.dots();
            let inside = x >= 0 && y >= 0 && x < w && y < h;
            for q in Rect::new(0, 0, w, h).points() {
                prop_assert_eq!(c.get(q), inside && q == p);
            }
            if inside {
                let g = c.cell_glyph(x / 2, y / 4).unwrap();
                prop_assert_eq!(braille_bits(g.ch), Some(braille_bit((x % 2) as u8, (y % 4) as u8)));
            }
        }

        /// Lines are gap-free (8-connected) and include both endpoints.
        #[test]
        fn lines_are_connected(ax in 0i32..40, ay in 0i32..40, bx in 0i32..40, by in 0i32..40) {
            let mut pts = Vec::new();
            line_points(Point::new(ax, ay), Point::new(bx, by), |p| pts.push(p));
            prop_assert_eq!(pts[0], Point::new(ax, ay));
            prop_assert_eq!(*pts.last().unwrap(), Point::new(bx, by));
            for w in pts.windows(2) {
                prop_assert_eq!(w[0].chebyshev(w[1]), 1);
            }
        }

        /// Circle outlines are symmetric and lie at distance ≈ r; discs have the exact point count.
        #[test]
        fn circles(cx in -10i32..10, cy in -10i32..10, r in 0i32..30) {
            let c = Point::new(cx, cy);
            let mut ring = HashSet::new();
            circle_points(c, r, |p| { ring.insert(p); });
            let mut disc = HashSet::new();
            disc_points(c, r, |p| { disc.insert(p); });
            for p in &ring {
                let d = (p.distance_sq(c) as f64).sqrt();
                prop_assert!((d - f64::from(r)).abs() <= 1.0, "{:?} at {} from r={}", p, d, r);
                let mirror = Point::new(2 * cx - p.x, 2 * cy - p.y);
                prop_assert!(ring.contains(&mirror));
            }
            prop_assert_eq!(disc.len(), disc_points_count(r));
        }
    }

    fn disc_points_count(r: i32) -> usize {
        (-r..=r)
            .flat_map(|y| (-r..=r).map(move |x| (x, y)))
            .filter(|(x, y)| x * x + y * y <= r * r)
            .count()
    }
}
