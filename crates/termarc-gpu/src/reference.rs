//! The CPU reference renderer: the same image the GPU passes draw, computed on the CPU.
//!
//! Every GPU feature is tested against this module. It mirrors the shaders' maths exactly
//! (pixel centres at +0.5, colours mixed in linear space, sRGB-encoded output); only
//! floating-point rounding can differ, which the comparison tolerance absorbs.

use termarc_render::CellBuffer;

use crate::atlas::{self, GLYPH_ATLAS, GLYPH_COLOUR, GLYPH_PROCEDURAL, Glyphs};
use crate::cells::{
    self, CellGpu, FLAG_DIM, FLAG_REVERSE, FLAG_UNDERLINE, FLAG_WIDE_RIGHT, Layout, TEXT_CONTRAST,
};
use crate::device::srgb_to_linear;
use crate::procedural;

/// The linear→sRGB transfer function, per channel (0..=1).
pub fn linear_to_srgb(c: f32) -> f32 {
    let c = c.clamp(0.0, 1.0);
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

/// 0xRRGGBB (sRGB) to linear RGB.
pub fn unpack(rgb: u32) -> [f32; 3] {
    let ch = |s: u32| srgb_to_linear(((rgb >> s) & 255) as f32 / 255.0);
    [ch(16), ch(8), ch(0)]
}

/// Linear RGB to an sRGB byte pixel.
pub fn encode([r, g, b]: [f32; 3]) -> [u8; 4] {
    let q = |c: f32| (linear_to_srgb(c) * 255.0).round() as u8;
    [q(r), q(g), q(b), 255]
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

fn underline(cell: &CellGpu, cell_size: (f32, f32), local: (f32, f32)) -> f32 {
    if cell.flags & FLAG_UNDERLINE != 0 {
        let thick = (cell_size.1 / 16.0).floor().max(1.0);
        if local.1 >= cell_size.1 - thick * 2.0 && local.1 < cell_size.1 - thick {
            return 1.0;
        }
    }
    0.0
}

/// One cell's colour at `local` (pixel centre within the cell), in linear RGB, exactly as
/// `cells.wgsl` computes it.
pub fn shade(
    cell: &CellGpu,
    glyphs: &Glyphs,
    cell_size: (f32, f32),
    local: (f32, f32),
) -> [f32; 3] {
    let mut fg = unpack(cell.fg);
    let mut bg = unpack(cell.bg);
    if cell.flags & FLAG_REVERSE != 0 {
        std::mem::swap(&mut fg, &mut bg);
    }
    if cell.flags & FLAG_DIM != 0 {
        fg = mix(bg, fg, 0.6);
    }
    let mut col = bg;
    if cell.glyph & GLYPH_PROCEDURAL != 0 {
        let n = procedural::coverage(
            cell.glyph & 0x1f_ffff,
            cell_size.0 as u32,
            cell_size.1 as u32,
            local.0 as u32,
            local.1 as u32,
        );
        col = mix(bg, fg, n as f32 / 16.0);
    } else if cell.glyph & GLYPH_ATLAS != 0 {
        let (sx, sy) = atlas::slot(cell.glyph);
        let mut tx = sx + local.0.floor() as u32;
        let ty = sy + local.1.floor() as u32;
        if cell.flags & FLAG_WIDE_RIGHT != 0 {
            tx += cell_size.0 as u32;
        }
        if cell.glyph & GLYPH_COLOUR != 0 {
            let t = glyphs.colour.pixel(tx, ty);
            let ink = [0, 1, 2].map(|i| srgb_to_linear(f32::from(t[i]) / 255.0));
            col = mix(bg, ink, f32::from(t[3]) / 255.0);
        } else {
            let a = f32::from(glyphs.mask.pixel(tx, ty)[0]) / 255.0;
            col = mix(bg, fg, 1.0 - (1.0 - a).powf(TEXT_CONTRAST));
        }
    }
    mix(col, fg, underline(cell, cell_size, local))
}

/// Render `buf` with `layout`, returning tightly packed sRGB RGBA8 rows. Glyphs come from
/// (and are added to) `glyphs`: pass the GPU pass's cache to compare against it.
pub fn render(buf: &CellBuffer, layout: Layout, glyphs: &mut Glyphs) -> Vec<u8> {
    let size = buf.size();
    let mut packed = Vec::with_capacity(size.area());
    for y in 0..size.h {
        cells::pack_row(buf.row(y), glyphs, &mut packed);
    }
    let (tw, th) = layout.target;
    let cell = (layout.cell.0 as f32, layout.cell.1 as f32);
    let grid = (f32::from(size.w) * cell.0, f32::from(size.h) * cell.1);
    let margin = encode(unpack(cells::resolve(
        termarc_core::Color::Reset,
        cells::DEFAULT_BG,
    )));
    let mut out = Vec::with_capacity((tw * th * 4) as usize);
    for py in 0..th {
        for px in 0..tw {
            let p = (
                px as f32 + 0.5 - layout.origin.0 as f32,
                py as f32 + 0.5 - layout.origin.1 as f32,
            );
            if p.0 < 0.0 || p.1 < 0.0 || p.0 >= grid.0 || p.1 >= grid.1 {
                out.extend_from_slice(&margin);
                continue;
            }
            let cx = (p.0 / cell.0).floor() as usize;
            let cy = (p.1 / cell.1).floor() as usize;
            let c = &packed[cy * usize::from(size.w) + cx];
            let local = (p.0 - cx as f32 * cell.0, p.1 - cy as f32 * cell.1);
            out.extend_from_slice(&encode(shade(c, glyphs, cell, local)));
        }
    }
    out
}

/// How two images differ: the largest channel difference, and how many pixels exceed `tol`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Diff {
    /// Largest per-channel difference.
    pub max: u8,
    /// Pixels with any channel differing by more than the tolerance.
    pub over: usize,
    /// Pixels compared.
    pub pixels: usize,
}

impl Diff {
    /// Whether the images match the project's tolerance: at most `tol` per channel, except on
    /// at most `frac` of the pixels (edges where rasterisation rounding can differ).
    pub fn within(&self, frac: f64) -> bool {
        self.over as f64 <= self.pixels as f64 * frac
    }
}

/// Compare two RGBA8 images of the same size.
pub fn compare(a: &[u8], b: &[u8], tol: u8) -> Diff {
    assert_eq!(a.len(), b.len(), "images differ in size");
    let mut d = Diff {
        pixels: a.len() / 4,
        ..Default::default()
    };
    for (pa, pb) in a.chunks(4).zip(b.chunks(4)) {
        let m = pa
            .iter()
            .zip(pb)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0);
        d.max = d.max.max(m);
        if m > tol {
            d.over += 1;
        }
    }
    d
}
