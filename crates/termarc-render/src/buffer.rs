use crate::{
    BrailleCanvas, DrawCmd, Frame, GridView, HalfBlockCanvas, Layer, LightMode, LightScene,
    PixelFallback, Scene3D,
};
use std::fmt::Write as _;
use termarc_core::{Color, Glyph, Point, Rect, Size, Vec2};
use unicode_width::UnicodeWidthChar;

/// Marker character for the second cell covered by a double-width glyph.
pub const CONTINUATION: char = '\0';

/// Display width of a char in cells: 0 (combining), 1 or 2. Control chars count as 1
/// (they are replaced when drawn).
pub(crate) fn char_width(c: char) -> usize {
    match c.width() {
        None => 1,
        Some(w) => w.min(2),
    }
}

/// A fully rasterised grid of glyphs — what a frame looks like on a cell display.
///
/// Every cell has an opaque background. A double-width character occupies its cell plus a
/// following [`CONTINUATION`] cell.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CellBuffer {
    size: Size,
    cells: Vec<Glyph>,
}

impl CellBuffer {
    /// A blank buffer.
    pub fn new(size: Size) -> Self {
        CellBuffer {
            size,
            cells: vec![Glyph::BLANK; size.area()],
        }
    }

    /// Rasterise a frame into a new buffer of the frame's size.
    pub fn rasterize(frame: &Frame) -> Self {
        let mut b = CellBuffer::new(frame.size());
        b.render(frame);
        b
    }

    /// Buffer size.
    pub fn size(&self) -> Size {
        self.size
    }

    /// All cells, row-major.
    pub fn cells(&self) -> &[Glyph] {
        &self.cells
    }

    /// One row.
    pub fn row(&self, y: u16) -> &[Glyph] {
        let w = usize::from(self.size.w);
        let start = usize::from(y) * w;
        &self.cells[start..start + w]
    }

    fn idx(&self, p: Point) -> Option<usize> {
        (p.x >= 0 && p.y >= 0 && p.x < i32::from(self.size.w) && p.y < i32::from(self.size.h))
            .then(|| p.y as usize * usize::from(self.size.w) + p.x as usize)
    }

    /// The glyph at `p`.
    pub fn get(&self, p: Point) -> Option<&Glyph> {
        self.idx(p).map(|i| &self.cells[i])
    }

    /// Reset every cell to [`Glyph::BLANK`].
    pub fn clear(&mut self) {
        self.cells.fill(Glyph::BLANK);
    }

    /// Change size (contents are cleared).
    pub fn resize(&mut self, size: Size) {
        self.size = size;
        self.cells = vec![Glyph::BLANK; size.area()];
    }

    /// Clear, then draw `frame` (resizing to the frame's size if needed).
    pub fn render(&mut self, frame: &Frame) {
        if self.size != frame.size() {
            self.resize(frame.size());
        } else {
            self.clear();
        }
        let mut order: Vec<&Layer> = frame.layers().iter().collect();
        order.sort_by_key(|l| l.z); // stable: equal z keeps insertion order
        for layer in order {
            self.draw_layer(layer);
        }
    }

    fn draw_layer(&mut self, layer: &Layer) {
        let full = self.size.rect();
        let clip = layer.clip.map_or(full, |c| c.intersect(&full));
        if clip.is_empty() {
            return;
        }
        let off = layer.offset;
        // consecutive pixel commands share one sub-cell canvas, flushed before the next cell
        // command so draw order is kept
        let mut run_start = None;
        for (i, cmd) in layer.cmds.iter().enumerate() {
            if let DrawCmd::GridView { view, dest, .. } = cmd {
                if let Some(start) = run_start.take() {
                    self.draw_pixels(layer, &layer.cmds[start..i], &clip);
                }
                self.draw_grid_view(layer, view, *dest, &clip);
                continue;
            }
            if let DrawCmd::Scene3D { scene, dest } = cmd {
                if let Some(start) = run_start.take() {
                    self.draw_pixels(layer, &layer.cmds[start..i], &clip);
                }
                self.draw_scene3d(layer, scene, *dest, &clip);
                continue;
            }
            if let DrawCmd::Light(scene) = cmd {
                // light covers everything drawn so far, including this layer's pixel run
                if let Some(start) = run_start.take() {
                    self.draw_pixels(layer, &layer.cmds[start..i], &clip);
                }
                self.apply_light(layer, scene, &clip);
                continue;
            }
            if cmd.is_pixels() {
                run_start.get_or_insert(i);
                continue;
            }
            if let Some(start) = run_start.take() {
                self.draw_pixels(layer, &layer.cmds[start..i], &clip);
            }
            match cmd {
                DrawCmd::Shape { .. }
                | DrawCmd::Points(_)
                | DrawCmd::Image { .. }
                | DrawCmd::Light(_)
                | DrawCmd::GridView { .. }
                | DrawCmd::Scene3D { .. } => {}
                DrawCmd::Glyph { pos, glyph } => {
                    self.put(*pos + off, *glyph, &clip);
                }
                DrawCmd::Text {
                    pos,
                    text,
                    style,
                    max_width,
                } => {
                    let start = *pos + off;
                    let max = max_width.map_or(i64::MAX, i64::from);
                    let mut used: i64 = 0;
                    let mut x = i64::from(start.x);
                    for ch in text.chars() {
                        let w = char_width(ch) as i64;
                        if w == 0 {
                            continue;
                        }
                        if used + w > max || x >= i64::from(clip.right()) {
                            break;
                        }
                        if x + w > i64::from(clip.x) {
                            self.put(Point::new(x as i32, start.y), style.glyph(ch), &clip);
                        }
                        used += w;
                        x += w;
                    }
                }
                DrawCmd::Fill { rect, glyph } => {
                    let r = translate(rect, off).intersect(&clip);
                    let step = char_width(glyph.ch).max(1) as i32;
                    for y in r.y..r.bottom() {
                        let mut x = r.x;
                        while x < r.right() {
                            self.put(Point::new(x, y), *glyph, &clip);
                            x += step;
                        }
                    }
                }
                DrawCmd::Tint { rect, fg, bg } => {
                    let r = translate(rect, off).intersect(&clip);
                    for p in r.points() {
                        if let Some(i) = self.idx(p) {
                            let c = &mut self.cells[i];
                            if let Some(fg) = fg {
                                c.fg = *fg;
                            }
                            if let Some(bg) = bg {
                                c.bg = Some(*bg);
                            }
                        }
                    }
                }
                DrawCmd::Border {
                    rect,
                    border,
                    style,
                    title,
                } => {
                    let r = translate(rect, off);
                    if r.w < 2 || r.h < 2 {
                        continue;
                    }
                    let [tl, tr, bl, br, h, v] = border.chars();
                    let (x0, y0, x1, y1) = (r.x, r.y, r.right() - 1, r.bottom() - 1);
                    // Only walk the part of each edge that is inside the clip.
                    for x in x0.saturating_add(1).max(clip.x)..x1.min(clip.right()) {
                        self.put(Point::new(x, y0), style.glyph(h), &clip);
                        self.put(Point::new(x, y1), style.glyph(h), &clip);
                    }
                    for y in y0.saturating_add(1).max(clip.y)..y1.min(clip.bottom()) {
                        self.put(Point::new(x0, y), style.glyph(v), &clip);
                        self.put(Point::new(x1, y), style.glyph(v), &clip);
                    }
                    self.put(Point::new(x0, y0), style.glyph(tl), &clip);
                    self.put(Point::new(x1, y0), style.glyph(tr), &clip);
                    self.put(Point::new(x0, y1), style.glyph(bl), &clip);
                    self.put(Point::new(x1, y1), style.glyph(br), &clip);
                    if let Some(t) = title {
                        if r.w > 4 {
                            let sub = Layer {
                                z: 0,
                                clip: Some(clip),
                                offset: Point::ZERO,
                                space: layer.space,
                                cmds: vec![DrawCmd::Text {
                                    pos: Point::new(x0.saturating_add(1), y0),
                                    text: format!(" {t} "),
                                    style: *style,
                                    max_width: Some((r.w - 2).min(i32::from(u16::MAX)) as u16),
                                }],
                            };
                            self.draw_layer(&sub);
                        }
                    }
                }
            }
        }
        if let Some(start) = run_start {
            self.draw_pixels(layer, &layer.cmds[start..], &clip);
        }
    }

    /// Light the cells in `clip` with `scene`, traced at each cell's centre (in the layer's
    /// pixel units), and quantise the result to 32 levels per channel so that slowly
    /// flickering light doesn't flood a terminal with colour changes.
    fn apply_light(&mut self, layer: &Layer, scene: &LightScene, clip: &Rect) {
        if clip.w <= 0 || clip.h <= 0 {
            return;
        }
        let space = layer.space;
        let off = Vec2::new(layer.offset.x as f32, layer.offset.y as f32);
        let (cw, ch) = (clip.w as u32, clip.h as u32);
        let map = termarc_light::light_map(scene, cw, ch, |x, y| {
            let cell = Vec2::new(
                clip.x as f32 + x as f32 + 0.5,
                clip.y as f32 + y as f32 + 0.5,
            );
            space.to_units(cell - off)
        });
        let multiply = scene.mode == LightMode::Multiply;
        let light = |c: (u8, u8, u8), l: [f32; 3]| {
            let lit = |v: u8, l: f32| {
                let lin = termarc_light::srgb_to_linear(f32::from(v) / 255.0);
                let out = if multiply {
                    lin * l.clamp(0.0, 2.0)
                } else {
                    lin + l.max(0.0)
                };
                let srgb = linear_to_srgb(out.clamp(0.0, 1.0));
                // 32 levels per channel
                let q = (srgb * 31.0).round() / 31.0;
                (q * 255.0).round() as u8
            };
            Color::rgb(lit(c.0, l[0]), lit(c.1, l[1]), lit(c.2, l[2]))
        };
        for y in 0..ch {
            for x in 0..cw {
                let p = Point::new(clip.x + x as i32, clip.y + y as i32);
                let Some(i) = self.idx(p) else { continue };
                let l = map[(y * cw + x) as usize];
                let c = &mut self.cells[i];
                c.fg = light(c.fg.to_rgb().unwrap_or(crate::DEFAULT_FG), l);
                let bg = c.bg.and_then(|b| b.to_rgb()).unwrap_or(crate::DEFAULT_BG);
                c.bg = Some(light(bg, l));
            }
        }
    }

    /// The cell rectangle a 3D view covers: (x0, y0, w, h), or `None` if empty or absurd.
    fn view_cells(layer: &Layer, dest: (Vec2, Vec2)) -> Option<(i32, i32, i32, i32)> {
        let off = Vec2::new(layer.offset.x as f32, layer.offset.y as f32);
        let a = layer.space.to_cells(dest.0) + off;
        let b = layer.space.to_cells(dest.0 + dest.1) + off;
        let (x0, x1) = (a.x.min(b.x).round() as i32, a.x.max(b.x).round() as i32);
        let (y0, y1) = (a.y.min(b.y).round() as i32, a.y.max(b.y).round() as i32);
        let (w, h) = (x1 - x0, y1 - y0);
        if w <= 0 || h <= 0 || w > 4096 || h > 4096 {
            return None;
        }
        Some((x0, y0, w, h))
    }

    /// A mesh scene in half-blocks, rasterized on the CPU at two pixels per cell.
    fn draw_scene3d(&mut self, layer: &Layer, scene: &Scene3D, dest: (Vec2, Vec2), clip: &Rect) {
        let Some((x0, y0, w, h)) = Self::view_cells(layer, dest) else {
            return;
        };
        // terminals draw the simple quality: single-tap shadows from small maps, no
        // specular image lighting, light shafts or bloom
        let px = if scene.quality == termarc_mesh::Quality::Simple {
            termarc_mesh::raster::render(scene, w as u32, 2 * h as u32)
        } else {
            let mut simple = scene.clone();
            simple.quality = termarc_mesh::Quality::Simple;
            termarc_mesh::raster::render(&simple, w as u32, 2 * h as u32)
        };
        self.put_half_blocks(&px, x0, y0, w, h, clip);
    }

    /// A 3D view in half-blocks (two square-ish pixels per cell), colours quantised to 32
    /// levels per channel.
    fn draw_grid_view(&mut self, layer: &Layer, view: &GridView, dest: (Vec2, Vec2), clip: &Rect) {
        let Some((x0, y0, w, h)) = Self::view_cells(layer, dest) else {
            return;
        };
        let px = termarc_raycast::render(view, w as u32, 2 * h as u32);
        self.put_half_blocks(&px, x0, y0, w, h, clip);
    }

    /// Linear pixels (`w` × `2h`) as half-block cells from (`x0`, `y0`), colours quantised to
    /// 32 levels per channel.
    fn put_half_blocks(&mut self, px: &[[f32; 3]], x0: i32, y0: i32, w: i32, h: i32, clip: &Rect) {
        let q = |c: [f32; 3]| {
            let v = |l: f32| {
                let s = linear_to_srgb(l.clamp(0.0, 1.0));
                (((s * 31.0).round() / 31.0) * 255.0).round() as u8
            };
            Color::rgb(v(c[0]), v(c[1]), v(c[2]))
        };
        for cy in 0..h {
            for cx in 0..w {
                let p = Point::new(x0 + cx, y0 + cy);
                if !clip.contains(p) {
                    continue;
                }
                let Some(i) = self.idx(p) else { continue };
                let top = px[((2 * cy) * w + cx) as usize];
                let bottom = px[((2 * cy + 1) * w + cx) as usize];
                self.cells[i] = Glyph::new('▀').fg(q(top)).bg(q(bottom));
            }
        }
    }

    /// The cell fallback for pixel commands: rasterise them into Braille dots or half-block
    /// pixels covering the layer's clip, then draw the non-empty cells.
    fn draw_pixels(&mut self, layer: &Layer, cmds: &[DrawCmd], clip: &Rect) {
        let space = layer.space;
        let (sx, sy) = space.fallback.resolution();
        let mut canvas = PixelCanvas::new(
            space.fallback,
            clip.w.clamp(0, i32::from(u16::MAX)) as u16,
            clip.h.clamp(0, i32::from(u16::MAX)) as u16,
        );
        // sub-cell (px, py) of the canvas, centre → layer units
        let off = Vec2::new(layer.offset.x as f32, layer.offset.y as f32);
        let to_units = |px: i32, py: i32| {
            let cell = Vec2::new(
                clip.x as f32 + (px as f32 + 0.5) / sx as f32,
                clip.y as f32 + (py as f32 + 0.5) / sy as f32,
            );
            space.to_units(cell - off)
        };
        // layer units → sub-cell index range (inclusive), clamped to the canvas
        let (cw, ch) = (clip.w * sx, clip.h * sy);
        // one sub-cell pixel's larger side, in layer units
        let pixel = (space.units_per_cell.x / sx as f32)
            .abs()
            .max((space.units_per_cell.y / sy as f32).abs());
        let to_sub = |u: Vec2| {
            let c = space.to_cells(u) + off;
            Vec2::new(
                (c.x - clip.x as f32) * sx as f32,
                (c.y - clip.y as f32) * sy as f32,
            )
        };
        let range = |lo: Vec2, hi: Vec2| {
            let (a, b) = (to_sub(lo), to_sub(hi));
            let (x0, x1) = (a.x.min(b.x), a.x.max(b.x));
            let (y0, y1) = (a.y.min(b.y), a.y.max(b.y));
            if !(x0.is_finite() && x1.is_finite() && y0.is_finite() && y1.is_finite()) {
                return None;
            }
            let x0 = (x0.floor() as i64).clamp(0, i64::from(cw)) as i32;
            let x1 = (x1.ceil() as i64).clamp(0, i64::from(cw)) as i32;
            let y0 = (y0.floor() as i64).clamp(0, i64::from(ch)) as i32;
            let y1 = (y1.ceil() as i64).clamp(0, i64::from(ch)) as i32;
            (x0 < x1 && y0 < y1).then_some((x0, x1, y0, y1))
        };
        for cmd in cmds {
            match cmd {
                DrawCmd::Shape {
                    shape,
                    color,
                    alpha,
                } => {
                    if *alpha < 128 {
                        continue;
                    }
                    let (lo, hi) = shape.bounds();
                    // thin strokes widen to one sub-cell pixel; bounds grow to match
                    let pad = Vec2::new(pixel, pixel);
                    let Some((x0, x1, y0, y1)) = range(lo - pad, hi + pad) else {
                        continue;
                    };
                    for py in y0..y1 {
                        for px in x0..x1 {
                            if shape.covers_pixel(to_units(px, py), pixel) {
                                canvas.set(px, py, *color);
                            }
                        }
                    }
                }
                DrawCmd::Points(points) => {
                    let r = points.size.max(0.0) / 2.0;
                    for (i, &p) in points.positions.iter().enumerate() {
                        let color = points.color(i);
                        let mut hit = false;
                        if let Some((x0, x1, y0, y1)) =
                            range(p - Vec2::new(r, r), p + Vec2::new(r, r))
                        {
                            for py in y0..y1 {
                                for px in x0..x1 {
                                    if to_units(px, py).distance(p) <= r {
                                        canvas.set(px, py, color);
                                        hit = true;
                                    }
                                }
                            }
                        }
                        if !hit {
                            // too small to cover a sub-cell centre: still show it
                            let s = to_sub(p);
                            if s.x.is_finite() && s.y.is_finite() {
                                canvas.set(s.x.floor() as i32, s.y.floor() as i32, color);
                            }
                        }
                    }
                }
                DrawCmd::Image {
                    image,
                    dest: (pos, size),
                    src,
                    ..
                } => {
                    let Some((x0, x1, y0, y1)) = range(*pos, *pos + *size) else {
                        continue;
                    };
                    image.read(|d| {
                        let (srcx, srcy, srcw, srch) = src.unwrap_or((0, 0, d.width(), d.height()));
                        for py in y0..y1 {
                            for px in x0..x1 {
                                let u = to_units(px, py);
                                let fx = (u.x - pos.x) / size.x;
                                let fy = (u.y - pos.y) / size.y;
                                if !(0.0..1.0).contains(&fx) || !(0.0..1.0).contains(&fy) {
                                    continue;
                                }
                                let ix = srcx + (fx * srcw as f32) as u32;
                                let iy = srcy + (fy * srch as f32) as u32;
                                let [r, g, b, a] = d.pixel(ix, iy);
                                if a >= 128 {
                                    canvas.set(px, py, Color::rgb(r, g, b));
                                }
                            }
                        }
                    });
                }
                _ => {}
            }
        }
        for row in 0..clip.h {
            for col in 0..clip.w {
                if let Some(g) = canvas.cell_glyph(col, row) {
                    self.put(Point::new(clip.x + col, clip.y + row), g, clip);
                }
            }
        }
    }

    /// Put one glyph, honouring the clip and keeping wide-char pairs consistent.
    fn put(&mut self, p: Point, mut g: Glyph, clip: &Rect) {
        if !clip.contains(p) {
            return;
        }
        if g.ch.is_control() {
            g.ch = if g.ch == CONTINUATION { ' ' } else { '?' };
        }
        let mut w = char_width(g.ch);
        if w == 0 {
            g.ch = ' ';
            w = 1;
        }
        let next = Point::new(p.x.saturating_add(1), p.y);
        if w == 2 && !clip.contains(next) {
            g.ch = ' ';
            w = 1;
        }
        self.unlink(p);
        if w == 2 {
            self.unlink(next);
        }
        let Some(i) = self.idx(p) else { return };
        let old_bg = self.cells[i].bg;
        let bg = g.bg.or(old_bg);
        self.cells[i] = Glyph { bg, ..g };
        if w == 2 {
            let j = self.idx(next).expect("clip is inside buffer");
            let nbg = g.bg.or(self.cells[j].bg);
            self.cells[j] = Glyph {
                ch: CONTINUATION,
                bg: nbg,
                ..g
            };
        }
    }

    /// Before overwriting `p`, break any wide-char pair it belongs to.
    fn unlink(&mut self, p: Point) {
        let Some(i) = self.idx(p) else { return };
        if self.cells[i].ch == CONTINUATION {
            // p is the right half: blank the left half
            if let Some(l) = self.idx(Point::new(p.x - 1, p.y)) {
                self.cells[l].ch = ' ';
            }
            self.cells[i].ch = ' ';
        } else if char_width(self.cells[i].ch) == 2 {
            // p is the left half: blank the right half
            if let Some(r) = self.idx(Point::new(p.x + 1, p.y)) {
                if self.cells[r].ch == CONTINUATION {
                    self.cells[r].ch = ' ';
                }
            }
        }
    }

    /// Plain-text view: one line per row, trailing spaces trimmed, continuation cells omitted.
    pub fn to_text(&self) -> String {
        let mut out = String::new();
        for y in 0..self.size.h {
            if y > 0 {
                out.push('\n');
            }
            let line: String = self
                .row(y)
                .iter()
                .filter(|g| g.ch != CONTINUATION)
                .map(|g| g.ch)
                .collect();
            out.push_str(line.trim_end_matches(' '));
        }
        out
    }

    /// Debug view including colors: text, then a legend of distinct (fg,bg,attrs) styles
    /// with one letter per cell. Handy for snapshot tests that care about color.
    pub fn to_styled_text(&self) -> String {
        let mut styles: Vec<(termarc_core::Color, Option<termarc_core::Color>, u8)> = Vec::new();
        let mut map = String::new();
        for y in 0..self.size.h {
            for g in self.row(y) {
                let key = (g.fg, g.bg, g.attrs.bits());
                let i = styles.iter().position(|s| *s == key).unwrap_or_else(|| {
                    styles.push(key);
                    styles.len() - 1
                });
                map.push(style_letter(i));
            }
            map.push('\n');
        }
        let mut out = self.to_text();
        out.push_str("\n---\n");
        out.push_str(&map);
        for (i, (fg, bg, a)) in styles.iter().enumerate() {
            let _ = writeln!(
                out,
                "{} = fg {fg:?} bg {bg:?} attrs {a:#04x}",
                style_letter(i)
            );
        }
        out
    }
}

fn style_letter(i: usize) -> char {
    const L: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";
    L.get(i).map_or('#', |&b| b as char)
}

fn translate(r: &Rect, by: Point) -> Rect {
    Rect::new(r.x.saturating_add(by.x), r.y.saturating_add(by.y), r.w, r.h)
}

/// The sub-cell surface pixel commands fall back to.
enum PixelCanvas {
    Braille(BrailleCanvas),
    HalfBlock(HalfBlockCanvas),
}

impl PixelCanvas {
    fn new(fallback: PixelFallback, w: u16, h: u16) -> PixelCanvas {
        match fallback {
            PixelFallback::Braille => PixelCanvas::Braille(BrailleCanvas::new(w, h)),
            PixelFallback::HalfBlock => PixelCanvas::HalfBlock(HalfBlockCanvas::new(w, h)),
        }
    }
    fn set(&mut self, x: i32, y: i32, c: Color) {
        match self {
            PixelCanvas::Braille(b) => b.set(Point::new(x, y), c),
            PixelCanvas::HalfBlock(h) => h.set(Point::new(x, y), c),
        }
    }
    fn cell_glyph(&self, col: i32, row: i32) -> Option<Glyph> {
        match self {
            PixelCanvas::Braille(b) => b.cell_glyph(col, row),
            PixelCanvas::HalfBlock(h) => h.cell_glyph(col, row),
        }
    }
}

/// The sRGB transfer function (0..=1).
fn linear_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{BorderStyle, Camera, Style};
    use insta::assert_snapshot;
    use proptest::prelude::*;
    use termarc_core::{Attrs, Color};

    fn frame(w: u16, h: u16) -> Frame {
        Frame::new(Size::new(w, h))
    }

    #[test]
    fn z_order_and_insertion_order() {
        let mut f = frame(5, 1);
        f.layer(5).glyph(Point::new(0, 0), 'T');
        f.layer(0).fill(Rect::new(0, 0, 5, 1), '.');
        f.layer(5).glyph(Point::new(1, 0), 'U'); // same z, later: on top of nothing
        f.layer(5).glyph(Point::new(0, 0), 'V'); // same z, later: covers T
        assert_eq!(CellBuffer::rasterize(&f).to_text(), "VU...");
    }

    #[test]
    fn transparent_background_keeps_lower_bg() {
        let mut f = frame(2, 1);
        f.layer(0)
            .fill(Rect::new(0, 0, 2, 1), Glyph::new('.').bg(Color::BLUE));
        f.layer(1)
            .glyph(Point::new(0, 0), Glyph::new('@').fg(Color::YELLOW));
        f.layer(1)
            .glyph(Point::new(1, 0), Glyph::new('#').bg(Color::RED));
        let b = CellBuffer::rasterize(&f);
        let c0 = b.get(Point::new(0, 0)).unwrap();
        assert_eq!(
            (c0.ch, c0.fg, c0.bg),
            ('@', Color::YELLOW, Some(Color::BLUE))
        );
        assert_eq!(b.get(Point::new(1, 0)).unwrap().bg, Some(Color::RED));
        assert!(
            b.cells().iter().all(|g| g.bg.is_some()),
            "buffer cells are always opaque"
        );
    }

    #[test]
    fn clipping_and_offsets() {
        let mut f = frame(10, 4);
        f.layer_clipped(0, Rect::new(2, 1, 3, 2))
            .fill(Rect::new(0, 0, 10, 4), '#');
        let cam = Camera::new(Point::new(100, 100), Rect::new(6, 0, 4, 4));
        f.layer_with_camera(1, &cam)
            .glyph(Point::new(100, 100), '@')
            .glyph(Point::new(0, 0), 'X');
        assert_eq!(CellBuffer::rasterize(&f).to_text(), "\n  ###\n  ###   @\n");
    }

    #[test]
    fn text_truncation_and_wide_chars() {
        let mut f = frame(12, 4);
        let mut l = f.layer(0);
        l.text_clipped(Point::new(0, 0), "hello world", Style::DEFAULT, 5);
        l.text(Point::new(0, 1), "a界b", Style::DEFAULT);
        l.text(Point::new(10, 2), "界界", Style::DEFAULT); // second wide char doesn't fit
        l.text(Point::new(-1, 3), "xyz", Style::DEFAULT); // starts off-screen
        let b = CellBuffer::rasterize(&f);
        assert_eq!(b.to_text(), "hello\na界b\n          界\nyz");
        assert_eq!(b.get(Point::new(2, 1)).unwrap().ch, CONTINUATION);
    }

    #[test]
    fn overwriting_half_of_wide_char_breaks_pair() {
        let mut f = frame(4, 2);
        f.layer(0).text(Point::new(0, 0), "界界", Style::DEFAULT);
        f.layer(0).text(Point::new(0, 1), "界界", Style::DEFAULT);
        f.layer(1).glyph(Point::new(1, 0), 'x'); // right half of first
        f.layer(1).glyph(Point::new(2, 1), 'y'); // left half of second
        let b = CellBuffer::rasterize(&f);
        assert_eq!(b.to_text(), " x界\n界y");
        // no orphan continuation cells
        for y in 0..2 {
            let row = b.row(y);
            for x in 0..4 {
                if row[x].ch == CONTINUATION {
                    assert_eq!(char_width(row[x - 1].ch), 2);
                }
            }
        }
    }

    #[test]
    fn wide_char_at_clip_edge_becomes_space() {
        let mut f = frame(3, 1);
        f.layer(0).glyph(Point::new(2, 0), '界');
        assert_eq!(CellBuffer::rasterize(&f).to_text(), "");
    }

    #[test]
    fn tint_keeps_characters() {
        let mut f = frame(4, 1);
        f.layer(0)
            .text(Point::ZERO, "ab界", Style::fg(Color::GREEN));
        f.layer(1)
            .tint(Rect::new(1, 0, 10, 1), None, Some(Color::RED));
        f.layer_clipped(2, Rect::new(0, 0, 1, 1)).tint(
            Rect::new(0, 0, 4, 1),
            Some(Color::BLUE),
            None,
        );
        let b = CellBuffer::rasterize(&f);
        assert_eq!(b.to_text(), "ab界");
        let cells = b.row(0);
        assert_eq!(
            (cells[0].fg, cells[0].bg),
            (Color::BLUE, Some(Color::Reset))
        );
        assert_eq!((cells[1].fg, cells[1].bg), (Color::GREEN, Some(Color::RED)));
        assert_eq!(cells[3].ch, CONTINUATION);
        assert_eq!(cells[3].bg, Some(Color::RED));
    }

    #[test]
    fn control_chars_are_sanitised() {
        let mut f = frame(4, 1);
        f.layer(0).text(Point::ZERO, "a\tb\0", Style::DEFAULT);
        assert_eq!(CellBuffer::rasterize(&f).to_text(), "a?b");
    }

    #[test]
    fn borders_all_styles() {
        let mut f = frame(30, 8);
        let mut l = f.layer(0);
        l.border(
            Rect::new(0, 0, 8, 3),
            BorderStyle::Single,
            Style::DEFAULT,
            Some("Inv"),
        );
        l.border(
            Rect::new(9, 0, 6, 3),
            BorderStyle::Double,
            Style::DEFAULT,
            None,
        );
        l.border(
            Rect::new(16, 0, 6, 3),
            BorderStyle::Rounded,
            Style::DEFAULT,
            None,
        );
        l.border(
            Rect::new(23, 0, 6, 3),
            BorderStyle::Thick,
            Style::DEFAULT,
            None,
        );
        l.border(
            Rect::new(0, 4, 6, 3),
            BorderStyle::Ascii,
            Style::DEFAULT,
            Some("a long title"),
        );
        l.border(
            Rect::new(8, 4, 1, 3),
            BorderStyle::Single,
            Style::DEFAULT,
            None,
        ); // too small
        l.border(
            Rect::new(25, 5, 10, 10),
            BorderStyle::Single,
            Style::DEFAULT,
            None,
        ); // clipped
        assert_snapshot!(CellBuffer::rasterize(&f).to_text());
    }

    #[test]
    fn styled_text_dump() {
        let mut f = frame(3, 1);
        f.layer(0)
            .glyph(Point::ZERO, Glyph::new('@').fg(Color::YELLOW).bold());
        f.layer(0).glyph(
            Point::new(2, 0),
            Glyph::new('g').fg(Color::GREEN).bg(Color::BLACK),
        );
        assert_snapshot!(CellBuffer::rasterize(&f).to_styled_text());
        let _ = Attrs::BOLD;
    }

    #[derive(Debug, Clone)]
    enum Cmd {
        Glyph(i32, i32, char),
        Text(i32, i32, String, Option<u16>),
        Fill(i32, i32, i32, i32, char),
        Border(i32, i32, i32, i32, Option<String>),
        Tint(i32, i32, i32, i32),
    }

    fn coord() -> impl Strategy<Value = i32> {
        prop_oneof![8 => -20i32..60, 1 => Just(i32::MIN), 1 => Just(i32::MAX), 1 => any::<i32>()]
    }
    fn visible_char() -> impl Strategy<Value = char> {
        prop_oneof![
            proptest::char::range('!', '~'),
            Just('界'),
            Just('█'),
            Just('é'),
            Just('\u{301}'),
            Just('\0')
        ]
    }
    fn cmd() -> impl Strategy<Value = Cmd> {
        prop_oneof![
            (coord(), coord(), visible_char()).prop_map(|(x, y, c)| Cmd::Glyph(x, y, c)),
            (
                coord(),
                coord(),
                proptest::collection::vec(visible_char(), 0..20),
                proptest::option::of(0u16..30)
            )
                .prop_map(|(x, y, s, m)| Cmd::Text(x, y, s.into_iter().collect(), m)),
            (coord(), coord(), coord(), coord(), visible_char())
                .prop_map(|(x, y, w, h, c)| Cmd::Fill(x, y, w, h, c)),
            (
                coord(),
                coord(),
                coord(),
                coord(),
                proptest::option::of("[a-z界]{0,12}")
            )
                .prop_map(|(x, y, w, h, t)| Cmd::Border(x, y, w, h, t)),
            (coord(), coord(), coord(), coord()).prop_map(|(x, y, w, h)| Cmd::Tint(x, y, w, h)),
        ]
    }

    proptest! {
        /// Nothing is ever drawn outside the clip, no input panics, and wide pairs stay consistent.
        #[test]
        fn never_draws_outside_clip(
            cmds in proptest::collection::vec(cmd(), 0..12),
            clip in (-5i32..45, -5i32..25, -5i32..50, -5i32..30),
            off in (coord(), coord()),
        ) {
            let clip = Rect::new(clip.0, clip.1, clip.2, clip.3);
            let mut f = frame(40, 20);
            {
                let mut l = f.layer_clipped(0, clip);
                for c in &cmds {
                    match c.clone() {
                        Cmd::Glyph(x, y, ch) => { l.glyph(Point::new(x, y), Glyph::new(ch).bg(Color::RED)); }
                        Cmd::Text(x, y, s, m) => { l.push(DrawCmd::Text { pos: Point::new(x, y), text: s, style: Style::DEFAULT.on(Color::RED), max_width: m }); }
                        Cmd::Fill(x, y, w, h, ch) => { l.fill(Rect::new(x, y, w, h), Glyph::new(ch).bg(Color::RED)); }
                        Cmd::Border(x, y, w, h, t) => { l.border(Rect::new(x, y, w, h), BorderStyle::Single, Style::DEFAULT.on(Color::RED), t.as_deref()); }
                        Cmd::Tint(x, y, w, h) => { l.tint(Rect::new(x, y, w, h), Some(Color::GREEN), Some(Color::BLUE)); }
                    }
                }
            }
            // also exercise the layer offset path
            f.layers_mut_for_test()[0].offset = Point::new(off.0 % 50, off.1 % 50);
            let b = CellBuffer::rasterize(&f);
            for p in Size::new(40, 20).rect().points() {
                let g = b.get(p).unwrap();
                if !clip.contains(p) {
                    prop_assert_eq!(*g, Glyph::BLANK, "drew outside clip at {:?}", p);
                }
                if g.ch == CONTINUATION {
                    let left = b.get(Point::new(p.x - 1, p.y));
                    prop_assert!(left.is_some_and(|l| char_width(l.ch) == 2), "orphan continuation at {:?}", p);
                }
                if char_width(g.ch) == 2 {
                    let right = b.get(Point::new(p.x + 1, p.y));
                    prop_assert!(right.is_some_and(|r| r.ch == CONTINUATION), "wide char without continuation at {:?}", p);
                }
            }
        }
    }
}
