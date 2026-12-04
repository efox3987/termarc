//! The CPU reference renderer: the same image the GPU passes draw, computed on the CPU.
//!
//! Every GPU feature is tested against this module. It mirrors the shaders' maths exactly
//! (pixel centres at +0.5, colours mixed in linear space, sRGB-encoded output); only
//! floating-point rounding can differ, which the comparison tolerance absorbs.

use termarc_core::Vec2;
use termarc_render::{CellBuffer, DrawCmd, Frame};

use crate::frame::{Band, bands};
use crate::images;
use crate::shapes::{self, Placement};

use crate::atlas::{self, GLYPH_ATLAS, GLYPH_COLOUR, GLYPH_PROCEDURAL, Glyphs};
use crate::cells::{
    self, CellGpu, FLAG_DIM, FLAG_NO_BG, FLAG_REVERSE, FLAG_UNDERLINE, FLAG_WIDE_RIGHT, Layout,
    TEXT_CONTRAST,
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

fn over(acc: [f32; 4], c: [f32; 3], a: f32) -> [f32; 4] {
    [
        c[0] * a + acc[0] * (1.0 - a),
        c[1] * a + acc[1] * (1.0 - a),
        c[2] * a + acc[2] * (1.0 - a),
        a + acc[3] * (1.0 - a),
    ]
}

/// One cell's premultiplied colour at `local` (pixel centre within the cell), in linear
/// RGB, exactly as `cells.wgsl` computes it. `transparent`: cells without a background of
/// their own are see-through (bands above the first).
pub fn shade_rgba(
    cell: &CellGpu,
    glyphs: &Glyphs,
    cell_size: (f32, f32),
    local: (f32, f32),
    transparent: bool,
) -> [f32; 4] {
    let mut fg = unpack(cell.fg);
    let mut bg = unpack(cell.bg);
    if cell.flags & FLAG_REVERSE != 0 {
        std::mem::swap(&mut fg, &mut bg);
    }
    if cell.flags & FLAG_DIM != 0 {
        fg = mix(bg, fg, 0.6);
    }
    let see_through = transparent && cell.flags & FLAG_NO_BG != 0 && cell.flags & FLAG_REVERSE == 0;
    let bga = if see_through { 0.0 } else { 1.0 };
    let mut acc = [bg[0] * bga, bg[1] * bga, bg[2] * bga, bga];
    if cell.glyph & GLYPH_PROCEDURAL != 0 {
        let n = procedural::coverage(
            cell.glyph & 0x1f_ffff,
            cell_size.0 as u32,
            cell_size.1 as u32,
            local.0 as u32,
            local.1 as u32,
        );
        acc = over(acc, fg, n as f32 / 16.0);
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
            acc = over(acc, ink, f32::from(t[3]) / 255.0);
        } else {
            let a = f32::from(glyphs.mask.pixel(tx, ty)[0]) / 255.0;
            acc = over(acc, fg, 1.0 - (1.0 - a).powf(TEXT_CONTRAST));
        }
    }
    over(acc, fg, underline(cell, cell_size, local))
}

/// One cell's colour at `local`, in linear RGB (opaque).
pub fn shade(
    cell: &CellGpu,
    glyphs: &Glyphs,
    cell_size: (f32, f32),
    local: (f32, f32),
) -> [f32; 3] {
    let c = shade_rgba(cell, glyphs, cell_size, local, false);
    [c[0], c[1], c[2]]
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

/// A linear premultiplied image the size of the target, composited the way the GPU's sRGB
/// render target composites: every blend is rounded back to 8-bit sRGB.
struct Canvas {
    w: u32,
    h: u32,
    px: Vec<[f32; 4]>,
}

fn quantize(c: [f32; 4]) -> [f32; 4] {
    let q = |v: f32| ((linear_to_srgb(v) * 255.0).round() / 255.0).clamp(0.0, 1.0);
    let a = (c[3].clamp(0.0, 1.0) * 255.0).round() / 255.0;
    // stored as straight sRGB with alpha; our buffer is premultiplied but every pixel here
    // ends opaque (the bottom is opaque), so the colour quantises as-is
    [
        srgb_to_linear(q(c[0])),
        srgb_to_linear(q(c[1])),
        srgb_to_linear(q(c[2])),
        a,
    ]
}

impl Canvas {
    fn new(w: u32, h: u32, bg: [f32; 3]) -> Canvas {
        Canvas {
            w,
            h,
            px: vec![quantize([bg[0], bg[1], bg[2], 1.0]); (w * h) as usize],
        }
    }

    /// Composite premultiplied `src` over pixel (x, y).
    fn blend(&mut self, x: u32, y: u32, src: [f32; 4]) {
        let d = &mut self.px[(y * self.w + x) as usize];
        let a = src[3];
        *d = quantize([
            src[0] + d[0] * (1.0 - a),
            src[1] + d[1] * (1.0 - a),
            src[2] + d[2] * (1.0 - a),
            a + d[3] * (1.0 - a),
        ]);
    }

    /// Pixel centres (x, y) inside the pixel-space box `lo..hi` and the target.
    fn span(&self, lo: (f32, f32), hi: (f32, f32)) -> (u32, u32, u32, u32) {
        let clampx = |v: f32| v.clamp(0.0, self.w as f32);
        let clampy = |v: f32| v.clamp(0.0, self.h as f32);
        // a pixel is covered when its centre (x + 0.5) is inside the box
        let x0 = clampx((lo.0 - 0.5).ceil());
        let x1 = clampx((hi.0 - 0.5).ceil());
        let y0 = clampy((lo.1 - 0.5).ceil());
        let y1 = clampy((hi.1 - 0.5).ceil());
        (x0 as u32, x1 as u32, y0 as u32, y1 as u32)
    }

    fn encode(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(self.px.len() * 4);
        for p in &self.px {
            let mut e = encode([p[0], p[1], p[2]]);
            e[3] = (p[3].clamp(0.0, 1.0) * 255.0).round() as u8;
            out.extend_from_slice(&e);
        }
        out
    }
}

fn inside_clip(at: &Placement, x: f32, y: f32) -> bool {
    x >= at.clip.0.x && y >= at.clip.0.y && x < at.clip.1.x && y < at.clip.1.y
}

fn srgb_color(c: termarc_core::Color) -> [f32; 3] {
    let (r, g, b) = c.to_rgb().unwrap_or(cells::DEFAULT_FG);
    [r, g, b].map(|v| srgb_to_linear(f32::from(v) / 255.0))
}

/// Coverage of a shape primitive at `unit`, as the shape shader computes it.
fn coverage_at(d: f32, aa: f32, alpha: f32) -> f32 {
    (0.5 - d / aa).clamp(0.0, 1.0) * alpha
}

fn bilinear(d: &termarc_render::ImageData, t: (f32, f32)) -> [f32; 4] {
    // texel centres at +0.5; clamp to edge
    let (fx, fy) = (t.0 - 0.5, t.1 - 0.5);
    let (x0, y0) = (fx.floor(), fy.floor());
    let (ax, ay) = (fx - x0, fy - y0);
    let get = |x: f32, y: f32| {
        let xi = (x as i64).clamp(0, i64::from(d.width()) - 1) as u32;
        let yi = (y as i64).clamp(0, i64::from(d.height()) - 1) as u32;
        let p = d.pixel(xi, yi);
        [
            srgb_to_linear(f32::from(p[0]) / 255.0),
            srgb_to_linear(f32::from(p[1]) / 255.0),
            srgb_to_linear(f32::from(p[2]) / 255.0),
            f32::from(p[3]) / 255.0,
        ]
    };
    let (a, b, c, e) = (
        get(x0, y0),
        get(x0 + 1.0, y0),
        get(x0, y0 + 1.0),
        get(x0 + 1.0, y0 + 1.0),
    );
    let mut out = [0.0; 4];
    for i in 0..4 {
        let top = a[i] + (b[i] - a[i]) * ax;
        let bot = c[i] + (e[i] - c[i]) * ax;
        out[i] = top + (bot - top) * ay;
    }
    out
}

/// Render a whole frame (cell bands, shapes, points and images, in z order) the way
/// `FrameRenderer` does, returning sRGB RGBA8 rows. Glyphs come from (and are added to)
/// `glyphs`.
pub fn render_frame(frame: &Frame, layout: Layout, glyphs: &mut Glyphs) -> Vec<u8> {
    render_frame_with(frame, layout, glyphs, 1)
}

/// [`render_frame`] with light maps at least `light_down` pixels per texel (see
/// [`crate::light::downscale_for`]).
pub fn render_frame_with(
    frame: &Frame,
    layout: Layout,
    glyphs: &mut Glyphs,
    light_down: u32,
) -> Vec<u8> {
    let (w, h) = layout.target;
    let mut canvas = Canvas::new(
        w,
        h,
        unpack(cells::resolve(
            termarc_core::Color::Reset,
            cells::DEFAULT_BG,
        )),
    );
    let cell = (layout.cell.0 as f32, layout.cell.1 as f32);
    for (bi, band) in bands(frame).iter().enumerate() {
        match band {
            Band::Cells(c) => {
                let transparent = bi > 0;
                let buf = CellBuffer::rasterize(c.frame());
                let size = buf.size();
                let mut packed = Vec::with_capacity(size.area());
                for y in 0..size.h {
                    cells::pack_row(buf.row(y), glyphs, &mut packed);
                }
                let grid = (f32::from(size.w) * cell.0, f32::from(size.h) * cell.1);
                let margin = unpack(cells::resolve(
                    termarc_core::Color::Reset,
                    cells::DEFAULT_BG,
                ));
                for py in 0..h {
                    for px in 0..w {
                        let p = (
                            px as f32 + 0.5 - layout.origin.0 as f32,
                            py as f32 + 0.5 - layout.origin.1 as f32,
                        );
                        let src = if p.0 < 0.0 || p.1 < 0.0 || p.0 >= grid.0 || p.1 >= grid.1 {
                            if transparent {
                                [0.0; 4]
                            } else {
                                [margin[0], margin[1], margin[2], 1.0]
                            }
                        } else {
                            let cx = (p.0 / cell.0).floor() as usize;
                            let cy = (p.1 / cell.1).floor() as usize;
                            let c = &packed[cy * usize::from(size.w) + cx];
                            let local = (p.0 - cx as f32 * cell.0, p.1 - cy as f32 * cell.1);
                            shade_rgba(c, glyphs, cell, local, transparent)
                        };
                        canvas.blend(px, py, src);
                    }
                }
            }
            Band::Pixels(items) => {
                for item in items {
                    let at = Placement::of(item.layer, &layout, frame.size());
                    if let DrawCmd::GridView { view, dest, .. } = item.cmd {
                        draw_view(&mut canvas, view, *dest, &at);
                        continue;
                    }
                    if let DrawCmd::Scene3D { scene, dest } = item.cmd {
                        draw_scene3d(&mut canvas, scene, *dest, &at);
                        continue;
                    }
                    if let DrawCmd::Light(scene) = item.cmd {
                        apply_light(&mut canvas, scene, &at, layout.target, light_down);
                        continue;
                    }
                    draw_pixel_cmd(&mut canvas, item.cmd, &at);
                }
            }
        }
    }
    canvas.encode()
}

/// The CPU twin of the grid-view pass: the caster at every pixel centre in the view.
fn draw_view(
    canvas: &mut Canvas,
    view: &termarc_render::GridView,
    dest: (Vec2, Vec2),
    at: &Placement,
) {
    let (lo, hi) = crate::gridview::dest_px(at, dest);
    if hi.x - lo.x <= 0.0 || hi.y - lo.y <= 0.0 {
        return;
    }
    let (x0, x1, y0, y1) = canvas.span((lo.x, lo.y), (hi.x, hi.y));
    view.world.read(|world| {
        view.textures.read(|textures| {
            for y in y0..y1 {
                for x in x0..x1 {
                    let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                    if !inside_clip(at, cx, cy)
                        || cx < lo.x
                        || cy < lo.y
                        || cx >= hi.x
                        || cy >= hi.y
                    {
                        continue;
                    }
                    let c = termarc_render::raycast::view_pixel(
                        view,
                        world,
                        textures,
                        lo,
                        hi,
                        Vec2::new(cx, cy),
                    );
                    let i = (y * canvas.w + x) as usize;
                    canvas.px[i] = quantize([c[0].min(1.0), c[1].min(1.0), c[2].min(1.0), 1.0]);
                }
            }
        })
    });
}

/// The CPU twin of the mesh pass: rasterize the scene on the same pixel grid, round to the
/// offscreen target's f16, and copy the covered pixels.
fn draw_scene3d(
    canvas: &mut Canvas,
    scene: &termarc_render::Scene3D,
    dest: (Vec2, Vec2),
    at: &Placement,
) {
    let Some((gx, gy, w, h)) = crate::mesh::scene_grid(at, dest) else {
        return;
    };
    // the GPU's order: HDR into an f16 target, then post-processing in the composite
    let sh = termarc_render::mesh::Shading::of(scene, w, h);
    let mut t = termarc_render::mesh::raster::Target::default();
    termarc_render::mesh::raster::render_hdr(scene, &sh, w, h, &mut t, usize::MAX);
    let mut px: Vec<[f32; 3]> = t.color.iter().map(|c| c.map(f16_round)).collect();
    termarc_render::mesh::raster::finish(scene, w, h, &mut px);
    let (lo, hi) = crate::gridview::dest_px(at, dest);
    let (x0, x1, y0, y1) = canvas.span((lo.x, lo.y), (hi.x, hi.y));
    for y in y0..y1 {
        for x in x0..x1 {
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            if !inside_clip(at, cx, cy) {
                continue;
            }
            let (sx, sy) = (x as i32 - gx, y as i32 - gy);
            if sx < 0 || sy < 0 || sx >= w as i32 || sy >= h as i32 {
                continue;
            }
            let c = px[(sy as u32 * w + sx as u32) as usize];
            let i = (y * canvas.w + x) as usize;
            canvas.px[i] = quantize([c[0].min(1.0), c[1].min(1.0), c[2].min(1.0), 1.0]);
        }
    }
}

/// The CPU twin of the light pass: trace the same map, filter it the same way, then
/// multiply (or add) every pixel in the clip.
fn apply_light(
    canvas: &mut Canvas,
    scene: &termarc_render::LightScene,
    at: &Placement,
    target: (u32, u32),
    min_down: u32,
) {
    let down = crate::light::downscale_for(at, min_down);
    let (mw, mh) = crate::light::map_size(target, down);
    let map = termarc_render::light::light_map(scene, mw, mh, |x, y| {
        crate::light::texel_unit(at, down, x, y)
    });
    // the GPU stores the map as f16
    let map: Vec<[f32; 3]> = map.iter().map(|t| t.map(f16_round)).collect();
    let texel = |x: i32, y: i32| {
        let x = x.clamp(0, mw as i32 - 1) as u32;
        let y = y.clamp(0, mh as i32 - 1) as u32;
        map[(y * mw + x) as usize]
    };
    let mix3 = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * t);
    let d = down.max(1) as f32;
    let multiply = scene.mode == termarc_render::LightMode::Multiply;
    for y in 0..canvas.h {
        for x in 0..canvas.w {
            let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
            if !inside_clip(at, cx, cy) {
                continue;
            }
            let f = (cx / d - 0.5, cy / d - 0.5);
            let (ix, iy) = (f.0.floor() as i32, f.1.floor() as i32);
            let (tx, ty) = (f.0 - f.0.floor(), f.1 - f.1.floor());
            let top = mix3(texel(ix, iy), texel(ix + 1, iy), tx);
            let bot = mix3(texel(ix, iy + 1), texel(ix + 1, iy + 1), tx);
            let l = mix3(top, bot, ty);
            let i = (y * canvas.w + x) as usize;
            let p = canvas.px[i];
            let out = if multiply {
                [0, 1, 2].map(|c| p[c] * l[c].clamp(0.0, 2.0))
            } else {
                [0, 1, 2].map(|c| p[c] + l[c].max(0.0))
            };
            canvas.px[i] = quantize([out[0].min(1.0), out[1].min(1.0), out[2].min(1.0), p[3]]);
        }
    }
}

/// Round to the nearest f16 value (normal range; light values are small and positive).
fn f16_round(v: f32) -> f32 {
    if v == 0.0 || !v.is_finite() {
        return v;
    }
    let bits = v.to_bits();
    // keep 10 mantissa bits, round to nearest even
    let drop = 13;
    let half = 1u32 << (drop - 1);
    let lsb = (bits >> drop) & 1;
    let r = (bits + half - 1 + lsb) & !((1u32 << drop) - 1);
    f32::from_bits(r)
}

fn draw_pixel_cmd(canvas: &mut Canvas, cmd: &DrawCmd, at: &Placement) {
    let aa = at.aa();
    match cmd {
        DrawCmd::Shape {
            shape,
            color,
            alpha,
        } => {
            if *alpha == 0 {
                return;
            }
            let mut scratch = Vec::new();
            let Some(prim) = shapes::shape_prim(shape, *color, *alpha, at, &mut scratch) else {
                return;
            };
            let rgb = srgb_color(*color);
            let a = f32::from(*alpha) / 255.0;
            let lo = at.to_px(Vec2::new(prim.bounds[0], prim.bounds[1]));
            let hi = at.to_px(Vec2::new(prim.bounds[2], prim.bounds[3]));
            let (x0, x1, y0, y1) = canvas.span((lo.x, lo.y), (hi.x, hi.y));
            for y in y0..y1 {
                for x in x0..x1 {
                    let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                    if !inside_clip(at, cx, cy) {
                        continue;
                    }
                    let u = at.to_units(Vec2::new(cx, cy));
                    let cov = coverage_at(shape.sdf(u), aa, a);
                    if cov > 0.0 {
                        canvas.blend(x, y, [rgb[0] * cov, rgb[1] * cov, rgb[2] * cov, cov]);
                    }
                }
            }
        }
        DrawCmd::Points(points) => {
            for (i, &p) in points.positions.iter().enumerate() {
                let Some(prim) = shapes::point_prim(p, points.size, points.color(i), at) else {
                    continue;
                };
                let r = shapes::point_radius(points.size, aa);
                let rgb = srgb_color(points.color(i));
                let lo = at.to_px(Vec2::new(prim.bounds[0], prim.bounds[1]));
                let hi = at.to_px(Vec2::new(prim.bounds[2], prim.bounds[3]));
                let (x0, x1, y0, y1) = canvas.span((lo.x, lo.y), (hi.x, hi.y));
                for y in y0..y1 {
                    for x in x0..x1 {
                        let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                        if !inside_clip(at, cx, cy) {
                            continue;
                        }
                        let u = at.to_units(Vec2::new(cx, cy));
                        let cov = coverage_at(u.distance(p) - r, aa, 1.0);
                        if cov > 0.0 {
                            canvas.blend(x, y, [rgb[0] * cov, rgb[1] * cov, rgb[2] * cov, cov]);
                        }
                    }
                }
            }
        }
        DrawCmd::Image {
            image,
            dest,
            src,
            sampling,
            ..
        } => {
            let inst = images::image_inst(image, *dest, *src, *sampling, at);
            let lo = at.to_px(Vec2::new(inst.dest[0], inst.dest[1]));
            let hi = at.to_px(Vec2::new(inst.dest[2], inst.dest[3]));
            let (x0, x1, y0, y1) = canvas.span(
                (lo.x.min(hi.x), lo.y.min(hi.y)),
                (lo.x.max(hi.x), lo.y.max(hi.y)),
            );
            image.read(|d| {
                for y in y0..y1 {
                    for x in x0..x1 {
                        let (cx, cy) = (x as f32 + 0.5, y as f32 + 0.5);
                        if !inside_clip(at, cx, cy) {
                            continue;
                        }
                        let u = at.to_units(Vec2::new(cx, cy));
                        let f = (
                            (u.x - inst.dest[0]) / (inst.dest[2] - inst.dest[0]),
                            (u.y - inst.dest[1]) / (inst.dest[3] - inst.dest[1]),
                        );
                        if !(0.0..1.0).contains(&f.0) || !(0.0..1.0).contains(&f.1) {
                            continue;
                        }
                        let t = (
                            inst.src[0] + f.0 * inst.src[2],
                            inst.src[1] + f.1 * inst.src[3],
                        );
                        let c = if inst.tex[2] > 0.5 {
                            bilinear(d, t)
                        } else {
                            let tx = (t.0.floor() as i64).clamp(0, i64::from(d.width()) - 1) as u32;
                            let ty =
                                (t.1.floor() as i64).clamp(0, i64::from(d.height()) - 1) as u32;
                            let p = d.pixel(tx, ty);
                            [
                                srgb_to_linear(f32::from(p[0]) / 255.0),
                                srgb_to_linear(f32::from(p[1]) / 255.0),
                                srgb_to_linear(f32::from(p[2]) / 255.0),
                                f32::from(p[3]) / 255.0,
                            ]
                        };
                        let a = c[3] * inst.tex[3];
                        if a > 0.0 {
                            canvas.blend(x, y, [c[0] * a, c[1] * a, c[2] * a, a]);
                        }
                    }
                }
            });
        }
        _ => {}
    }
}
