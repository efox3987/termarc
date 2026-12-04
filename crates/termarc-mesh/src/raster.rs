//! The CPU rasterizer: the terminal's 3D renderer and the GPU pass's reference.
//!
//! It follows the GPU's rules so the two agree pixel for pixel, within float rounding at
//! triangle edges:
//! - Triangles are clipped to the near and far planes in clip space; x and y need no
//!   clipping, because only on-screen pixels are visited.
//! - Coverage is tested at pixel centres with the top-left fill rule, so shared edges are
//!   drawn exactly once.
//! - Back faces (clockwise on screen) are culled.
//! - Depth is z/w interpolated linearly in screen space, with a less-than test and a clear
//!   to 1. Other attributes are interpolated perspective-correctly.
//! - Texels are fetched nearest with repeat wrapping; alpha below 0.5 is cut out.
//! - Shading is [`Shading::shade`], the same formula as the shader.
//!
//! Rows are split into bands drawn on separate threads. Each pixel depends only on the
//! triangles in submission order, so the result is identical however many threads run.

use crate::{Instance, Scene3D, Shading, Vec3, Vec4};

/// A colour and depth target, reusable across frames.
#[derive(Clone, Debug, Default)]
pub struct Target {
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
    /// Linear RGB per pixel, row-major.
    pub color: Vec<[f32; 3]>,
    /// Depth per pixel (1 = far / empty).
    pub depth: Vec<f32>,
}

impl Target {
    /// A target, cleared.
    pub fn new(width: u32, height: u32) -> Target {
        let n = (width * height) as usize;
        Target {
            width,
            height,
            color: vec![[0.0; 3]; n],
            depth: vec![1.0; n],
        }
    }

    fn reset(&mut self, width: u32, height: u32, sky: [f32; 3]) {
        let n = (width * height) as usize;
        self.width = width;
        self.height = height;
        self.color.clear();
        self.color.resize(n, sky);
        self.depth.clear();
        self.depth.resize(n, 1.0);
    }
}

#[derive(Clone, Copy, Debug)]
struct ClipVert {
    clip: Vec4,
    world: Vec3,
    normal: Vec3,
    uv: [f32; 2],
}

impl ClipVert {
    fn lerp(&self, o: &ClipVert, t: f32) -> ClipVert {
        ClipVert {
            clip: self.clip.lerp(o.clip, t),
            world: self.world.lerp(o.world, t),
            normal: self.normal.lerp(o.normal, t),
            uv: [
                self.uv[0] + (o.uv[0] - self.uv[0]) * t,
                self.uv[1] + (o.uv[1] - self.uv[1]) * t,
            ],
        }
    }
}

/// A triangle ready to rasterize: screen positions, depth, 1/w and attributes pre-divided
/// by w.
#[derive(Clone, Copy, Debug)]
struct Tri {
    sx: [f32; 3],
    sy: [f32; 3],
    z: [f32; 3],
    inv_w: [f32; 3],
    /// world / w, normal / w, uv / w per vertex.
    world: [Vec3; 3],
    normal: [Vec3; 3],
    uv: [[f32; 2]; 3],
    inst: u32,
    /// Rows covered (inclusive).
    y0: u32,
    y1: u32,
}

/// Clip a polygon against `dist(v) >= 0` (Sutherland–Hodgman).
fn clip_poly(poly: &[ClipVert], out: &mut Vec<ClipVert>, dist: impl Fn(&ClipVert) -> f32) {
    out.clear();
    for i in 0..poly.len() {
        let a = &poly[i];
        let b = &poly[(i + 1) % poly.len()];
        let (da, db) = (dist(a), dist(b));
        if da >= 0.0 {
            out.push(*a);
        }
        if (da >= 0.0) != (db >= 0.0) {
            out.push(a.lerp(b, da / (da - db)));
        }
    }
}

/// Edge function: positive when `p` is to the right of a→b on a y-down screen... i.e. inside
/// a triangle whose vertices are ordered so its area is positive.
fn edge(ax: f32, ay: f32, bx: f32, by: f32, px: f32, py: f32) -> f32 {
    (bx - ax) * (py - ay) - (by - ay) * (px - ax)
}

/// Whether the edge a→b is a top or left edge (for the fill rule), for positive-area order.
fn top_left(ax: f32, ay: f32, bx: f32, by: f32) -> bool {
    let (dx, dy) = (bx - ax, by - ay);
    (dy == 0.0 && dx > 0.0) || dy < 0.0
}

fn threads(cap: usize) -> usize {
    std::thread::available_parallelism()
        .map_or(1, |n| n.get())
        .min(16)
        .min(cap.max(1))
}

/// Screen triangles of every instance, in submission order. Large scenes are set up on
/// several threads (chunks of instances, joined in order, so the result is the same).
fn setup(scene: &Scene3D, w: u32, h: u32, cap: usize) -> Vec<Tri> {
    let aspect = w as f32 / h as f32;
    let vp = scene.camera.view_projection(aspect);
    let frustum = crate::Frustum::of(&vp);
    let n = scene.instances.len();
    let work: usize = scene.instances.iter().map(|i| i.mesh.indices.len()).sum();
    let t = threads(cap);
    if t == 1 || work < 30_000 || n < 2 {
        let mut out = Vec::new();
        setup_range(scene, &vp, &frustum, w, h, 0..n, &mut out);
        return out;
    }
    let per = n.div_ceil(t);
    let parts: Vec<Vec<Tri>> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..t)
            .map(|k| {
                let range = (k * per).min(n)..((k + 1) * per).min(n);
                let (vp, frustum) = (&vp, &frustum);
                s.spawn(move || {
                    let mut out = Vec::new();
                    setup_range(scene, vp, frustum, w, h, range, &mut out);
                    out
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| h.join().expect("setup thread"))
            .collect()
    });
    let mut out = Vec::with_capacity(parts.iter().map(Vec::len).sum());
    for p in parts {
        out.extend(p);
    }
    out
}

fn setup_range(
    scene: &Scene3D,
    vp: &crate::Mat4,
    frustum: &crate::Frustum,
    w: u32,
    h: u32,
    range: std::ops::Range<usize>,
    tris: &mut Vec<Tri>,
) {
    let (fw, fh) = (w as f32, h as f32);
    let vp = *vp;
    let mut poly = Vec::with_capacity(8);
    let mut tmp = Vec::with_capacity(8);
    let mut verts: Vec<ClipVert> = Vec::new();
    for k in range {
        let inst = &scene.instances[k];
        if !frustum.instance_visible(inst) {
            continue;
        }
        let model = inst.transform;
        let nm = model.normal_matrix();
        let mvp = vp * model;
        verts.clear();
        verts.extend(inst.mesh.vertices.iter().map(|v| ClipVert {
            clip: mvp * v.pos.extend(1.0),
            world: model.transform_point(v.pos),
            normal: nm.transform_vector(v.normal),
            uv: v.uv,
        }));
        for t in inst.mesh.indices.chunks_exact(3) {
            let (a, b, c) = (
                verts[t[0] as usize],
                verts[t[1] as usize],
                verts[t[2] as usize],
            );
            // trivially outside the near or far plane together: skip
            if (a.clip.z < 0.0 && b.clip.z < 0.0 && c.clip.z < 0.0)
                || (a.clip.z > a.clip.w && b.clip.z > b.clip.w && c.clip.z > c.clip.w)
            {
                continue;
            }
            // all three inside both planes (the common case): no clipping
            let inside = |v: &ClipVert| v.clip.z >= 0.0 && v.clip.z <= v.clip.w;
            if inside(&a) && inside(&b) && inside(&c) {
                if let Some(t) = screen_tri([&a, &b, &c], fw, fh, k as u32) {
                    tris.push(t);
                }
                continue;
            }
            poly.clear();
            poly.extend_from_slice(&[a, b, c]);
            clip_poly(&poly, &mut tmp, |v| v.clip.z);
            clip_poly(&tmp, &mut poly, |v| v.clip.w - v.clip.z);
            if poly.len() < 3 {
                continue;
            }
            for i in 1..poly.len() - 1 {
                if let Some(t) = screen_tri([&poly[0], &poly[i], &poly[i + 1]], fw, fh, k as u32) {
                    tris.push(t);
                }
            }
        }
    }
}

fn screen_tri(v: [&ClipVert; 3], fw: f32, fh: f32, inst: u32) -> Option<Tri> {
    let mut sx = [0.0; 3];
    let mut sy = [0.0; 3];
    let mut z = [0.0; 3];
    let mut inv_w = [0.0; 3];
    for i in 0..3 {
        let c = v[i].clip;
        if c.w <= 0.0 {
            return None;
        }
        let iw = 1.0 / c.w;
        inv_w[i] = iw;
        sx[i] = (c.x * iw * 0.5 + 0.5) * fw;
        sy[i] = (0.5 - c.y * iw * 0.5) * fh;
        z[i] = c.z * iw;
    }
    let area = edge(sx[0], sy[0], sx[1], sy[1], sx[2], sy[2]);
    // counter-clockwise in NDC (y up) is negative here (y down): those are the fronts
    if area.is_nan() || area >= 0.0 {
        return None;
    }
    // reorder to positive area: swap vertices 1 and 2
    let order = [0usize, 2, 1];
    let pick = |a: [f32; 3]| [a[order[0]], a[order[1]], a[order[2]]];
    let (sx, sy, z, inv_w) = (pick(sx), pick(sy), pick(z), pick(inv_w));
    let vv = [v[order[0]], v[order[1]], v[order[2]]];
    let lo = sy[0].min(sy[1]).min(sy[2]);
    let hi = sy[0].max(sy[1]).max(sy[2]);
    if hi < 0.5 || lo > fh - 0.5 || !lo.is_finite() || !hi.is_finite() {
        return None;
    }
    let y0 = (lo - 0.5).ceil().max(0.0) as u32;
    let y1 = ((hi - 0.5).floor().min(fh - 1.0)).max(0.0) as u32;
    Some(Tri {
        sx,
        sy,
        z,
        inv_w,
        world: [0, 1, 2].map(|i| vv[i].world * inv_w[i]),
        normal: [0, 1, 2].map(|i| vv[i].normal * inv_w[i]),
        uv: [0, 1, 2].map(|i| [vv[i].uv[0] * inv_w[i], vv[i].uv[1] * inv_w[i]]),
        inst,
        y0,
        y1,
    })
}

struct Band<'a> {
    y0: u32,
    color: &'a mut [[f32; 3]],
    depth: &'a mut [f32],
}

fn draw_band(band: Band<'_>, w: u32, tris: &[Tri], insts: &[Instance], sh: &Shading) {
    let rows = (band.depth.len() as u32) / w.max(1);
    let (by0, by1) = (band.y0, band.y0 + rows);
    for t in tris {
        if t.y1 < by0 || t.y0 >= by1 {
            continue;
        }
        let area = edge(t.sx[0], t.sy[0], t.sx[1], t.sy[1], t.sx[2], t.sy[2]);
        let inv_area = 1.0 / area;
        let edges = [(1usize, 2usize), (2, 0), (0, 1)];
        let tl = edges.map(|(a, b)| top_left(t.sx[a], t.sy[a], t.sx[b], t.sy[b]));
        let lo_x = t.sx[0].min(t.sx[1]).min(t.sx[2]);
        let hi_x = t.sx[0].max(t.sx[1]).max(t.sx[2]);
        let x0 = (lo_x - 0.5).ceil().max(0.0) as u32;
        let x1 = ((hi_x - 0.5).floor().min(w as f32 - 1.0)).max(-1.0);
        if x1 < 0.0 {
            continue;
        }
        let x1 = x1 as u32;
        let inst = &insts[t.inst as usize];
        let mat = &inst.material;
        let base = termarc_light::linear(mat.color);
        for y in t.y0.max(by0)..=t.y1.min(by1 - 1) {
            let py = y as f32 + 0.5;
            let row = ((y - by0) * w) as usize;
            for x in x0..=x1 {
                let px = x as f32 + 0.5;
                let mut l = [0.0f32; 3];
                let mut inside = true;
                for (k, &(a, b)) in edges.iter().enumerate() {
                    let e = edge(t.sx[a], t.sy[a], t.sx[b], t.sy[b], px, py);
                    if e < 0.0 || (e == 0.0 && !tl[k]) {
                        inside = false;
                        break;
                    }
                    l[k] = e * inv_area;
                }
                if !inside {
                    continue;
                }
                let z = l[0] * t.z[0] + l[1] * t.z[1] + l[2] * t.z[2];
                let i = row + x as usize;
                // less-than, with NaN failing like the GPU's compare
                if z.partial_cmp(&band.depth[i]) != Some(std::cmp::Ordering::Less) || z < 0.0 {
                    continue;
                }
                let iw = l[0] * t.inv_w[0] + l[1] * t.inv_w[1] + l[2] * t.inv_w[2];
                let k = 1.0 / iw;
                let uv = [
                    (l[0] * t.uv[0][0] + l[1] * t.uv[1][0] + l[2] * t.uv[2][0]) * k,
                    (l[0] * t.uv[0][1] + l[1] * t.uv[1][1] + l[2] * t.uv[2][1]) * k,
                ];
                let mut albedo = base;
                if let Some(tex) = &mat.texture {
                    let s = tex.sample(uv);
                    if s[3] < 0.5 {
                        continue;
                    }
                    albedo = [albedo[0] * s[0], albedo[1] * s[1], albedo[2] * s[2]];
                }
                let n = (t.normal[0] * l[0] + t.normal[1] * l[1] + t.normal[2] * l[2]) * k;
                let wp = (t.world[0] * l[0] + t.world[1] * l[1] + t.world[2] * l[2]) * k;
                band.depth[i] = z;
                band.color[i] = sh.shade(albedo, n.normalize(), wp, mat.unlit);
            }
        }
    }
}

/// Render `scene` into `target` at `width` × `height` (linear colour).
pub fn render_into(scene: &Scene3D, width: u32, height: u32, target: &mut Target) {
    render_threads(scene, width, height, target, usize::MAX);
}

/// As [`render_into`], on at most `max_threads` threads. The result never depends on the
/// thread count.
pub fn render_threads(
    scene: &Scene3D,
    width: u32,
    height: u32,
    target: &mut Target,
    max_threads: usize,
) {
    let (w, h) = (width.max(1), height.max(1));
    target.reset(w, h, termarc_light::linear(scene.sky));
    let tris = setup(scene, w, h, max_threads);
    let sh = Shading::of(scene);
    let pixels = (w * h) as usize;
    // bands pay off with many pixels, or many triangles even on a small target
    let threads = if (pixels < 40_000 && tris.len() < 20_000) || tris.len() < 64 {
        1
    } else {
        threads(max_threads).min(h as usize)
    };
    let rows_per = (h as usize).div_ceil(threads);
    let insts = &scene.instances;
    if threads == 1 {
        draw_band(
            Band {
                y0: 0,
                color: &mut target.color,
                depth: &mut target.depth,
            },
            w,
            &tris,
            insts,
            &sh,
        );
        return;
    }
    let chunk = rows_per * w as usize;
    std::thread::scope(|s| {
        for (k, (color, depth)) in target
            .color
            .chunks_mut(chunk)
            .zip(target.depth.chunks_mut(chunk))
            .enumerate()
        {
            let tris = &tris;
            let sh = &sh;
            s.spawn(move || {
                draw_band(
                    Band {
                        y0: (k * rows_per) as u32,
                        color,
                        depth,
                    },
                    w,
                    tris,
                    insts,
                    sh,
                );
            });
        }
    });
}

/// Render `scene` at `width` × `height`: linear RGB per pixel, row-major.
pub fn render(scene: &Scene3D, width: u32, height: u32) -> Vec<[f32; 3]> {
    let mut t = Target::default();
    render_into(scene, width, height, &mut t);
    t.color
}

/// Triangles that would be rasterized (after culling and clipping), for statistics.
pub fn visible_triangles(scene: &Scene3D, width: u32, height: u32) -> usize {
    setup(scene, width.max(1), height.max(1), usize::MAX).len()
}
