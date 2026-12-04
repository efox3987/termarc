//! The CPU renderer: the terminal's 3D and the GPU pass's reference.
//!
//! Each frame it renders the sun's shadow maps, then rasterizes the scene into HDR colour
//! and depth, fills the background, and post-processes. It follows the GPU's rules, so the
//! two agree pixel for pixel within float rounding:
//! - **Clipping:** triangles are clipped to the near and far planes in clip space; x and y
//!   need none, because only on-screen pixels are visited.
//! - **Coverage:** tested at pixel centres with the top-left fill rule. Back faces (clockwise
//!   on screen) are culled; shadow maps draw both faces.
//! - **Depth:** z/w interpolated linearly in screen space, a less-than test, cleared to 1.
//!   Other attributes are interpolated perspective-correctly.
//! - **Textures:** trilinear over the mip chain, at a level from texture density and
//!   distance (not screen derivatives, so the level is exact on both sides). Alpha below 0.5
//!   is cut out.
//! - **Shading:** [`crate::shade`], the same formula as the shader.
//!
//! Work is split across threads: setup by chunks of instances, drawing by bands of rows.
//! Each pixel depends only on the triangles in submission order, so the result is the same
//! however many threads run.

use crate::post;
use crate::shade::{Shading, Surface};
use crate::{Instance, Mat4, Quality, Scene3D, Vec3, Vec4};

/// A colour and depth target, reusable across frames.
#[derive(Clone, Debug, Default)]
pub struct Target {
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
    /// Linear RGB per pixel, row-major: HDR while drawing, display-ready (0..1) after.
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

    fn reset(&mut self, width: u32, height: u32, fill: [f32; 3]) {
        let n = (width * height) as usize;
        self.width = width;
        self.height = height;
        self.color.clear();
        self.color.resize(n, fill);
        self.depth.clear();
        self.depth.resize(n, 1.0);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cull {
    Back,
    None,
}

#[derive(Clone, Copy, Debug)]
struct ClipVert {
    clip: Vec4,
    world: Vec3,
    normal: Vec3,
    tangent: Vec4,
    uv: [f32; 2],
    density: f32,
}

impl ClipVert {
    fn lerp(&self, o: &ClipVert, t: f32) -> ClipVert {
        ClipVert {
            clip: self.clip.lerp(o.clip, t),
            world: self.world.lerp(o.world, t),
            normal: self.normal.lerp(o.normal, t),
            tangent: self.tangent.lerp(o.tangent, t),
            uv: [
                self.uv[0] + (o.uv[0] - self.uv[0]) * t,
                self.uv[1] + (o.uv[1] - self.uv[1]) * t,
            ],
            density: self.density + (o.density - self.density) * t,
        }
    }
}

/// A triangle ready to rasterize: screen positions, depth, 1/w, and attributes pre-divided
/// by w.
#[derive(Clone, Copy, Debug)]
struct Tri {
    sx: [f32; 3],
    sy: [f32; 3],
    z: [f32; 3],
    inv_w: [f32; 3],
    world: [Vec3; 3],
    normal: [Vec3; 3],
    tangent: [Vec4; 3],
    uv: [[f32; 2]; 3],
    density: [f32; 3],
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

/// Edge function: positive inside a triangle whose vertices are ordered so its area is
/// positive (clockwise on a y-down screen).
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
fn setup(scene: &Scene3D, vp: &Mat4, w: u32, h: u32, cull: Cull, cap: usize) -> Vec<Tri> {
    let frustum = crate::Frustum::of(vp);
    let n = scene.instances.len();
    let work: usize = scene.instances.iter().map(|i| i.mesh.indices.len()).sum();
    let t = threads(cap);
    if t == 1 || work < 30_000 || n < 2 {
        let mut out = Vec::new();
        setup_range(scene, vp, &frustum, w, h, cull, 0..n, &mut out);
        return out;
    }
    let per = n.div_ceil(t);
    let parts: Vec<Vec<Tri>> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..t)
            .map(|k| {
                let range = (k * per).min(n)..((k + 1) * per).min(n);
                let frustum = &frustum;
                s.spawn(move || {
                    let mut out = Vec::new();
                    setup_range(scene, vp, frustum, w, h, cull, range, &mut out);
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

#[allow(clippy::too_many_arguments)]
fn setup_range(
    scene: &Scene3D,
    vp: &Mat4,
    frustum: &crate::Frustum,
    w: u32,
    h: u32,
    cull: Cull,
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
        // shadow maps (both faces) draw what the instance casts
        let mesh = if cull == Cull::None {
            match inst.shadow_mesh() {
                Some(m) => m,
                None => continue,
            }
        } else {
            &inst.mesh
        };
        let model = inst.transform;
        let nm = model.normal_matrix();
        let mvp = vp * model;
        verts.clear();
        let skin = inst.skin_for(mesh);
        verts.extend(mesh.vertices.iter().enumerate().map(|(i, v)| {
            let t = mesh.tangents[i];
            // skinning first (the blended joint matrix), then the instance's transform
            let (pos, normal, tan) = match skin {
                Some(m) => {
                    let s = crate::skin_matrix(m, mesh.joints[i], mesh.weights[i]);
                    let p = s * v.pos.extend(1.0);
                    (
                        Vec3::new(p.x, p.y, p.z),
                        s.transform_vector(v.normal),
                        s.transform_vector(t.xyz()),
                    )
                }
                None => (v.pos, v.normal, t.xyz()),
            };
            ClipVert {
                clip: mvp * pos.extend(1.0),
                world: model.transform_point(pos),
                normal: nm.transform_vector(normal),
                tangent: model.transform_vector(tan).extend(t.w),
                uv: v.uv,
                density: mesh.density[i],
            }
        }));
        for t in mesh.indices.chunks_exact(3) {
            let (a, b, c) = (
                verts[t[0] as usize],
                verts[t[1] as usize],
                verts[t[2] as usize],
            );
            // all outside the near or the far plane: skip
            if (a.clip.z < 0.0 && b.clip.z < 0.0 && c.clip.z < 0.0)
                || (a.clip.z > a.clip.w && b.clip.z > b.clip.w && c.clip.z > c.clip.w)
            {
                continue;
            }
            // all inside both planes (the common case): no clipping
            let inside = |v: &ClipVert| v.clip.z >= 0.0 && v.clip.z <= v.clip.w;
            if inside(&a) && inside(&b) && inside(&c) {
                if let Some(t) = screen_tri([&a, &b, &c], fw, fh, k as u32, cull) {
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
                if let Some(t) =
                    screen_tri([&poly[0], &poly[i], &poly[i + 1]], fw, fh, k as u32, cull)
                {
                    tris.push(t);
                }
            }
        }
    }
}

fn screen_tri(v: [&ClipVert; 3], fw: f32, fh: f32, inst: u32, cull: Cull) -> Option<Tri> {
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
    if area.is_nan() || area == 0.0 || (cull == Cull::Back && area > 0.0) {
        return None;
    }
    // order to positive area
    let order = if area < 0.0 {
        [0usize, 2, 1]
    } else {
        [0, 1, 2]
    };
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
    let tw = |t: Vec4, k: f32| Vec4::new(t.x * k, t.y * k, t.z * k, t.w);
    Some(Tri {
        sx,
        sy,
        z,
        inv_w,
        world: [0, 1, 2].map(|i| vv[i].world * inv_w[i]),
        normal: [0, 1, 2].map(|i| vv[i].normal * inv_w[i]),
        tangent: [0, 1, 2].map(|i| tw(vv[i].tangent, inv_w[i])),
        uv: [0, 1, 2].map(|i| [vv[i].uv[0] * inv_w[i], vv[i].uv[1] * inv_w[i]]),
        density: [0, 1, 2].map(|i| vv[i].density * inv_w[i]),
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

/// Walk the pixels a triangle covers in a band: `f(x, y, index, barycentrics, depth)`.
fn cover(t: &Tri, w: u32, by0: u32, by1: u32, mut f: impl FnMut(u32, u32, usize, [f32; 3], f32)) {
    if t.y1 < by0 || t.y0 >= by1 {
        return;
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
        return;
    }
    let x1 = x1 as u32;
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
            f(x, y, row + x as usize, l, z);
        }
    }
}

/// The surface of instance `inst` at interpolated attributes, or `None` where alpha cuts it
/// out.
pub(crate) fn surface(
    inst: &Instance,
    sh: &Shading,
    uv: [f32; 2],
    geo: Vec3,
    tangent: Vec4,
    density: f32,
    world: Vec3,
) -> Option<Surface> {
    let mat = &inst.material;
    let dist = (world - sh.eye).length();
    let ndv = geo.dot((sh.eye - world) / dist.max(1e-6));
    let lod =
        |t: &crate::MeshTexture| sh.texture_lod(density, t.width.max(t.height) as f32, dist, ndv);
    let base = termarc_light::linear(mat.color);
    let mut albedo = base;
    if let Some(t) = &mat.texture {
        let s = t.sample(uv, lod(t));
        if s[3] < 0.5 {
            return None;
        }
        albedo = [base[0] * s[0], base[1] * s[1], base[2] * s[2]];
    }
    let mut normal = geo;
    if let Some(t) = &mat.normal_map {
        let s = t.sample(uv, lod(t));
        let tn = Vec3::new(s[0] * 2.0 - 1.0, s[1] * 2.0 - 1.0, s[2] * 2.0 - 1.0);
        let tv = tangent.xyz();
        let tt = (tv - geo * geo.dot(tv)).normalize();
        let bt = geo.cross(tt) * tangent.w;
        let n = (tt * tn.x + bt * tn.y + geo * tn.z).normalize();
        if n.is_finite() && n.length_sq() > 0.5 {
            normal = n;
        }
    }
    let (mut ao, mut rough, mut metal) = (1.0, mat.roughness, mat.metallic);
    if let Some(t) = &mat.arm {
        let s = t.sample(uv, lod(t));
        ao = s[0];
        rough *= s[1];
        metal *= s[2];
    }
    let e = termarc_light::linear(mat.emissive);
    Some(Surface {
        albedo,
        normal,
        geo_normal: geo,
        roughness: rough,
        metallic: metal,
        ao,
        emissive: e.map(|v| v * mat.emissive_strength),
    })
}

fn draw_band(band: Band<'_>, w: u32, tris: &[Tri], insts: &[Instance], sh: &Shading) {
    let rows = (band.depth.len() as u32) / w.max(1);
    let (by0, by1) = (band.y0, band.y0 + rows);
    for t in tris {
        let inst = &insts[t.inst as usize];
        let mat = &inst.material;
        cover(t, w, by0, by1, |x, y, i, l, z| {
            // less-than, with NaN failing like the GPU's compare
            if z.partial_cmp(&band.depth[i]) != Some(std::cmp::Ordering::Less) || z < 0.0 {
                return;
            }
            let iw = l[0] * t.inv_w[0] + l[1] * t.inv_w[1] + l[2] * t.inv_w[2];
            let k = 1.0 / iw;
            let uv = [
                (l[0] * t.uv[0][0] + l[1] * t.uv[1][0] + l[2] * t.uv[2][0]) * k,
                (l[0] * t.uv[0][1] + l[1] * t.uv[1][1] + l[2] * t.uv[2][1]) * k,
            ];
            let world = (t.world[0] * l[0] + t.world[1] * l[1] + t.world[2] * l[2]) * k;
            let density = (l[0] * t.density[0] + l[1] * t.density[1] + l[2] * t.density[2]) * k;
            if mat.unlit {
                let mut c = termarc_light::linear(mat.color);
                if let Some(tex) = &mat.texture {
                    let dist = (world - sh.eye).length();
                    let lod = sh.texture_lod(density, tex.width.max(tex.height) as f32, dist, 1.0);
                    let s = tex.sample(uv, lod);
                    if s[3] < 0.5 {
                        return;
                    }
                    c = [c[0] * s[0], c[1] * s[1], c[2] * s[2]];
                }
                band.depth[i] = z;
                band.color[i] = c;
                return;
            }
            let geo =
                ((t.normal[0] * l[0] + t.normal[1] * l[1] + t.normal[2] * l[2]) * k).normalize();
            let tg = t.tangent;
            let tangent = Vec4::new(
                (tg[0].x * l[0] + tg[1].x * l[1] + tg[2].x * l[2]) * k,
                (tg[0].y * l[0] + tg[1].y * l[1] + tg[2].y * l[2]) * k,
                (tg[0].z * l[0] + tg[1].z * l[1] + tg[2].z * l[2]) * k,
                if tg[0].w >= 0.0 { 1.0 } else { -1.0 },
            );
            let Some(s) = surface(inst, sh, uv, geo, tangent, density, world) else {
                return;
            };
            let vis = sh.sun_visibility(world, geo);
            let lit = sh.light(&s, world, vis);
            band.depth[i] = z;
            band.color[i] = sh.atmosphere(lit, world, x, y);
        });
    }
}

/// Draw `tris` into `target` in row bands on up to `bands` threads.
fn draw_all(target: &mut Target, tris: &[Tri], insts: &[Instance], sh: &Shading, bands: usize) {
    let (w, h) = (target.width, target.height);
    if bands <= 1 {
        draw_band(
            Band {
                y0: 0,
                color: &mut target.color,
                depth: &mut target.depth,
            },
            w,
            tris,
            insts,
            sh,
        );
        return;
    }
    let rows_per = (h as usize).div_ceil(bands);
    let chunk = rows_per * w as usize;
    std::thread::scope(|s| {
        for (k, (color, depth)) in target
            .color
            .chunks_mut(chunk)
            .zip(target.depth.chunks_mut(chunk))
            .enumerate()
        {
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

/// Render `scene` into `target` at `width` × `height`: display-ready linear colour, plus
/// depth.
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
    let sh = Shading::of(scene, w, h);
    render_hdr(scene, &sh, w, h, target, max_threads);
    finish(scene, w, h, &mut target.color);
}

/// The HDR pass alone (no post-processing), with the given view constants.
pub fn render_hdr(
    scene: &Scene3D,
    sh: &Shading,
    w: u32,
    h: u32,
    target: &mut Target,
    max_threads: usize,
) {
    target.reset(w, h, sh.sky);
    let vp = scene.camera.view_projection(w as f32 / h as f32);
    let tris = setup(scene, &vp, w, h, Cull::Back, max_threads);
    let pixels = (w * h) as usize;
    // bands pay off with many pixels, or many triangles even on a small target
    let bands = if (pixels < 40_000 && tris.len() < 20_000) || tris.len() < 64 {
        1
    } else {
        threads(max_threads).min(h as usize)
    };
    draw_all(target, &tris, &scene.instances, sh, bands);
    // the background behind everything
    if sh.environment.is_some() {
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) as usize;
                if target.depth[i] >= 1.0 {
                    target.color[i] = sh.background(sh.ray(x, y, w, h));
                }
            }
        }
    }
}

/// Post-process HDR `color` in place (bloom, exposure, tone mapping, grade, clamp).
pub fn finish(scene: &Scene3D, w: u32, h: u32, color: &mut [[f32; 3]]) {
    let p = &scene.post;
    let levels = if p.bloom > 0.0 && scene.quality == Quality::Full {
        post::bloom_chain(color, w, h, p)
    } else {
        Vec::new()
    };
    let tint = termarc_light::linear(p.tint);
    for y in 0..h {
        for x in 0..w {
            let i = (y * w + x) as usize;
            let b = post::bloom_at(&levels, x, y, w, h);
            color[i] = post::finish(color[i], b, p, tint);
        }
    }
}

/// Render `scene` at `width` × `height`: display-ready linear RGB per pixel, row-major.
pub fn render(scene: &Scene3D, width: u32, height: u32) -> Vec<[f32; 3]> {
    let mut t = Target::default();
    render_into(scene, width, height, &mut t);
    t.color
}

/// A depth map of `scene` from `view_proj` at `res` × `res`: both faces, no shading (shadow
/// maps).
pub fn depth_map(scene: &Scene3D, view_proj: &Mat4, res: u32) -> Vec<f32> {
    let tris = setup(scene, view_proj, res, res, Cull::None, usize::MAX);
    let mut depth = vec![1.0f32; (res * res) as usize];
    let bands = if tris.len() < 2_000 {
        1
    } else {
        threads(usize::MAX).min(res as usize)
    };
    let rows_per = (res as usize).div_ceil(bands);
    std::thread::scope(|s| {
        for (k, d) in depth.chunks_mut(rows_per * res as usize).enumerate() {
            let tris = &tris;
            s.spawn(move || {
                let by0 = (k * rows_per) as u32;
                let by1 = by0 + (d.len() as u32) / res;
                for t in tris {
                    cover(t, res, by0, by1, |_, _, i, _, z| {
                        if z.partial_cmp(&d[i]) == Some(std::cmp::Ordering::Less) && z >= 0.0 {
                            d[i] = z;
                        }
                    });
                }
            });
        }
    });
    depth
}

/// Triangles that would be rasterized (after culling and clipping), for statistics.
pub fn visible_triangles(scene: &Scene3D, width: u32, height: u32) -> usize {
    let (w, h) = (width.max(1), height.max(1));
    let vp = scene.camera.view_projection(w as f32 / h as f32);
    setup(scene, &vp, w, h, Cull::Back, usize::MAX).len()
}
