//! Environments: an HDR panorama (equirectangular, z up) that lights the scene and fills the
//! background.
//! - **Diffuse:** order-2 spherical harmonics (9 coefficients) of the irradiance.
//! - **Specular:** a box-filtered mip chain, read at a level chosen by roughness.
//! - **Background:** level 0, behind everything.

// per-channel loops spell out the same arithmetic as the shader
#![allow(clippy::needless_range_loop)]

use std::f32::consts::PI;
use std::sync::Arc;

use crate::Vec3;

/// One level of the panorama.
#[derive(Clone, Debug, PartialEq)]
pub struct EnvLevel {
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
    /// Linear RGB, row-major from the top (straight up) to the bottom (straight down).
    pub data: Vec<[f32; 3]>,
}

/// An image-based light. Immutable; share it with `Arc`.
#[derive(Debug)]
pub struct Environment {
    id: u64,
    /// From full size down to 4×2 (or smaller if the image is).
    pub levels: Vec<EnvLevel>,
    /// Irradiance spherical harmonics, already convolved with the cosine lobe and divided by
    /// π: `irradiance(n) = Σ sh[i] · Y_i(n)` is what a white Lambert surface shows.
    pub sh: [[f32; 3]; 9],
}

/// The panorama coordinates (u, v in 0..1) of a direction (z up; u = 0.5 faces +x).
pub fn dir_to_uv(d: Vec3) -> (f32, f32) {
    let u = 0.5 + d.y.atan2(d.x) / (2.0 * PI);
    let v = d.z.clamp(-1.0, 1.0).acos() / PI;
    (u, v)
}

/// The direction at panorama coordinates (u, v).
pub fn uv_to_dir(u: f32, v: f32) -> Vec3 {
    let phi = (u - 0.5) * 2.0 * PI;
    let th = v * PI;
    Vec3::new(th.sin() * phi.cos(), th.sin() * phi.sin(), th.cos())
}

/// The nine real spherical-harmonic basis functions at unit direction `d`.
pub fn sh_basis(d: Vec3) -> [f32; 9] {
    let (x, y, z) = (d.x, d.y, d.z);
    [
        0.282_095,
        0.488_603 * y,
        0.488_603 * z,
        0.488_603 * x,
        1.092_548 * x * y,
        1.092_548 * y * z,
        0.315_392 * (3.0 * z * z - 1.0),
        1.092_548 * x * z,
        0.546_274 * (x * x - y * y),
    ]
}

impl Environment {
    /// An environment from an equirectangular panorama. Images wider than `max_width` are
    /// box-filtered down first (1024 is plenty for a backdrop and reflections).
    pub fn from_equirect(
        width: u32,
        height: u32,
        pixels: Vec<[f32; 3]>,
        max_width: u32,
    ) -> Arc<Environment> {
        let mut level = EnvLevel {
            width: width.max(1),
            height: height.max(1),
            data: pixels,
        };
        level
            .data
            .resize((level.width * level.height) as usize, [0.0; 3]);
        while level.width > max_width.max(4) {
            level = half(&level);
        }
        let mut levels = vec![level];
        while let Some(l) = levels.last() {
            if l.width <= 4 || l.height <= 2 {
                break;
            }
            let next = half(l);
            levels.push(next);
        }
        let sh_level = levels
            .iter()
            .find(|l| l.width <= 128)
            .unwrap_or(levels.last().expect("a level"));
        let sh = project_sh(sh_level);
        Arc::new(Environment {
            id: crate::next_id(),
            levels,
            sh,
        })
    }

    /// An environment from a Radiance `.hdr` file.
    pub fn from_hdr(bytes: &[u8], max_width: u32) -> Result<Arc<Environment>, String> {
        let img = crate::hdr::decode(bytes)?;
        Ok(Environment::from_equirect(
            img.width, img.height, img.pixels, max_width,
        ))
    }

    /// A procedural sky: `zenith` overhead blending to `horizon`, and `ground` below. A
    /// stand-in when no HDRI is loaded.
    pub fn gradient(zenith: [f32; 3], horizon: [f32; 3], ground: [f32; 3]) -> Arc<Environment> {
        let (w, h) = (64u32, 32u32);
        let mut px = Vec::with_capacity((w * h) as usize);
        for y in 0..h {
            for x in 0..w {
                let d = uv_to_dir((x as f32 + 0.5) / w as f32, (y as f32 + 0.5) / h as f32);
                let c = if d.z >= 0.0 {
                    let t = d.z.sqrt();
                    std::array::from_fn(|i| horizon[i] + (zenith[i] - horizon[i]) * t)
                } else {
                    let t = (-d.z).sqrt().min(1.0);
                    std::array::from_fn(|i| horizon[i] + (ground[i] - horizon[i]) * t)
                };
                px.push(c);
            }
        }
        Environment::from_equirect(w, h, px, 64)
    }

    /// A process-unique id.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Bilinear sample of one level (u wraps, v clamps).
    pub fn bilinear(&self, level: usize, u: f32, v: f32) -> [f32; 3] {
        let l = &self.levels[level.min(self.levels.len() - 1)];
        let (w, h) = (l.width as i32, l.height as i32);
        let x = (u - u.floor()) * w as f32 - 0.5;
        let y = v * h as f32 - 0.5;
        let (x0, y0) = (x.floor(), y.floor());
        let (fx, fy) = (x - x0, y - y0);
        let (x0, y0) = (x0 as i32, y0 as i32);
        let at = |x: i32, y: i32| l.data[(y.clamp(0, h - 1) * w + x.rem_euclid(w)) as usize];
        let (a, b, c, d) = (
            at(x0, y0),
            at(x0 + 1, y0),
            at(x0, y0 + 1),
            at(x0 + 1, y0 + 1),
        );
        std::array::from_fn(|i| {
            let top = a[i] + (b[i] - a[i]) * fx;
            let bot = c[i] + (d[i] - c[i]) * fx;
            top + (bot - top) * fy
        })
    }

    /// The radiance from direction `d` at blur level `lod` (fractional: trilinear).
    pub fn sample(&self, d: Vec3, lod: f32) -> [f32; 3] {
        let (u, v) = dir_to_uv(d);
        let max = (self.levels.len() - 1) as f32;
        let lod = lod.clamp(0.0, max);
        let l0 = lod.floor();
        let t = lod - l0;
        let a = self.bilinear(l0 as usize, u, v);
        if t <= 0.0 {
            return a;
        }
        let b = self.bilinear(l0 as usize + 1, u, v);
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
    }

    /// The level for a roughness (0 sharp … 1 the blurriest level).
    pub fn roughness_lod(&self, roughness: f32) -> f32 {
        roughness.clamp(0.0, 1.0) * (self.levels.len() - 1) as f32
    }

    /// What a white Lambert surface facing `n` shows (irradiance / π).
    pub fn irradiance(&self, n: Vec3) -> [f32; 3] {
        let y = sh_basis(n);
        std::array::from_fn(|c| (0..9).map(|i| self.sh[i][c] * y[i]).sum::<f32>().max(0.0))
    }
}

fn half(l: &EnvLevel) -> EnvLevel {
    let (w, h) = ((l.width / 2).max(1), (l.height / 2).max(1));
    let mut data = Vec::with_capacity((w * h) as usize);
    for y in 0..h {
        for x in 0..w {
            let mut acc = [0.0f32; 3];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let sx = (x * 2 + dx).min(l.width - 1);
                let sy = (y * 2 + dy).min(l.height - 1);
                let p = l.data[(sy * l.width + sx) as usize];
                for c in 0..3 {
                    acc[c] += p[c];
                }
            }
            data.push(acc.map(|a| a * 0.25));
        }
    }
    EnvLevel {
        width: w,
        height: h,
        data,
    }
}

/// Project radiance onto SH, then convolve with the cosine lobe and divide by π.
fn project_sh(l: &EnvLevel) -> [[f32; 3]; 9] {
    let mut c = [[0.0f32; 3]; 9];
    let (w, h) = (l.width as f32, l.height as f32);
    for y in 0..l.height {
        let v = (y as f32 + 0.5) / h;
        let th = v * PI;
        let d_omega = (2.0 * PI / w) * (PI / h) * th.sin();
        for x in 0..l.width {
            let d = uv_to_dir((x as f32 + 0.5) / w, v);
            let y9 = sh_basis(d);
            let p = l.data[(y * l.width + x) as usize];
            for i in 0..9 {
                for ch in 0..3 {
                    c[i][ch] += p[ch] * y9[i] * d_omega;
                }
            }
        }
    }
    // cosine-lobe convolution (Ramamoorthi–Hanrahan) and the 1/π of Lambert
    let band = [
        PI,
        2.0 * PI / 3.0,
        2.0 * PI / 3.0,
        2.0 * PI / 3.0,
        PI / 4.0,
        PI / 4.0,
        PI / 4.0,
        PI / 4.0,
        PI / 4.0,
    ];
    for i in 0..9 {
        for ch in 0..3 {
            c[i][ch] *= band[i] / PI;
        }
    }
    c
}
