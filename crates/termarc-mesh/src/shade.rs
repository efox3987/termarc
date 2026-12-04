//! Shading: one formula for the CPU renderer and (in WGSL) the GPU pass. Each part is
//! written so the shader can follow it line by line.
//! - **Direct light:** GGX microfacets (Smith–Schlick visibility, Schlick Fresnel).
//! - **Diffuse:** Lambert scaled so a sun of intensity 1 shows a white surface's albedo. The
//!   specular term is scaled by π to match.
//! - **Image-based light:** spherical-harmonic irradiance for diffuse, a roughness-picked mip
//!   for specular, with an analytic environment-BRDF fit (Karis), so there's no lookup table.
//! - **Height fog:** integrated exactly along the view ray, plus light shafts marched through
//!   the shadow maps with a per-pixel dither.

// per-channel loops spell out the same arithmetic as the shader
#![allow(clippy::needless_range_loop)]

use std::f32::consts::PI;
use std::sync::Arc;

use crate::shadow::{self, Cascade, Maps};
use crate::{Environment, PointLight, Quality, Scene3D, Vec3};

/// Light-shaft march steps.
pub const SHAFT_STEPS: u32 = 12;
/// Henyey–Greenstein anisotropy of the fog (forward scattering).
pub const FOG_G: f32 = 0.55;

/// A point light ready to shade with (linear colour × intensity).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lamp {
    /// Position.
    pub pos: Vec3,
    /// Range.
    pub radius: f32,
    /// Linear colour × intensity.
    pub color: [f32; 3],
}

/// A surface point, as the material and textures describe it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Surface {
    /// Linear albedo.
    pub albedo: [f32; 3],
    /// Shading normal (unit).
    pub normal: Vec3,
    /// Geometric normal (unit; for shadow offsets).
    pub geo_normal: Vec3,
    /// Roughness (0.045..1).
    pub roughness: f32,
    /// Metalness.
    pub metallic: f32,
    /// Ambient occlusion.
    pub ao: f32,
    /// Emitted light (linear).
    pub emissive: [f32; 3],
}

/// Everything constant over a view: the CPU renderer's per-frame state, and what the GPU
/// pass uploads.
#[derive(Clone, Debug)]
pub struct Shading {
    /// Direction *to* the sun (unit).
    pub to_sun: Vec3,
    /// Sun colour × intensity, linear.
    pub sun: [f32; 3],
    /// Ambient (without an environment), linear.
    pub ambient: [f32; 3],
    /// Fog colour, linear.
    pub fog: [f32; 3],
    /// Fog density at `fog_height`.
    pub fog_density: f32,
    /// Fog falloff with height.
    pub fog_falloff: f32,
    /// Fog reference height.
    pub fog_height: f32,
    /// Light-shaft strength.
    pub shafts: f32,
    /// Camera position.
    pub eye: Vec3,
    /// Camera forward (for cascade depths).
    pub forward: Vec3,
    /// Camera right and up, and tan(fov/2) × (aspect, 1): for background rays.
    pub right: Vec3,
    /// Camera up.
    pub up: Vec3,
    /// tan(fov/2) × aspect and tan(fov/2).
    pub half_extent: (f32, f32),
    /// World size of one pixel at distance 1 (for mip selection).
    pub pixel_angle: f32,
    /// Point lights used.
    pub lamps: Vec<Lamp>,
    /// The environment, if any.
    pub environment: Option<Arc<Environment>>,
    /// Its intensity.
    pub env_intensity: f32,
    /// Background without an environment, linear.
    pub sky: [f32; 3],
    /// The sun's shadow cascades (empty: no shadows).
    pub cascades: Vec<Cascade>,
    /// The CPU's shadow maps (empty on the GPU, which renders its own).
    pub maps: Maps,
    /// Quality.
    pub quality: Quality,
}

fn lin(c: termarc_core::Color) -> [f32; 3] {
    termarc_light::linear(c)
}

impl Shading {
    /// The view constants of `scene` at `width` × `height`, without shadow maps (the GPU
    /// renders those).
    pub fn of_view(scene: &Scene3D, width: u32, height: u32) -> Shading {
        let (w, h) = (width.max(1) as f32, height.max(1) as f32);
        let aspect = w / h;
        let k = scene.sun.intensity.max(0.0);
        let s = lin(scene.sun.color);
        let cam = &scene.camera;
        let view = cam.view();
        let th = (cam.fov_y.clamp(0.01, 3.1) * 0.5).tan();
        Shading {
            to_sun: (-scene.sun.dir).normalize(),
            sun: [s[0] * k, s[1] * k, s[2] * k],
            ambient: lin(scene.ambient),
            fog: lin(scene.fog.color),
            fog_density: scene.fog.density.max(0.0),
            fog_falloff: scene.fog.falloff.max(0.0),
            fog_height: scene.fog.height,
            shafts: if scene.quality == Quality::Full {
                scene.fog.shafts.max(0.0)
            } else {
                0.0
            },
            eye: cam.pos,
            forward: cam.forward(),
            right: view.row(0).xyz(),
            up: view.row(1).xyz(),
            half_extent: (th * aspect, th),
            pixel_angle: 2.0 * th / h,
            lamps: scene
                .visible_lights(aspect)
                .iter()
                .map(|l: &PointLight| {
                    let c = lin(l.color);
                    Lamp {
                        pos: l.pos,
                        radius: l.radius,
                        color: c.map(|v| v * l.intensity),
                    }
                })
                .collect(),
            environment: scene.environment.clone(),
            env_intensity: scene.environment_intensity.max(0.0),
            sky: lin(scene.sky),
            cascades: shadow::cascades(scene, aspect),
            maps: Maps::default(),
            quality: scene.quality,
        }
    }

    /// The view constants with the shadow maps rendered on the CPU.
    pub fn of(scene: &Scene3D, width: u32, height: u32) -> Shading {
        let mut s = Shading::of_view(scene, width, height);
        if !s.cascades.is_empty() {
            s.maps = shadow::render_maps(scene, &s.cascades);
        }
        s
    }

    /// The world direction through pixel centre (`x`, `y`) of a `w` × `h` view.
    pub fn ray(&self, x: u32, y: u32, w: u32, h: u32) -> Vec3 {
        let sx = 2.0 * (x as f32 + 0.5) / w as f32 - 1.0;
        let sy = 1.0 - 2.0 * (y as f32 + 0.5) / h as f32;
        (self.forward
            + self.right * (sx * self.half_extent.0)
            + self.up * (sy * self.half_extent.1))
            .normalize()
    }

    /// What's behind everything in direction `d`.
    pub fn background(&self, d: Vec3) -> [f32; 3] {
        match &self.environment {
            Some(e) => e.sample(d, 0.0).map(|v| v * self.env_intensity),
            None => self.sky,
        }
    }

    /// The mip level for a texture `size` texels wide on a surface with `density` UV units
    /// per world unit, `dist` away, facing the eye by `ndv`.
    pub fn texture_lod(&self, density: f32, size: f32, dist: f32, ndv: f32) -> f32 {
        let footprint = density * size * dist * self.pixel_angle / ndv.abs().max(0.25);
        footprint.max(1e-8).log2()
    }

    /// How much sun reaches `world` (with its geometric normal).
    pub fn sun_visibility(&self, world: Vec3, geo_normal: Vec3) -> f32 {
        if self.cascades.is_empty() || self.maps.depth.is_empty() {
            return 1.0;
        }
        let depth = (world - self.eye).dot(self.forward);
        shadow::lit(
            &self.maps,
            &self.cascades,
            world,
            geo_normal,
            depth,
            self.quality == Quality::Full,
        )
    }

    /// The lit colour of `s` at `world` (before fog), given the sun's visibility.
    pub fn light(&self, s: &Surface, world: Vec3, sun_vis: f32) -> [f32; 3] {
        let n = s.normal;
        let v = (self.eye - world).normalize();
        let ndv = n.dot(v).max(1e-4);
        let rough = s.roughness.clamp(0.045, 1.0);
        let metal = s.metallic.clamp(0.0, 1.0);
        let f0: [f32; 3] = std::array::from_fn(|i| 0.04 + (s.albedo[i] - 0.04) * metal);
        let diff: [f32; 3] = s.albedo.map(|a| a * (1.0 - metal));
        let mut out = [0.0f32; 3];
        let mut add = |l: Vec3, radiance: [f32; 3]| {
            let ndl = n.dot(l);
            if ndl <= 0.0 {
                return;
            }
            let hv = (l + v).normalize();
            let ndh = n.dot(hv).max(0.0);
            let vdh = v.dot(hv).max(0.0);
            let a = rough * rough;
            let a2 = a * a;
            let dd = ndh * ndh * (a2 - 1.0) + 1.0;
            let d = a2 / (PI * dd * dd);
            let k = (rough + 1.0) * (rough + 1.0) / 8.0;
            let g = (ndv / (ndv * (1.0 - k) + k)) * (ndl / (ndl * (1.0 - k) + k));
            let fw = (1.0 - vdh).powi(5);
            for i in 0..3 {
                let f = f0[i] + (1.0 - f0[i]) * fw;
                let spec = d * g * f / (4.0 * ndv * ndl + 1e-4);
                out[i] += ((1.0 - f) * diff[i] + PI * spec) * radiance[i] * ndl;
            }
        };
        if sun_vis > 0.0 {
            add(self.to_sun, self.sun.map(|c| c * sun_vis));
        }
        for lamp in &self.lamps {
            let dv = lamp.pos - world;
            let dist = dv.length();
            if dist >= lamp.radius || dist <= 1e-6 {
                continue;
            }
            let x = dist / lamp.radius;
            let window = (1.0 - x * x * x * x).max(0.0);
            let fall = window * window / (dist * dist + 0.25);
            add(dv / dist, lamp.color.map(|c| c * fall));
        }
        // ambient: the environment, or a flat colour
        match &self.environment {
            Some(env) => {
                let irr = env.irradiance(n);
                let r = n * (2.0 * n.dot(v)) - v;
                let spec = if self.quality == Quality::Full {
                    env.sample(r, env.roughness_lod(rough))
                } else {
                    [0.0; 3]
                };
                // Karis' analytic fit to the split-sum environment BRDF
                let c0 = [-1.0, -0.0275, -0.572, 0.022];
                let c1 = [1.0, 0.0425, 1.04, -0.04];
                let rr: [f32; 4] = std::array::from_fn(|i| rough * c0[i] + c1[i]);
                let a004 = (rr[0] * rr[0]).min((-9.28 * ndv).exp2()) * rr[0] + rr[1];
                let (ea, eb) = (-1.04 * a004 + rr[2], 1.04 * a004 + rr[3]);
                for i in 0..3 {
                    let e = f0[i] * ea + eb;
                    out[i] += (diff[i] * irr[i] + spec[i] * e) * s.ao * self.env_intensity;
                }
            }
            None => {
                for i in 0..3 {
                    out[i] += s.albedo[i] * self.ambient[i] * s.ao;
                }
            }
        }
        for i in 0..3 {
            out[i] += s.emissive[i];
        }
        out
    }

    /// The fog optical depth between the eye and `p` (height fog, exact integral).
    pub fn fog_depth(&self, p: Vec3) -> f32 {
        if self.fog_density <= 0.0 {
            return 0.0;
        }
        let d = (p - self.eye).length();
        let base = self.fog_density * (-self.fog_falloff * (self.eye.z - self.fog_height)).exp();
        let dz = (p.z - self.eye.z) * self.fog_falloff;
        let k = if dz.abs() > 1e-4 {
            (1.0 - (-dz).exp()) / dz
        } else {
            1.0
        };
        base * d * k
    }

    /// Apply fog and light shafts to `color` seen at `p`, through pixel (`x`, `y`).
    pub fn atmosphere(&self, color: [f32; 3], p: Vec3, x: u32, y: u32) -> [f32; 3] {
        if self.fog_density <= 0.0 {
            return color;
        }
        let f = 1.0 - (-self.fog_depth(p)).exp();
        let mut out: [f32; 3] = std::array::from_fn(|i| color[i] + (self.fog[i] - color[i]) * f);
        if self.shafts > 0.0 && !self.cascades.is_empty() && !self.maps.depth.is_empty() {
            let dither = ign(x, y);
            let seg = p - self.eye;
            let len = seg.length();
            let dir = seg / len.max(1e-6);
            let mut acc = 0.0;
            for i in 0..SHAFT_STEPS {
                let t = (i as f32 + dither) / SHAFT_STEPS as f32;
                let q = self.eye + seg * t;
                let depth = (q - self.eye).dot(self.forward);
                let lit = shadow::lit(&self.maps, &self.cascades, q, Vec3::ZERO, depth, false);
                let dens = self.fog_density * (-self.fog_falloff * (q.z - self.fog_height)).exp();
                acc += lit * dens;
            }
            let scatter = acc * len / SHAFT_STEPS as f32 * hg(dir.dot(self.to_sun)) * self.shafts;
            for i in 0..3 {
                out[i] += self.sun[i] * scatter;
            }
        }
        out
    }
}

/// Interleaved gradient noise at a pixel: a stable dither in 0..1.
pub fn ign(x: u32, y: u32) -> f32 {
    let v = 0.067_110_56 * x as f32 + 0.005_837_15 * y as f32;
    let f = 52.982_918 * (v - v.floor());
    f - f.floor()
}

/// The Henyey–Greenstein phase for the cosine between view and light directions.
pub fn hg(cos: f32) -> f32 {
    let g = FOG_G;
    let d = 1.0 + g * g - 2.0 * g * cos;
    (1.0 - g * g) / (4.0 * PI * d * d.sqrt())
}
