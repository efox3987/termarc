//! Procedural glyphs: box drawing, block elements, shades, Braille and `♥`, drawn by
//! geometry instead of from a font.
//!
//! These glyphs are termarc's graphics (terrain, particles, panels). Font versions are
//! blurry, vary between fonts and leave seams between cells; drawn here they are exact,
//! join seamlessly at any cell size, and take no atlas space.
//!
//! Each pixel is sampled on a 4×4 grid in 1/8-pixel units, so coverage is a count from 0
//! to 16. Every straight edge sits on a whole pixel (crisp), and curves use integer
//! distance tests, so `cells.wgsl`, a line-by-line port of this module, gives exactly the
//! same counts.

/// Box-drawing arms for U+2500–U+257F, generated from the Unicode character names.
/// Bits 0–1 up, 2–3 right, 4–5 down, 6–7 left (0 none, 1 light, 2 heavy, 3 double),
/// 8–10 dash count, 11 rounded arc, 12–13 diagonal (1 ╱, 2 ╲, 3 ╳).
pub const BOX: [u32; 128] = [
    0x0044, 0x0088, 0x0011, 0x0022, 0x0344, 0x0388, 0x0311, 0x0322, 0x0444, 0x0488, 0x0411, 0x0422,
    0x0014, 0x0018, 0x0024, 0x0028, 0x0050, 0x0090, 0x0060, 0x00a0, 0x0005, 0x0009, 0x0006, 0x000a,
    0x0041, 0x0081, 0x0042, 0x0082, 0x0015, 0x0019, 0x0016, 0x0025, 0x0026, 0x001a, 0x0029, 0x002a,
    0x0051, 0x0091, 0x0052, 0x0061, 0x0062, 0x0092, 0x00a1, 0x00a2, 0x0054, 0x0094, 0x0058, 0x0098,
    0x0064, 0x00a4, 0x0068, 0x00a8, 0x0045, 0x0085, 0x0049, 0x0089, 0x0046, 0x0086, 0x004a, 0x008a,
    0x0055, 0x0095, 0x0059, 0x0099, 0x0056, 0x0065, 0x0066, 0x0096, 0x005a, 0x00a5, 0x0069, 0x009a,
    0x00a9, 0x00a6, 0x006a, 0x00aa, 0x0244, 0x0288, 0x0211, 0x0222, 0x00cc, 0x0033, 0x001c, 0x0034,
    0x003c, 0x00d0, 0x0070, 0x00f0, 0x000d, 0x0007, 0x000f, 0x00c1, 0x0043, 0x00c3, 0x001d, 0x0037,
    0x003f, 0x00d1, 0x0073, 0x00f3, 0x00dc, 0x0074, 0x00fc, 0x00cd, 0x0047, 0x00cf, 0x00dd, 0x0077,
    0x00ff, 0x0814, 0x0850, 0x0841, 0x0805, 0x1000, 0x2000, 0x3000, 0x0040, 0x0001, 0x0004, 0x0010,
    0x0080, 0x0002, 0x0008, 0x0020, 0x0048, 0x0021, 0x0084, 0x0012,
];

/// Whether `c` is drawn procedurally.
pub fn is_procedural(c: char) -> bool {
    matches!(c as u32, 0x2500..=0x259f | 0x2800..=0x28ff | 0x2665)
}

/// Integer square root (exact, for the values used here).
fn isqrt(v: i32) -> i32 {
    let mut r = (v as f32).sqrt() as i32;
    while r * r > v {
        r -= 1;
    }
    while (r + 1) * (r + 1) <= v {
        r += 1;
    }
    r
}

/// Cell geometry in 1/8-pixel units.
struct Geom {
    w: i32,
    h: i32,
    w8: i32,
    h8: i32,
    /// Light line thickness in whole pixels.
    t1: i32,
}

impl Geom {
    /// `round(len * k / 8)` pixels, in 1/8 units: the k-eighths boundary along an axis.
    fn eighth(len: i32, k: i32) -> i32 {
        8 * ((len * k + 4) / 8)
    }
    fn px(&self, k: i32) -> i32 {
        Geom::eighth(self.w, k)
    }
    fn py(&self, k: i32) -> i32 {
        Geom::eighth(self.h, k)
    }
    fn thick(&self, weight: u32) -> i32 {
        self.t1 * weight as i32
    }
    /// The band a line of `weight` occupies across an axis `len` pixels long: [start, end).
    fn band(&self, len: i32, weight: u32) -> (i32, i32) {
        let t = self.thick(weight);
        let s = (len - t) / 2;
        (8 * s, 8 * (s + t))
    }
}

fn arm(e: u32, shift: u32) -> u32 {
    (e >> shift) & 3
}

fn inside(v: i32, (a, b): (i32, i32)) -> bool {
    v >= a && v < b
}

fn blocks(cp: u32, g: &Geom, x: i32, y: i32) -> bool {
    match cp {
        0x2580 => y < g.py(4),
        0x2581..=0x2587 => y >= g.py(8 - (cp - 0x2580) as i32),
        0x2588 => true,
        0x2589..=0x258f => x < g.px((0x2590 - cp) as i32),
        0x2590 => x >= g.px(4),
        0x2594 => y < g.py(1),
        0x2595 => x >= g.px(7),
        0x2596..=0x259f => {
            // quadrants: bit 0 upper-left, 1 upper-right, 2 lower-left, 3 lower-right
            const Q: [u32; 10] = [4, 8, 1, 13, 9, 7, 11, 2, 6, 14];
            let mask = Q[(cp - 0x2596) as usize];
            let left = x < g.px(4);
            let up = y < g.py(4);
            let bit = match (up, left) {
                (true, true) => 1,
                (true, false) => 2,
                (false, true) => 4,
                (false, false) => 8,
            };
            mask & bit != 0
        }
        _ => false,
    }
}

/// Whether position `along` (1/8 units) of a `len`-pixel line split into `n` dashes is
/// on a dash: each dash ends `gap` whole pixels before its segment does.
fn dashed(along: i32, len: i32, n: i32) -> bool {
    let k = (along * n / (8 * len)).min(n - 1);
    let end = 8 * ((2 * (k + 1) * len + n) / (2 * n));
    let gap = (len / (2 * n)).max(1);
    along < end - 8 * gap
}

fn box_drawing(e: u32, g: &Geom, x: i32, y: i32) -> bool {
    let diag = (e >> 12) & 3;
    if diag != 0 {
        let k = 4 * g.t1 * isqrt(g.w8 * g.w8 + g.h8 * g.h8);
        let a = (x * g.h8 + g.w8 * y - g.w8 * g.h8).abs() <= k; // ╱
        let b = (x * g.h8 - g.w8 * y).abs() <= k; // ╲
        return (diag & 1 != 0 && a) || (diag & 2 != 0 && b);
    }
    let (up, right, down, left) = (arm(e, 0), arm(e, 2), arm(e, 4), arm(e, 6));
    let dash = ((e >> 8) & 7) as i32;
    if dash != 0 {
        if left != 0 {
            return inside(y, g.band(g.h, left)) && dashed(x, g.w, dash);
        }
        return inside(x, g.band(g.w, up)) && dashed(y, g.h, dash);
    }
    if (e >> 11) & 1 != 0 {
        return arc(right != 0, down != 0, g, x, y);
    }
    let hmax = left.max(right);
    let vmax = up.max(down);
    let hext = g.band(g.h, hmax.max(1));
    let vext = g.band(g.w, vmax.max(1));
    let mut hit = false;
    // single and heavy arms: from the edge into the junction
    if (up == 1 || up == 2) && inside(x, g.band(g.w, up)) {
        let end = if hmax == 3 && down == 0 {
            hext.0 + 8 * g.t1
        } else {
            hext.1
        };
        hit |= y < end;
    }
    if (down == 1 || down == 2) && inside(x, g.band(g.w, down)) {
        let start = if hmax == 3 && up == 0 {
            hext.0 + 16 * g.t1
        } else {
            hext.0
        };
        hit |= y >= start;
    }
    if (left == 1 || left == 2) && inside(y, g.band(g.h, left)) {
        let end = if vmax == 3 && right == 0 {
            vext.0 + 8 * g.t1
        } else {
            vext.1
        };
        hit |= x < end;
    }
    if (right == 1 || right == 2) && inside(y, g.band(g.h, right)) {
        let start = if vmax == 3 && left == 0 {
            vext.0 + 16 * g.t1
        } else {
            vext.0
        };
        hit |= x >= start;
    }
    if hit {
        return true;
    }
    // double arms: a 3-line band with its middle line carved out as a channel
    let mut band = false;
    let mut channel = false;
    let t8 = 8 * g.t1;
    if up == 3 {
        let b = g.band(g.w, 3);
        band |= inside(x, b) && y < hext.1;
        let end = match hmax {
            0 => hext.1,
            3 => hext.0 + 2 * t8,
            _ => hext.0,
        };
        channel |= inside(x, (b.0 + t8, b.0 + 2 * t8)) && y < end;
    }
    if down == 3 {
        let b = g.band(g.w, 3);
        band |= inside(x, b) && y >= hext.0;
        let start = match hmax {
            0 => hext.0,
            3 => hext.0 + t8,
            _ => hext.1,
        };
        channel |= inside(x, (b.0 + t8, b.0 + 2 * t8)) && y >= start;
    }
    if left == 3 {
        let b = g.band(g.h, 3);
        band |= inside(y, b) && x < vext.1;
        let end = match vmax {
            0 => vext.1,
            3 => vext.0 + 2 * t8,
            _ => vext.0,
        };
        channel |= inside(y, (b.0 + t8, b.0 + 2 * t8)) && x < end;
    }
    if right == 3 {
        let b = g.band(g.h, 3);
        band |= inside(y, b) && x >= vext.0;
        let start = match vmax {
            0 => vext.0,
            3 => vext.0 + t8,
            _ => vext.1,
        };
        channel |= inside(y, (b.0 + t8, b.0 + 2 * t8)) && x >= start;
    }
    band && !channel
}

/// A rounded corner joining the arms toward `right`/left and `down`/up.
fn arc(right: bool, down: bool, g: &Geom, x: i32, y: i32) -> bool {
    let hb = g.band(g.h, 1);
    let vb = g.band(g.w, 1);
    let cx = (vb.0 + vb.1) / 2;
    let cy = (hb.0 + hb.1) / 2;
    // the arc must finish a pixel before each edge it heads to, so the edge pixels are
    // straight line and meet the neighbouring cell exactly
    let room_x = if right { g.w8 - cx } else { cx };
    let room_y = if down { g.h8 - cy } else { cy };
    let r = (room_x.min(room_y) - 8).max(8);
    let sx = if right { 1 } else { -1 };
    let sy = if down { 1 } else { -1 };
    let (ax, ay) = (cx + sx * r, cy + sy * r);
    let beyond_x = (x - ax) * sx > 0;
    let beyond_y = (y - ay) * sy > 0;
    // past the arc, the straight lines run on to the cell edges
    if beyond_x || beyond_y {
        return (beyond_x && !beyond_y && inside(y, hb))
            || (beyond_y && !beyond_x && inside(x, vb));
    }
    let half = 4 * g.t1;
    let (dx, dy) = (x - ax, y - ay);
    let d2 = dx * dx + dy * dy;
    let lo = (r - half).max(0);
    d2 >= lo * lo && d2 <= (r + half) * (r + half)
}

fn braille(bits: u32, g: &Geom, x: i32, y: i32) -> bool {
    let col = i32::from(x >= g.px(4));
    let row = if y < g.py(2) {
        0
    } else if y < g.py(4) {
        1
    } else if y < g.py(6) {
        2
    } else {
        3
    };
    let bit = if row < 3 { col * 3 + row } else { 6 + col };
    if bits & (1 << bit) == 0 {
        return false;
    }
    let cx = g.w8 * (2 * col + 1) / 4;
    let cy = g.h8 * (2 * row + 1) / 8;
    let r = (g.w8 * 9 / 50).max(4);
    let (dx, dy) = (x - cx, y - cy);
    dx * dx + dy * dy <= r * r
}

fn heart(g: &Geom, x: i32, y: i32) -> bool {
    let s = g.w8.min(g.h8) * 7 / 8;
    let u = x - (g.w8 - s) / 2;
    let v = y - (g.h8 - s) / 2;
    let r = s / 4;
    let cy = s * 8 / 25;
    for cx in [s * 7 / 25, s * 18 / 25] {
        let (dx, dy) = (u - cx, v - cy);
        if dx * dx + dy * dy <= r * r {
            return true;
        }
    }
    let top = cy;
    let bottom = s * 92 / 100;
    let halfw = s * 46 / 100;
    v >= top && v <= bottom && (2 * u - s).abs() * (bottom - top) <= 2 * halfw * (bottom - v)
}

/// Whether the sample at (`x`, `y`) (1/8-pixel units within the cell) is inked.
fn hit(cp: u32, g: &Geom, x: i32, y: i32) -> bool {
    match cp {
        0x2500..=0x257f => box_drawing(BOX[(cp - 0x2500) as usize], g, x, y),
        0x2580..=0x259f => blocks(cp, g, x, y),
        0x2800..=0x28ff => braille(cp - 0x2800, g, x, y),
        0x2665 => heart(g, x, y),
        _ => false,
    }
}

/// Coverage of pixel (`lx`, `ly`) of a `w`×`h` cell showing `cp`, as a count of 16.
pub fn coverage(cp: u32, w: u32, h: u32, lx: u32, ly: u32) -> u32 {
    match cp {
        0x2591 => return 4,
        0x2592 => return 8,
        0x2593 => return 12,
        _ => {}
    }
    let (w, h) = (w as i32, h as i32);
    let g = Geom {
        w,
        h,
        w8: 8 * w,
        h8: 8 * h,
        t1: ((w.min(h) + 4) / 8).max(1),
    };
    let mut n = 0;
    for sy in 0..4 {
        for sx in 0..4 {
            let x = lx as i32 * 8 + 2 * sx + 1;
            let y = ly as i32 * 8 + 2 * sy + 1;
            if hit(cp, &g, x, y) {
                n += 1;
            }
        }
    }
    n
}
