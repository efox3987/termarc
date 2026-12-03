//! Fonts: the bundled JetBrains Mono faces, system fallbacks for missing characters, cell
//! metrics, and rasterising one glyph into a cell-sized box.
//!
//! Glyphs are rasterised with swash (pure Rust, hinted outlines, colour emoji) at the exact
//! physical pixel size, so they are sharp at any HiDPI scale.

use std::collections::HashMap;
use std::sync::Arc;

use swash::scale::image::Content;
use swash::scale::{Render, ScaleContext, Source, StrikeWith};
use swash::zeno::Format;
use swash::{FontRef, GlyphId};

const REGULAR: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Regular.ttf");
const BOLD: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Bold.ttf");
const ITALIC: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-Italic.ttf");
const BOLD_ITALIC: &[u8] = include_bytes!("../assets/fonts/JetBrainsMono-BoldItalic.ttf");

/// Which bundled face a glyph wants.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct FaceStyle {
    /// Bold weight.
    pub bold: bool,
    /// Italic.
    pub italic: bool,
}

impl FaceStyle {
    fn bundled(self) -> &'static [u8] {
        match (self.bold, self.italic) {
            (false, false) => REGULAR,
            (true, false) => BOLD,
            (false, true) => ITALIC,
            (true, true) => BOLD_ITALIC,
        }
    }
}

fn font(data: &[u8], index: u32) -> FontRef<'_> {
    FontRef::from_index(data, index as usize).expect("a valid font")
}

/// The size of one cell and where the baseline sits in it, in physical pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CellMetrics {
    /// Cell width (the font's advance, rounded).
    pub width: u32,
    /// Cell height (ascent + descent + line gap, rounded).
    pub height: u32,
    /// Baseline, measured down from the top of the cell.
    pub baseline: f32,
}

/// Cell metrics of the bundled font at `px` pixels per em.
pub fn cell_metrics(px: f32) -> CellMetrics {
    let f = font(REGULAR, 0);
    let m = f.metrics(&[]).scale(px);
    let advance = f
        .glyph_metrics(&[])
        .scale(px)
        .advance_width(f.charmap().map('M'));
    let width = advance.round().max(1.0) as u32;
    let height = (m.ascent + m.descent + m.leading).round().max(1.0) as u32;
    CellMetrics {
        width,
        height,
        baseline: baseline_in(height, px),
    }
}

/// Where the baseline sits in a box `height` pixels tall: the font's ascent+descent centred.
fn baseline_in(height: u32, px: f32) -> f32 {
    let m = font(REGULAR, 0).metrics(&[]).scale(px);
    ((height as f32 - (m.ascent + m.descent)) / 2.0 + m.ascent).round()
}

/// A rasterised glyph: a box of `w`×`h` pixels, 1 byte (coverage) or 4 (sRGB RGBA) each.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Raster {
    /// Width in pixels.
    pub w: u32,
    /// Height in pixels.
    pub h: u32,
    /// Whether this is a colour glyph (RGBA) rather than coverage.
    pub colour: bool,
    /// The pixels, row-major.
    pub data: Vec<u8>,
}

struct Fallback {
    data: Arc<Vec<u8>>,
    index: u32,
}

/// The bundled faces plus any system fonts found for characters they lack.
pub struct Fonts {
    scale: ScaleContext,
    db: Option<fontdb::Database>,
    fallbacks: Vec<Fallback>,
    /// For characters the bundled faces lack: which fallback has them (None: nothing does).
    found: HashMap<char, Option<usize>>,
    system: bool,
}

impl std::fmt::Debug for Fonts {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Fonts({} fallbacks)", self.fallbacks.len())
    }
}

impl Default for Fonts {
    fn default() -> Self {
        Fonts::new()
    }
}

impl Fonts {
    /// The bundled faces, with system fonts searched for missing characters.
    pub fn new() -> Fonts {
        Fonts {
            scale: ScaleContext::new(),
            db: None,
            fallbacks: Vec::new(),
            found: HashMap::new(),
            system: true,
        }
    }

    /// Only the bundled faces (deterministic on every machine; used by golden tests).
    pub fn bundled_only() -> Fonts {
        Fonts {
            system: false,
            ..Fonts::new()
        }
    }

    /// Which font draws `ch` in `style`: a bundled face, a fallback, or nothing.
    fn locate(&mut self, ch: char, style: FaceStyle) -> Option<(Face, GlyphId)> {
        for s in [style, FaceStyle::default()] {
            let id = font(s.bundled(), 0).charmap().map(ch);
            if id != 0 {
                return Some((Face::Bundled(s), id));
            }
        }
        if !self.system {
            return None;
        }
        let idx = match self.found.get(&ch) {
            Some(i) => *i,
            None => {
                let i = self.search(ch);
                self.found.insert(ch, i);
                i
            }
        }?;
        let fb = &self.fallbacks[idx];
        Some((
            Face::Fallback(fb.data.clone(), fb.index),
            font(&fb.data, fb.index).charmap().map(ch),
        ))
    }

    /// Look through system fonts for one that has `ch` (loading the database on first use).
    fn search(&mut self, ch: char) -> Option<usize> {
        for (i, fb) in self.fallbacks.iter().enumerate() {
            if font(&fb.data, fb.index).charmap().map(ch) != 0 {
                return Some(i);
            }
        }
        let db = self.db.get_or_insert_with(|| {
            let mut db = fontdb::Database::new();
            db.load_system_fonts();
            db
        });
        let ids: Vec<fontdb::ID> = db.faces().map(|f| f.id).collect();
        for id in ids {
            let hit = db.with_face_data(id, |data, index| {
                let f = FontRef::from_index(data, index as usize)?;
                (f.charmap().map(ch) != 0).then(|| (data.to_vec(), index))
            });
            if let Some(Some((data, index))) = hit {
                self.fallbacks.push(Fallback {
                    data: Arc::new(data),
                    index,
                });
                return Some(self.fallbacks.len() - 1);
            }
        }
        None
    }

    /// Whether some font (bundled, or a system fallback) has `ch`.
    pub fn has(&mut self, ch: char) -> bool {
        self.locate(ch, FaceStyle::default()).is_some()
    }

    /// Rasterise `ch` into a `w`×`h` box (one cell, or two for wide characters) at `px`
    /// pixels per em, sitting on the font's baseline and clipped to the box. Characters no
    /// font has get the bundled font's missing-glyph box.
    pub fn rasterize(&mut self, ch: char, style: FaceStyle, px: f32, w: u32, h: u32) -> Raster {
        // nothing has it: the bundled font's missing-glyph box (glyph 0)
        let (face, id) = self.locate(ch, style).unwrap_or((Face::Bundled(style), 0));
        let f = match &face {
            Face::Bundled(s) => font(s.bundled(), 0),
            Face::Fallback(data, index) => font(data, *index),
        };
        let advance = f.glyph_metrics(&[]).scale(px).advance_width(id);
        let mut scaler = self.scale.builder(f).size(px).hint(true).build();
        let image = Render::new(&[
            Source::ColorOutline(0),
            Source::ColorBitmap(StrikeWith::BestFit),
            Source::Outline,
        ])
        .format(Format::Alpha)
        .render(&mut scaler, id);
        let baseline = baseline_in(h, px);
        let colour = image.as_ref().is_some_and(|i| i.content == Content::Color);
        let bpp = if colour { 4 } else { 1 };
        let mut out = Raster {
            w,
            h,
            colour,
            data: vec![0; (w * h * bpp) as usize],
        };
        let Some(image) = image else { return out };
        let p = image.placement;
        if p.width == 0 || p.height == 0 {
            return out;
        }
        if colour {
            blit_scaled_colour(&mut out, &image.data, p.width, p.height);
            return out;
        }
        // centre the advance in the box (fallback glyphs aren't the bundled width)
        let pen_x = ((w as f32 - advance) / 2.0).round() as i32;
        let x0 = pen_x + p.left;
        let y0 = baseline as i32 - p.top;
        for j in 0..p.height as i32 {
            let y = y0 + j;
            if y < 0 || y >= h as i32 {
                continue;
            }
            for i in 0..p.width as i32 {
                let x = x0 + i;
                if x < 0 || x >= w as i32 {
                    continue;
                }
                let a = image.data[(j * p.width as i32 + i) as usize];
                let d = &mut out.data[(y * w as i32 + x) as usize];
                *d = (*d).max(a);
            }
        }
        out
    }
}

/// A font that has a character.
enum Face {
    Bundled(FaceStyle),
    Fallback(Arc<Vec<u8>>, u32),
}

/// Fit a colour bitmap (emoji strikes are often 136px) into the box, keeping its aspect,
/// with an area-averaging downscale. Colours are averaged as premultiplied sRGB bytes, which
/// is fine at these sizes.
fn blit_scaled_colour(out: &mut Raster, src: &[u8], sw: u32, sh: u32) {
    let scale = (out.w as f32 / sw as f32)
        .min(out.h as f32 / sh as f32)
        .min(1.0);
    let dw = ((sw as f32 * scale).round() as u32).clamp(1, out.w);
    let dh = ((sh as f32 * scale).round() as u32).clamp(1, out.h);
    let ox = (out.w - dw) / 2;
    let oy = (out.h - dh) / 2;
    for y in 0..dh {
        let sy0 = y * sh / dh;
        let sy1 = ((y + 1) * sh / dh).max(sy0 + 1);
        for x in 0..dw {
            let sx0 = x * sw / dw;
            let sx1 = ((x + 1) * sw / dw).max(sx0 + 1);
            let mut acc = [0u32; 4];
            let mut n = 0;
            for sy in sy0..sy1 {
                for sx in sx0..sx1 {
                    let i = ((sy * sw + sx) * 4) as usize;
                    let a = u32::from(src[i + 3]);
                    for (sum, &v) in acc.iter_mut().zip(&src[i..i + 3]) {
                        *sum += u32::from(v) * a / 255;
                    }
                    acc[3] += a;
                    n += 1;
                }
            }
            let a = acc[3] / n;
            let d = (((oy + y) * out.w + ox + x) * 4) as usize;
            for (dst, sum) in out.data[d..d + 3].iter_mut().zip(acc) {
                // un-premultiply so the texture holds straight alpha
                *dst = ((sum / n) * 255)
                    .checked_div(a)
                    .map_or(0, |v| v.min(255) as u8);
            }
            out.data[d + 3] = a as u8;
        }
    }
}
