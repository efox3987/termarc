//! 3D meshes for termarc.
//!
//! A [`Scene3D`] is plain data: shared [`Mesh`]es and [`MeshTexture`]s, a list of
//! [`Instance`]s (a mesh, a [`Material`] and a transform), a [`Camera3`] and the lights. Games
//! build one each frame and draw it with `Layer::scene3d`.
//! - **GPU:** a depth-buffered, instanced pass (`termarc-gpu`).
//! - **Elsewhere:** [`raster::render`], a CPU rasterizer that follows the same rules (pixel
//!   centres, top-left fill, perspective-correct attributes, the same shading). It draws
//!   the terminal's half-blocks and is the oracle the GPU pass is tested against.
//!
//! Axes match the rest of termarc's 3D: right-handed, x east, y north, **z up**.

pub mod prims;
pub mod raster;

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

pub use termarc_core::{Color, Mat4, Quat, Vec3, Vec4};

static IDS: AtomicU64 = AtomicU64::new(1);

fn next_id() -> u64 {
    IDS.fetch_add(1, Ordering::Relaxed)
}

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
    /// Axis-aligned bounds (min, max).
    pub bounds: (Vec3, Vec3),
}

impl Mesh {
    /// A mesh (indices out of range are dropped with their triangle).
    pub fn new(vertices: Vec<Vertex>, indices: Vec<u32>) -> Arc<Mesh> {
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
        Arc::new(Mesh {
            id: next_id(),
            vertices,
            indices,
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

/// An RGBA8 texture in sRGB. Immutable once built; share it with `Arc`.
#[derive(Debug)]
pub struct MeshTexture {
    id: u64,
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
    /// Row-major RGBA, sRGB-encoded colour, linear alpha.
    pub rgba: Vec<u8>,
}

impl MeshTexture {
    /// A texture (`rgba` is padded or cut to width × height × 4).
    pub fn new(width: u32, height: u32, mut rgba: Vec<u8>) -> Arc<MeshTexture> {
        let (w, h) = (width.max(1), height.max(1));
        rgba.resize((w * h * 4) as usize, 255);
        Arc::new(MeshTexture {
            id: next_id(),
            width: w,
            height: h,
            rgba,
        })
    }

    /// A texture from a function of the texel.
    pub fn from_fn(width: u32, height: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Arc<MeshTexture> {
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&f(x, y));
            }
        }
        MeshTexture::new(width, height, rgba)
    }

    /// A process-unique id.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// The texel for `uv` (repeat wrap, nearest), as linear RGB and alpha: exactly what the
    /// GPU pass samples.
    pub fn sample(&self, uv: [f32; 2]) -> [f32; 4] {
        let (x, y) = texel_coords(uv, self.width, self.height);
        let i = ((y * self.width + x) * 4) as usize;
        let p = &self.rgba[i..i + 4];
        [
            termarc_light::srgb_to_linear(f32::from(p[0]) / 255.0),
            termarc_light::srgb_to_linear(f32::from(p[1]) / 255.0),
            termarc_light::srgb_to_linear(f32::from(p[2]) / 255.0),
            f32::from(p[3]) / 255.0,
        ]
    }
}

/// The texel a `uv` maps to with repeat wrapping (shared with the shader's formula).
pub fn texel_coords(uv: [f32; 2], w: u32, h: u32) -> (u32, u32) {
    let f = |v: f32, n: u32| {
        let t = v - v.floor();
        ((t * n as f32) as u32).min(n - 1)
    };
    (f(uv[0], w), f(uv[1], h))
}

/// How a surface looks. Equal when the colour, flags and texture (by id) match.
#[derive(Clone, Debug)]
pub struct Material {
    /// Base colour (multiplied with the texture).
    pub color: Color,
    /// Optional texture.
    pub texture: Option<Arc<MeshTexture>>,
    /// Ignore lighting and fog (flames, glows, UI in the world).
    pub unlit: bool,
}

impl PartialEq for Material {
    fn eq(&self, o: &Material) -> bool {
        self.color == o.color
            && self.unlit == o.unlit
            && self.texture.as_ref().map(|t| t.id()) == o.texture.as_ref().map(|t| t.id())
    }
}

impl Default for Material {
    fn default() -> Material {
        Material {
            color: Color::WHITE,
            texture: None,
            unlit: false,
        }
    }
}

impl Material {
    /// A plain colour.
    pub fn color(c: Color) -> Material {
        Material {
            color: c,
            ..Default::default()
        }
    }

    /// A texture.
    pub fn textured(t: Arc<MeshTexture>) -> Material {
        Material {
            texture: Some(t),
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
}

impl PartialEq for Instance {
    fn eq(&self, o: &Instance) -> bool {
        self.mesh.id() == o.mesh.id()
            && self.material == o.material
            && self.transform == o.transform
    }
}

impl Instance {
    /// `mesh` with `material` at `transform`.
    pub fn new(mesh: Arc<Mesh>, material: Material, transform: Mat4) -> Instance {
        Instance {
            mesh,
            material,
            transform,
        }
    }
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

/// The six planes of a view frustum, for culling whole instances.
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
        let (lo, hi) = instance.mesh.bounds;
        let c = (lo + hi) * 0.5;
        let r = (hi - lo).length() * 0.5;
        let m = &instance.transform;
        let scale = [m.cols[0], m.cols[1], m.cols[2]]
            .iter()
            .map(|c| c.xyz().length())
            .fold(0.0f32, f32::max);
        let wc = m.transform_point(c);
        if !wc.is_finite() || !scale.is_finite() {
            return true;
        }
        self.sphere_visible(wc, r * scale * 1.0001 + 1e-4)
    }
}

/// A directional light (sun or moon).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sun {
    /// Direction the light travels (unit; e.g. `(0, 0, -1)` straight down).
    pub dir: Vec3,
    /// Colour.
    pub color: Color,
    /// Intensity multiplier.
    pub intensity: f32,
}

/// Exponential distance fog.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fog3 {
    /// Colour.
    pub color: Color,
    /// Density per world unit (0 = none).
    pub density: f32,
}

/// Everything to draw a 3D view.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene3D {
    /// The viewer.
    pub camera: Camera3,
    /// The meshes.
    pub instances: Vec<Instance>,
    /// The sun or moon.
    pub sun: Sun,
    /// Light from everywhere.
    pub ambient: Color,
    /// Fog.
    pub fog: Fog3,
    /// Background where nothing is drawn.
    pub sky: Color,
}

impl Scene3D {
    /// An empty scene seen from `camera`: a soft sun from above, grey ambient, no fog.
    pub fn new(camera: Camera3) -> Scene3D {
        Scene3D {
            camera,
            instances: Vec::new(),
            sun: Sun {
                dir: Vec3::new(-0.3, -0.2, -1.0).normalize(),
                color: Color::WHITE,
                intensity: 1.0,
            },
            ambient: Color::rgb(60, 60, 70),
            fog: Fog3 {
                color: Color::BLACK,
                density: 0.0,
            },
            sky: Color::rgb(20, 22, 30),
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
}

/// Shading shared by the CPU rasterizer and (in WGSL) the GPU pass: linear colour out.
#[derive(Clone, Copy, Debug)]
pub struct Shading {
    /// Direction *to* the sun (unit).
    pub to_sun: Vec3,
    /// Sun colour × intensity, linear.
    pub sun: [f32; 3],
    /// Ambient, linear.
    pub ambient: [f32; 3],
    /// Fog colour, linear.
    pub fog: [f32; 3],
    /// Fog density.
    pub fog_density: f32,
    /// Camera position (for fog distance).
    pub eye: Vec3,
}

impl Shading {
    /// The shading constants of `scene`.
    pub fn of(scene: &Scene3D) -> Shading {
        let k = scene.sun.intensity.max(0.0);
        let s = termarc_light::linear(scene.sun.color);
        Shading {
            to_sun: (-scene.sun.dir).normalize(),
            sun: [s[0] * k, s[1] * k, s[2] * k],
            ambient: termarc_light::linear(scene.ambient),
            fog: termarc_light::linear(scene.fog.color),
            fog_density: scene.fog.density.max(0.0),
            eye: scene.camera.pos,
        }
    }

    /// The colour of a surface point with `albedo` (linear) and unit `normal` at `world`.
    pub fn shade(&self, albedo: [f32; 3], normal: Vec3, world: Vec3, unlit: bool) -> [f32; 3] {
        if unlit {
            return albedo;
        }
        let d = normal.dot(self.to_sun).max(0.0);
        let lit = [
            albedo[0] * (self.ambient[0] + self.sun[0] * d),
            albedo[1] * (self.ambient[1] + self.sun[1] * d),
            albedo[2] * (self.ambient[2] + self.sun[2] * d),
        ];
        let dist = (world - self.eye).length();
        let f = 1.0 - (-self.fog_density * dist).exp();
        [
            lit[0] + (self.fog[0] - lit[0]) * f,
            lit[1] + (self.fog[1] - lit[1]) * f,
            lit[2] + (self.fog[2] - lit[2]) * f,
        ]
    }
}
