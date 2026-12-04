//! 3D meshes for termarc.
//!
//! A [`Scene3D`] is plain data, which games build each frame and draw with
//! `Layer::scene3d`:
//! - shared [`Mesh`]es and [`MeshTexture`]s
//! - [`Instance`]s: a mesh, a PBR [`Material`] and a transform
//! - a [`Camera3`]
//! - lights: a [`Sun`] with cascaded shadows, [`PointLight`]s, an [`Environment`] (image-based
//!   lighting from an HDRI)
//! - height [`Fog3`] with light shafts, and [`Post`]-processing (bloom, exposure, tone
//!   mapping, a colour grade)
//!
//! It is drawn in one of two ways:
//! - **GPU:** a depth-buffered, instanced pass (`termarc-gpu`).
//! - **Elsewhere:** [`raster::render`], a CPU renderer that does the same arithmetic: the
//!   same coverage rules, texture filtering, shading, shadows, fog and post-processing. It
//!   draws the terminal's half-blocks and is the oracle the GPU pass is tested against.
//!
//! Axes match the rest of termarc's 3D: right-handed, x east, y north, **z up**.

pub mod anim;
pub mod assets;
pub mod env;
pub mod hdr;
pub mod lod;
pub mod model;
pub mod post;
pub mod prims;
pub mod raster;
pub mod rig;
pub mod shade;
pub mod shadow;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub use anim::{Animator, BakedAnim, Clip, Pose, Skeleton, Skinning};
pub use env::Environment;
pub use shade::Shading;
pub use termarc_core::{Color, Mat4, Quat, Vec3, Vec4};

static IDS: AtomicU64 = AtomicU64::new(1);

fn next_id() -> u64 {
    IDS.fetch_add(1, Ordering::Relaxed)
}

/// Per-vertex joints and weights.
type SkinData = (Vec<[u16; 4]>, Vec<[f32; 4]>);

/// One vertex.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vertex {
    /// Position.
    pub pos: Vec3,
    /// Normal (unit).
    pub normal: Vec3,
    /// Texture coordinates (repeat beyond 0..1).
    pub uv: [f32; 2],
}

/// An indexed triangle mesh. Immutable once built; share it with `Arc`. Front faces wind
/// counter-clockwise seen from outside.
#[derive(Debug)]
pub struct Mesh {
    id: u64,
    /// Vertices.
    pub vertices: Vec<Vertex>,
    /// Triangles, three indices each.
    pub indices: Vec<u32>,
    /// Per-vertex tangents (xyz, and w = ±1 for the bitangent's handedness), derived from
    /// the UVs unless given.
    pub tangents: Vec<Vec4>,
    /// Per-vertex texture density: UV units per world unit (for picking mip levels).
    pub density: Vec<f32>,
    /// Per-vertex skin joints (empty for rigid meshes).
    pub joints: Vec<[u16; 4]>,
    /// Per-vertex skin weights, summing to 1 (empty for rigid meshes).
    pub weights: Vec<[f32; 4]>,
    /// Axis-aligned bounds (min, max).
    pub bounds: (Vec3, Vec3),
}

impl Mesh {
    /// A mesh (indices out of range are dropped with their triangle). Tangents and texture
    /// density are derived from the UVs.
    pub fn new(vertices: Vec<Vertex>, indices: Vec<u32>) -> Arc<Mesh> {
        Mesh::build(vertices, indices, None, None)
    }

    /// A mesh with its own tangents (from a model file).
    pub fn with_tangents(
        vertices: Vec<Vertex>,
        indices: Vec<u32>,
        tangents: Vec<Vec4>,
    ) -> Arc<Mesh> {
        Mesh::build(vertices, indices, Some(tangents), None)
    }

    /// A skinned mesh: up to four joints per vertex with weights (normalised to sum to 1; a
    /// vertex with no weight follows joint 0). Tangents are derived unless given.
    pub fn skinned(
        vertices: Vec<Vertex>,
        indices: Vec<u32>,
        joints: Vec<[u16; 4]>,
        weights: Vec<[f32; 4]>,
        tangents: Option<Vec<Vec4>>,
    ) -> Arc<Mesh> {
        Mesh::build(vertices, indices, tangents, Some((joints, weights)))
    }

    /// Whether the mesh is skinned.
    pub fn is_skinned(&self) -> bool {
        !self.joints.is_empty()
    }

    /// The highest joint index any vertex uses, plus one.
    pub fn joint_count(&self) -> usize {
        self.joints
            .iter()
            .zip(&self.weights)
            .flat_map(|(j, w)| {
                (0..4)
                    .filter(|&k| w[k] > 0.0)
                    .map(move |k| j[k] as usize + 1)
            })
            .max()
            .unwrap_or(0)
    }

    fn build(
        vertices: Vec<Vertex>,
        indices: Vec<u32>,
        tangents: Option<Vec<Vec4>>,
        skin: Option<SkinData>,
    ) -> Arc<Mesh> {
        let n = vertices.len() as u32;
        let indices: Vec<u32> = indices
            .chunks_exact(3)
            .filter(|t| t.iter().all(|&i| i < n))
            .flatten()
            .copied()
            .collect();
        let mut lo = Vec3::splat(f32::INFINITY);
        let mut hi = Vec3::splat(f32::NEG_INFINITY);
        for v in &vertices {
            lo = lo.min(v.pos);
            hi = hi.max(v.pos);
        }
        if vertices.is_empty() {
            lo = Vec3::ZERO;
            hi = Vec3::ZERO;
        }
        let (derived, density) = derive_tangents(&vertices, &indices);
        let tangents = match tangents {
            Some(t) if t.len() == vertices.len() => t,
            _ => derived,
        };
        let (joints, weights) = match skin {
            Some((mut j, mut w)) => {
                j.resize(vertices.len(), [0; 4]);
                w.resize(vertices.len(), [0.0; 4]);
                for (wv, jv) in w.iter_mut().zip(j.iter_mut()) {
                    for x in wv.iter_mut() {
                        if !x.is_finite() || *x < 0.0 {
                            *x = 0.0;
                        }
                    }
                    let sum: f32 = wv.iter().sum();
                    if sum > 0.0 {
                        for x in wv.iter_mut() {
                            *x /= sum;
                        }
                    } else {
                        *wv = [1.0, 0.0, 0.0, 0.0];
                        *jv = [0; 4];
                    }
                }
                (j, w)
            }
            None => (Vec::new(), Vec::new()),
        };
        Arc::new(Mesh {
            id: next_id(),
            vertices,
            indices,
            tangents,
            density,
            joints,
            weights,
            bounds: (lo, hi),
        })
    }

    /// A process-unique id (GPU caches key on it).
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Triangles.
    pub fn triangles(&self) -> usize {
        self.indices.len() / 3
    }
}

/// Tangents from UV gradients (accumulated per vertex, orthogonalised against the normal),
/// and the texture density per vertex (the square root of UV area over world area,
/// averaged).
fn derive_tangents(vs: &[Vertex], is: &[u32]) -> (Vec<Vec4>, Vec<f32>) {
    let mut tan = vec![Vec3::ZERO; vs.len()];
    let mut bit = vec![Vec3::ZERO; vs.len()];
    let mut dens = vec![(0.0f32, 0.0f32); vs.len()];
    for t in is.chunks_exact(3) {
        let (a, b, c) = (&vs[t[0] as usize], &vs[t[1] as usize], &vs[t[2] as usize]);
        let e1 = b.pos - a.pos;
        let e2 = c.pos - a.pos;
        let (du1, dv1) = (b.uv[0] - a.uv[0], b.uv[1] - a.uv[1]);
        let (du2, dv2) = (c.uv[0] - a.uv[0], c.uv[1] - a.uv[1]);
        let det = du1 * dv2 - du2 * dv1;
        let world_area = e1.cross(e2).length();
        if world_area > 0.0 {
            let d = (det.abs() / world_area).sqrt();
            for &i in t {
                let e = &mut dens[i as usize];
                e.0 += d * world_area;
                e.1 += world_area;
            }
        }
        if det.abs() < 1e-12 {
            continue;
        }
        let r = 1.0 / det;
        let tv = (e1 * dv2 - e2 * dv1) * r;
        let bv = (e2 * du1 - e1 * du2) * r;
        for &i in t {
            tan[i as usize] += tv;
            bit[i as usize] += bv;
        }
    }
    let tangents = vs
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let n = v.normal;
            let mut t = tan[i] - n * n.dot(tan[i]);
            if t.length_sq() < 1e-12 {
                // any vector perpendicular to the normal
                let a = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
                t = a - n * n.dot(a);
            }
            let t = t.normalize();
            // glTF / OpenGL normal maps: tangent-space +y is "up" in the image, i.e. −v for
            // top-left UVs, so the bitangent (cross(n, t) · w) follows −dP/dv
            let w = if n.cross(t).dot(bit[i]) > 0.0 {
                -1.0
            } else {
                1.0
            };
            t.extend(w)
        })
        .collect();
    let density = dens
        .iter()
        .map(|&(s, a)| if a > 0.0 { s / a } else { 1.0 })
        .collect();
    (tangents, density)
}

/// How a texture's colour channels are encoded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorSpace {
    /// sRGB-encoded colour (albedo, emissive).
    Srgb,
    /// Linear data (normal maps, AO/roughness/metal).
    Linear,
}

/// An RGBA8 texture with a mip chain. Immutable once built; share it with `Arc`.
#[derive(Debug)]
pub struct MeshTexture {
    id: u64,
    /// Width of level 0.
    pub width: u32,
    /// Height of level 0.
    pub height: u32,
    /// How the colour channels are encoded.
    pub space: ColorSpace,
    /// Level 0's texels, row-major RGBA (alpha is linear).
    pub rgba: Vec<u8>,
    /// Every level from 0 (full size) down to 1×1: (width, height, RGBA).
    pub mips: Vec<(u32, u32, Vec<u8>)>,
    /// Some texel's alpha is below 128, so samples can be cut out. Without one, no sample
    /// can drop below 0.5 (filtering only averages), and renderers may skip the test.
    pub cutout: bool,
}

/// The sRGB → linear table for 8-bit values (the decode both renderers use).
pub fn srgb_lut() -> &'static [f32; 256] {
    static LUT: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    LUT.get_or_init(|| std::array::from_fn(|i| termarc_light::srgb_to_linear(i as f32 / 255.0)))
}

fn linear_to_srgb_u8(l: f32) -> u8 {
    let l = l.clamp(0.0, 1.0);
    let s = if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

impl MeshTexture {
    /// An sRGB colour texture (`rgba` is padded or cut to width × height × 4).
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Arc<MeshTexture> {
        MeshTexture::with_space(width, height, rgba, ColorSpace::Srgb)
    }

    /// A linear data texture (normal map, AO/roughness/metal).
    pub fn new_linear(width: u32, height: u32, rgba: Vec<u8>) -> Arc<MeshTexture> {
        MeshTexture::with_space(width, height, rgba, ColorSpace::Linear)
    }

    /// A texture in `space`, with its mip chain built by 2×2 box filtering (colour averaged in
    /// linear light for sRGB textures).
    pub fn with_space(
        width: u32,
        height: u32,
        mut rgba: Vec<u8>,
        space: ColorSpace,
    ) -> Arc<MeshTexture> {
        let (w, h) = (width.max(1), height.max(1));
        rgba.resize((w * h * 4) as usize, 255);
        let mut mips = vec![(w, h, rgba.clone())];
        let lut = srgb_lut();
        while let Some((pw, ph, prev)) = mips.last() {
            if *pw == 1 && *ph == 1 {
                break;
            }
            let (nw, nh) = ((pw / 2).max(1), (ph / 2).max(1));
            let mut next = Vec::with_capacity((nw * nh * 4) as usize);
            for y in 0..nh {
                for x in 0..nw {
                    let mut acc = [0.0f32; 4];
                    for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                        let sx = (x * 2 + dx).min(pw - 1);
                        let sy = (y * 2 + dy).min(ph - 1);
                        let i = ((sy * pw + sx) * 4) as usize;
                        for c in 0..4 {
                            let v = prev[i + c];
                            acc[c] += if c < 3 && space == ColorSpace::Srgb {
                                lut[v as usize]
                            } else {
                                f32::from(v) / 255.0
                            };
                        }
                    }
                    for (c, a) in acc.iter().enumerate() {
                        let m = a * 0.25;
                        next.push(if c < 3 && space == ColorSpace::Srgb {
                            linear_to_srgb_u8(m)
                        } else {
                            (m * 255.0).round() as u8
                        });
                    }
                }
            }
            mips.push((nw, nh, next));
        }
        let cutout = rgba.chunks_exact(4).any(|p| p[3] < 128);
        Arc::new(MeshTexture {
            id: next_id(),
            width: w,
            height: h,
            space,
            rgba,
            mips,
            cutout,
        })
    }

    /// An sRGB texture from a function of the texel.
    pub fn from_fn(width: u32, height: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Arc<MeshTexture> {
        MeshTexture::with_space(width, height, texels(width, height, f), ColorSpace::Srgb)
    }

    /// A linear texture from a function of the texel.
    pub fn from_fn_linear(
        width: u32,
        height: u32,
        f: impl Fn(u32, u32) -> [u8; 4],
    ) -> Arc<MeshTexture> {
        MeshTexture::with_space(width, height, texels(width, height, f), ColorSpace::Linear)
    }

    /// A process-unique id.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Mip levels.
    pub fn levels(&self) -> u32 {
        self.mips.len() as u32
    }

    /// One texel of a level (wrapped), decoded: linear colour and alpha.
    pub fn texel(&self, level: u32, x: i32, y: i32) -> [f32; 4] {
        let (w, h, data) = &self.mips[(level as usize).min(self.mips.len() - 1)];
        let x = x.rem_euclid(*w as i32) as u32;
        let y = y.rem_euclid(*h as i32) as u32;
        let i = ((y * w + x) * 4) as usize;
        let p = &data[i..i + 4];
        match self.space {
            ColorSpace::Srgb => {
                let l = srgb_lut();
                [
                    l[p[0] as usize],
                    l[p[1] as usize],
                    l[p[2] as usize],
                    f32::from(p[3]) / 255.0,
                ]
            }
            ColorSpace::Linear => std::array::from_fn(|c| f32::from(p[c]) / 255.0),
        }
    }

    /// Bilinear sample of one level with repeat wrapping (texel centres at +0.5).
    pub fn bilinear(&self, level: u32, uv: [f32; 2]) -> [f32; 4] {
        let (w, h, _) = &self.mips[(level as usize).min(self.mips.len() - 1)];
        let u = (uv[0] - uv[0].floor()) * *w as f32 - 0.5;
        let v = (uv[1] - uv[1].floor()) * *h as f32 - 0.5;
        let (x0, y0) = (u.floor(), v.floor());
        let (fx, fy) = (u - x0, v - y0);
        let (x0, y0) = (x0 as i32, y0 as i32);
        let a = self.texel(level, x0, y0);
        let b = self.texel(level, x0 + 1, y0);
        let c = self.texel(level, x0, y0 + 1);
        let d = self.texel(level, x0 + 1, y0 + 1);
        std::array::from_fn(|i| {
            let top = a[i] + (b[i] - a[i]) * fx;
            let bot = c[i] + (d[i] - c[i]) * fx;
            top + (bot - top) * fy
        })
    }

    /// Trilinear sample at mip level `lod` (clamped to the chain).
    pub fn sample(&self, uv: [f32; 2], lod: f32) -> [f32; 4] {
        let max = (self.levels() - 1) as f32;
        let lod = if lod.is_finite() {
            lod.clamp(0.0, max)
        } else {
            0.0
        };
        let l0 = lod.floor();
        let t = lod - l0;
        let a = self.bilinear(l0 as u32, uv);
        if t <= 0.0 {
            return a;
        }
        let b = self.bilinear((l0 as u32 + 1).min(max as u32), uv);
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
    }
}

fn texels(w: u32, h: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Vec<u8> {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            rgba.extend_from_slice(&f(x, y));
        }
    }
    rgba
}

/// How a surface looks: metal/roughness PBR.
///
/// Equal when the factors, flags and textures (by id) match.
#[derive(Clone, Debug)]
pub struct Material {
    /// Base colour (multiplied with `texture`).
    pub color: Color,
    /// Base colour map (sRGB; alpha below 0.5 is cut out).
    pub texture: Option<Arc<MeshTexture>>,
    /// Tangent-space normal map (linear, OpenGL convention: green is +bitangent).
    pub normal_map: Option<Arc<MeshTexture>>,
    /// Occlusion (R), roughness (G) and metalness (B) map (linear), multiplied with the
    /// factors below.
    pub arm: Option<Arc<MeshTexture>>,
    /// Roughness factor (0 mirror … 1 matte).
    pub roughness: f32,
    /// Metalness factor (0 dielectric … 1 metal).
    pub metallic: f32,
    /// Emitted light colour.
    pub emissive: Color,
    /// Emitted light multiplier (0 = none).
    pub emissive_strength: f32,
    /// Ignore lighting and fog: the base colour as is (flames, glows, markers).
    pub unlit: bool,
}

impl PartialEq for Material {
    fn eq(&self, o: &Material) -> bool {
        let id = |t: &Option<Arc<MeshTexture>>| t.as_ref().map(|t| t.id());
        self.color == o.color
            && self.unlit == o.unlit
            && self.roughness == o.roughness
            && self.metallic == o.metallic
            && self.emissive == o.emissive
            && self.emissive_strength == o.emissive_strength
            && id(&self.texture) == id(&o.texture)
            && id(&self.normal_map) == id(&o.normal_map)
            && id(&self.arm) == id(&o.arm)
    }
}

impl Default for Material {
    fn default() -> Material {
        Material {
            color: Color::WHITE,
            texture: None,
            normal_map: None,
            arm: None,
            roughness: 0.8,
            metallic: 0.0,
            emissive: Color::BLACK,
            emissive_strength: 0.0,
            unlit: false,
        }
    }
}

impl Material {
    /// Whether its base texture can cut pixels out.
    pub fn is_cutout(&self) -> bool {
        self.texture.as_ref().is_some_and(|t| t.cutout)
    }

    /// A plain colour.
    pub fn color(c: Color) -> Material {
        Material {
            color: c,
            ..Default::default()
        }
    }

    /// A base colour texture.
    pub fn textured(t: Arc<MeshTexture>) -> Material {
        Material {
            texture: Some(t),
            ..Default::default()
        }
    }

    /// A full PBR texture set (base colour, normal map, AO/roughness/metal), with factors of 1.
    pub fn pbr(
        base: Arc<MeshTexture>,
        normal: Arc<MeshTexture>,
        arm: Arc<MeshTexture>,
    ) -> Material {
        Material {
            texture: Some(base),
            normal_map: Some(normal),
            arm: Some(arm),
            roughness: 1.0,
            metallic: 1.0,
            ..Default::default()
        }
    }

    /// Unlit colour.
    pub fn glow(c: Color) -> Material {
        Material {
            color: c,
            unlit: true,
            ..Default::default()
        }
    }
}

/// A mesh placed in the scene. Equal when the mesh (by id), material and transform match.
#[derive(Clone, Debug)]
pub struct Instance {
    /// What.
    pub mesh: Arc<Mesh>,
    /// How it looks.
    pub material: Material,
    /// Where (model → world).
    pub transform: Mat4,
    /// Its pose, for skinned meshes.
    pub skin: Skinning,
    /// What it casts into the sun's shadow maps.
    pub shadow: ShadowCast,
}

/// What an instance casts into the sun's shadow maps.
#[derive(Clone, Debug, Default)]
pub enum ShadowCast {
    /// Its own mesh.
    #[default]
    Mesh,
    /// A cheaper stand-in (e.g. a coarse LOD), posed like the instance.
    Proxy(Arc<Mesh>),
    /// Nothing.
    Off,
}

impl PartialEq for ShadowCast {
    fn eq(&self, o: &ShadowCast) -> bool {
        match (self, o) {
            (ShadowCast::Mesh, ShadowCast::Mesh) | (ShadowCast::Off, ShadowCast::Off) => true,
            (ShadowCast::Proxy(a), ShadowCast::Proxy(b)) => a.id() == b.id(),
            _ => false,
        }
    }
}

impl PartialEq for Instance {
    fn eq(&self, o: &Instance) -> bool {
        self.mesh.id() == o.mesh.id()
            && self.material == o.material
            && self.transform == o.transform
            && self.skin == o.skin
            && self.shadow == o.shadow
    }
}

impl Instance {
    /// `mesh` with `material` at `transform`.
    pub fn new(mesh: Arc<Mesh>, material: Material, transform: Mat4) -> Instance {
        Instance {
            mesh,
            material,
            transform,
            skin: Skinning::None,
            shadow: ShadowCast::Mesh,
        }
    }

    /// The same, casting `shadow`.
    pub fn casting(mut self, shadow: ShadowCast) -> Instance {
        self.shadow = shadow;
        self
    }

    /// The mesh drawn into shadow maps, if any.
    pub fn shadow_mesh(&self) -> Option<&Arc<Mesh>> {
        match &self.shadow {
            ShadowCast::Mesh => Some(&self.mesh),
            ShadowCast::Proxy(m) => Some(m),
            ShadowCast::Off => None,
        }
    }

    /// The skin matrices for drawing `mesh` as this instance (None: `mesh` is rigid or the
    /// instance isn't posed).
    pub fn skin_for(&self, mesh: &Mesh) -> Option<&[Mat4]> {
        if mesh.is_skinned() {
            self.skin.matrices()
        } else {
            None
        }
    }

    /// The same, posed.
    pub fn posed(mut self, skin: Skinning) -> Instance {
        self.skin = skin;
        self
    }

    /// The skin matrices this instance is drawn with (None: rigid).
    pub fn skin_matrices(&self) -> Option<&[Mat4]> {
        if self.mesh.is_skinned() {
            self.skin.matrices()
        } else {
            None
        }
    }
}

/// The skin matrix of a vertex: its joints' matrices blended by weight (joints past the end
/// of `m` count as identity).
pub fn skin_matrix(m: &[Mat4], joints: [u16; 4], weights: [f32; 4]) -> Mat4 {
    let mut cols = [Vec4::new(0.0, 0.0, 0.0, 0.0); 4];
    for k in 0..4 {
        let w = weights[k];
        if w == 0.0 {
            continue;
        }
        let j = m.get(joints[k] as usize).copied().unwrap_or(Mat4::IDENTITY);
        for (c, jc) in cols.iter_mut().zip(j.cols) {
            *c = Vec4::new(
                c.x + jc.x * w,
                c.y + jc.y * w,
                c.z + jc.z * w,
                c.w + jc.w * w,
            );
        }
    }
    Mat4::from_cols(cols[0], cols[1], cols[2], cols[3])
}

/// The viewer: a position and a direction (yaw about z, pitch up), a vertical field of view
/// and clip distances.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Camera3 {
    /// Eye position.
    pub pos: Vec3,
    /// Heading (0 faces +x, counter-clockwise seen from above).
    pub yaw: f32,
    /// Pitch up (radians).
    pub pitch: f32,
    /// Vertical field of view (radians).
    pub fov_y: f32,
    /// Near clip distance.
    pub near: f32,
    /// Far clip distance.
    pub far: f32,
}

impl Default for Camera3 {
    fn default() -> Camera3 {
        Camera3 {
            pos: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.0,
            fov_y: 1.0,
            near: 0.05,
            far: 500.0,
        }
    }
}

impl Camera3 {
    /// The unit direction the camera faces.
    pub fn forward(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        Vec3::new(cy * cp, sy * cp, sp)
    }

    /// World → view.
    pub fn view(&self) -> Mat4 {
        let f = self.forward();
        // straight up or down: pick a stable up
        let up = if f.z.abs() > 0.9999 {
            Vec3::new(-self.yaw.cos(), -self.yaw.sin(), 0.0) * f.z.signum()
        } else {
            Vec3::Z
        };
        Mat4::look_to(self.pos, f, up)
    }

    /// View → clip for a viewport `aspect` (width / height) wide.
    pub fn projection(&self, aspect: f32) -> Mat4 {
        Mat4::perspective(
            self.fov_y.clamp(0.01, 3.1),
            aspect.max(1e-4),
            self.near.max(1e-4),
            self.far.max(self.near + 1e-3),
        )
    }

    /// World → clip.
    pub fn view_projection(&self, aspect: f32) -> Mat4 {
        self.projection(aspect) * self.view()
    }
}

/// The six planes of a view frustum, for culling whole instances and lights.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frustum {
    /// Planes as (normal, d): inside where `normal · p + d >= 0`. Normals are unit length.
    pub planes: [Vec4; 6],
}

impl Frustum {
    /// The frustum of a world → clip matrix (clip depth 0..1).
    pub fn of(view_proj: &Mat4) -> Frustum {
        let r = |i| view_proj.row(i);
        let (r0, r1, r2, r3) = (r(0), r(1), r(2), r(3));
        let add = |a: Vec4, b: Vec4| Vec4::new(a.x + b.x, a.y + b.y, a.z + b.z, a.w + b.w);
        let sub = |a: Vec4, b: Vec4| Vec4::new(a.x - b.x, a.y - b.y, a.z - b.z, a.w - b.w);
        let norm = |p: Vec4| {
            let l = p.xyz().length();
            if l > 0.0 {
                Vec4::new(p.x / l, p.y / l, p.z / l, p.w / l)
            } else {
                p
            }
        };
        Frustum {
            planes: [
                norm(add(r3, r0)),
                norm(sub(r3, r0)),
                norm(add(r3, r1)),
                norm(sub(r3, r1)),
                norm(r2),
                norm(sub(r3, r2)),
            ],
        }
    }

    /// Whether a sphere is at least partly inside (conservative: never false for a visible
    /// sphere).
    pub fn sphere_visible(&self, center: Vec3, radius: f32) -> bool {
        self.planes
            .iter()
            .all(|p| p.xyz().dot(center) + p.w >= -radius)
    }

    /// Whether `instance` may be visible (its mesh's bounding sphere, transformed).
    pub fn instance_visible(&self, instance: &Instance) -> bool {
        let (c, r) = bounding_sphere(instance);
        if !c.is_finite() || !r.is_finite() {
            return true;
        }
        self.sphere_visible(c, r)
    }
}

/// The largest scale a matrix applies to any axis.
fn max_scale(m: &Mat4) -> f32 {
    [m.cols[0], m.cols[1], m.cols[2]]
        .iter()
        .map(|c| c.xyz().length())
        .fold(0.0f32, f32::max)
}

/// An instance's bounding sphere in world space (centre, radius), slightly padded. A posed
/// skinned mesh's sphere holds the bind-pose sphere moved by every joint (a skinned vertex
/// is a weighted mix of such moves, so it stays inside).
pub fn bounding_sphere(instance: &Instance) -> (Vec3, f32) {
    let (lo, hi) = instance.mesh.bounds;
    let mut c = (lo + hi) * 0.5;
    let mut r = (hi - lo).length() * 0.5;
    if let Some(skin) = instance.skin_matrices().filter(|m| !m.is_empty()) {
        let mut a = Vec3::splat(f32::INFINITY);
        let mut b = Vec3::splat(f32::NEG_INFINITY);
        for m in skin {
            let p = m.transform_point(c);
            a = a.min(p);
            b = b.max(p);
        }
        let mid = (a + b) * 0.5;
        r = skin
            .iter()
            .map(|m| (m.transform_point(c) - mid).length() + r * max_scale(m))
            .fold(0.0f32, f32::max);
        c = mid;
    }
    let m = &instance.transform;
    (m.transform_point(c), r * max_scale(m) * 1.0001 + 1e-4)
}

/// A directional light (sun or moon).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sun {
    /// Direction the light travels (unit; e.g. `(0, 0, -1)` straight down).
    pub dir: Vec3,
    /// Colour.
    pub color: Color,
    /// Intensity multiplier (1: a white surface facing it shows its albedo).
    pub intensity: f32,
}

/// A point light (torch, candle, lantern, ember). It reaches no further than `radius`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PointLight {
    /// Where.
    pub pos: Vec3,
    /// Colour.
    pub color: Color,
    /// Intensity multiplier.
    pub intensity: f32,
    /// Range: the light fades smoothly to nothing here.
    pub radius: f32,
}

/// Height fog: thick low down, thinning with height, with light shafts where the sun's
/// shadows cut through it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fog3 {
    /// Colour.
    pub color: Color,
    /// Density per world unit at `height` (0 = none).
    pub density: f32,
    /// How quickly density falls with height (per unit; 0 = uniform fog).
    pub falloff: f32,
    /// The height where density is `density`.
    pub height: f32,
    /// Light-shaft strength (0 = off): sunlight scattered by the fog where the sun reaches.
    pub shafts: f32,
}

impl Default for Fog3 {
    fn default() -> Fog3 {
        Fog3 {
            color: Color::BLACK,
            density: 0.0,
            falloff: 0.0,
            height: 0.0,
            shafts: 0.0,
        }
    }
}

/// The sun's cascaded shadow maps.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shadows {
    /// On.
    pub enabled: bool,
    /// Cascades (1–3).
    pub cascades: u32,
    /// Shadowed distance from the camera.
    pub distance: f32,
    /// Texels per side of each cascade's map.
    pub resolution: u32,
}

impl Default for Shadows {
    fn default() -> Shadows {
        Shadows {
            enabled: false,
            cascades: 3,
            distance: 40.0,
            resolution: 1024,
        }
    }
}

/// Post-processing of the scene's HDR colour. The default changes nothing (colours are
/// clamped to 0..1 as they are).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Post {
    /// Exposure multiplier.
    pub exposure: f32,
    /// Bloom strength (0 = off).
    pub bloom: f32,
    /// Light above this (in linear units, after exposure) blooms.
    pub bloom_threshold: f32,
    /// Filmic tone mapping (ACES fit) instead of clamping.
    pub tonemap: bool,
    /// Saturation (1 = unchanged).
    pub saturation: f32,
    /// Colour multiplier after tone mapping (white = unchanged).
    pub tint: Color,
}

impl Default for Post {
    fn default() -> Post {
        Post {
            exposure: 1.0,
            bloom: 0.0,
            bloom_threshold: 1.0,
            tonemap: false,
            saturation: 1.0,
            tint: Color::WHITE,
        }
    }
}

/// How much work a scene asks for. `Full` is the same on the CPU and the GPU; `Simple` is
/// the terminal's: no specular image lighting, single-tap shadows, no light shafts and no
/// bloom.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Quality {
    /// Everything.
    #[default]
    Full,
    /// The cheap path.
    Simple,
}

/// Everything to draw a 3D view. Equal when every field matches (shared meshes, textures
/// and environments by id).
#[derive(Clone, Debug)]
pub struct Scene3D {
    /// The viewer.
    pub camera: Camera3,
    /// The meshes.
    pub instances: Vec<Instance>,
    /// The sun or moon.
    pub sun: Sun,
    /// Its shadows.
    pub shadows: Shadows,
    /// Point lights (at most [`MAX_LIGHTS`] near the view are used).
    pub lights: Vec<PointLight>,
    /// Light from everywhere, used when there is no environment.
    pub ambient: Color,
    /// Image-based lighting and the sky's backdrop (replaces `ambient` and `sky`).
    pub environment: Option<Arc<Environment>>,
    /// The environment's brightness.
    pub environment_intensity: f32,
    /// Fog.
    pub fog: Fog3,
    /// Background where nothing is drawn (without an environment).
    pub sky: Color,
    /// Post-processing.
    pub post: Post,
    /// How much work to do.
    pub quality: Quality,
}

impl PartialEq for Scene3D {
    fn eq(&self, o: &Scene3D) -> bool {
        self.camera == o.camera
            && self.instances == o.instances
            && self.sun == o.sun
            && self.shadows == o.shadows
            && self.lights == o.lights
            && self.ambient == o.ambient
            && self.environment.as_ref().map(|e| e.id()) == o.environment.as_ref().map(|e| e.id())
            && self.environment_intensity == o.environment_intensity
            && self.fog == o.fog
            && self.sky == o.sky
            && self.post == o.post
            && self.quality == o.quality
    }
}

/// Point lights used per scene (the first ones whose range touches the view).
pub const MAX_LIGHTS: usize = 64;

impl Scene3D {
    /// An empty scene seen from `camera`: a soft sun from above, grey ambient, no fog, no
    /// shadows, no post-processing.
    pub fn new(camera: Camera3) -> Scene3D {
        Scene3D {
            camera,
            instances: Vec::new(),
            sun: Sun {
                dir: Vec3::new(-0.3, -0.2, -1.0).normalize(),
                color: Color::WHITE,
                intensity: 1.0,
            },
            shadows: Shadows::default(),
            lights: Vec::new(),
            ambient: Color::rgb(60, 60, 70),
            environment: None,
            environment_intensity: 1.0,
            fog: Fog3::default(),
            sky: Color::rgb(20, 22, 30),
            post: Post::default(),
            quality: Quality::Full,
        }
    }

    /// Add an instance.
    pub fn add(&mut self, mesh: &Arc<Mesh>, material: Material, transform: Mat4) -> &mut Self {
        self.instances
            .push(Instance::new(mesh.clone(), material, transform));
        self
    }

    /// Triangles submitted.
    pub fn triangles(&self) -> usize {
        self.instances.iter().map(|i| i.mesh.triangles()).sum()
    }

    /// The point lights used for a view of `aspect`: the first [`MAX_LIGHTS`] whose range
    /// touches the view frustum, in scene order.
    pub fn visible_lights(&self, aspect: f32) -> Vec<PointLight> {
        let f = Frustum::of(&self.camera.view_projection(aspect));
        self.lights
            .iter()
            .filter(|l| l.intensity > 0.0 && l.radius > 0.0 && f.sphere_visible(l.pos, l.radius))
            .take(MAX_LIGHTS)
            .copied()
            .collect()
    }
}
