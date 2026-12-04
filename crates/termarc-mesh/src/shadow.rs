//! The sun's cascaded shadow maps: how they're fitted, rendered (on the CPU) and read.
//!
//! The camera's shadowed distance is split into slices: half logarithmic, half uniform.
//! Each slice gets an orthographic map that covers its bounding sphere. The map's origin
//! is snapped to whole texels, so shadows don't shimmer as the camera moves. Reads use a
//! normal offset, a small depth bias and 3×3 percentage-closer filtering. The GPU uses the
//! same matrices, offsets and filter.

use crate::{Mat4, Scene3D, Vec3, Vec4};

/// One cascade.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cascade {
    /// World → shadow clip space (orthographic; depth 0..1).
    pub view_proj: Mat4,
    /// The far end of the slice, as depth along the camera's forward axis.
    pub split: f32,
    /// One texel's size in world units.
    pub texel: f32,
}

/// Depth bias, in shadow-map depth units.
pub const DEPTH_BIAS: f32 = 0.0008;
/// Normal offset, in texels.
pub const NORMAL_OFFSET: f32 = 1.5;
/// How far behind each slice casters are still caught (world units).
pub const CASTER_RANGE: f32 = 80.0;

/// Texels per side of each shadow map: the scene's setting, at most 256 in the simple
/// quality (the terminal's, where the maps are drawn on the CPU every frame, and there is
/// only one cascade).
pub fn resolution(scene: &Scene3D) -> u32 {
    let r = scene.shadows.resolution.clamp(16, 4096);
    match scene.quality {
        crate::Quality::Full => r,
        crate::Quality::Simple => r.min(256),
    }
}

/// Fit the cascades of `scene` for a view of `aspect`.
pub fn cascades(scene: &Scene3D, aspect: f32) -> Vec<Cascade> {
    let s = &scene.shadows;
    if !s.enabled {
        return Vec::new();
    }
    // one cascade in the simple quality: a terminal's few pixels don't need near detail
    let n = match scene.quality {
        crate::Quality::Full => s.cascades.clamp(1, 3),
        crate::Quality::Simple => 1,
    };
    let cam = &scene.camera;
    let near = cam.near.max(0.05);
    let far = s.distance.max(near * 2.0);
    let res = resolution(scene) as f32;
    let f = cam.forward();
    let view = cam.view();
    // the camera's right and up in world space: rows of the view matrix
    let r = view.row(0).xyz();
    let u = view.row(1).xyz();
    let th = (cam.fov_y.clamp(0.01, 3.1) * 0.5).tan();
    let tw = th * aspect.max(1e-4);
    let dir = scene.sun.dir.normalize();
    let up = if dir.z.abs() > 0.99 { Vec3::X } else { Vec3::Z };
    let mut out = Vec::with_capacity(n as usize);
    let mut prev = near;
    for i in 1..=n {
        let k = i as f32 / n as f32;
        let split = 0.5 * near * (far / near).powf(k) + 0.5 * (near + (far - near) * k);
        let mut corners = [Vec3::ZERO; 8];
        for (j, d) in [prev, split].into_iter().enumerate() {
            let c = cam.pos + f * d;
            for (q, (sx, sy)) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
                .into_iter()
                .enumerate()
            {
                corners[j * 4 + q] = c + r * (sx * tw * d) + u * (sy * th * d);
            }
        }
        let center = corners.iter().fold(Vec3::ZERO, |a, c| a + *c) * 0.125;
        let radius = corners
            .iter()
            .map(|c| (*c - center).length())
            .fold(0.0f32, f32::max);
        // quantise the radius so the map's scale only changes in steps
        let radius = (radius * 16.0).ceil() / 16.0;
        let back = radius + CASTER_RANGE;
        let light_view = Mat4::look_to(center - dir * back, dir, up);
        let proj = Mat4::orthographic(-radius, radius, -radius, radius, 0.0, back + radius);
        let mut vp = proj * light_view;
        // snap the world origin to a texel
        let o = vp * Vec4::new(0.0, 0.0, 0.0, 1.0);
        let half = res * 0.5;
        let (tx, ty) = (o.x * half, o.y * half);
        vp.cols[3].x += (tx.round() - tx) / half;
        vp.cols[3].y += (ty.round() - ty) / half;
        out.push(Cascade {
            view_proj: vp,
            split,
            texel: 2.0 * radius / res,
        });
        prev = split;
    }
    out
}

/// Shadow maps rendered on the CPU: one depth image per cascade.
#[derive(Clone, Debug, Default)]
pub struct Maps {
    /// Texels per side.
    pub resolution: u32,
    /// Depth per texel, row-major from the top, per cascade.
    pub depth: Vec<Vec<f32>>,
}

/// Render the maps for `cascades` (depth only, both faces).
pub fn render_maps(scene: &Scene3D, cascades: &[Cascade]) -> Maps {
    let res = resolution(scene);
    Maps {
        resolution: res,
        depth: cascades
            .iter()
            .map(|c| crate::raster::depth_map(scene, &c.view_proj, res))
            .collect(),
    }
}

/// Which cascade covers a point at view depth `depth`, if any.
pub fn pick(cascades: &[Cascade], depth: f32) -> Option<usize> {
    cascades.iter().position(|c| depth <= c.split)
}

/// The shadow-map texel and depth a world point (offset along its normal) falls on, for
/// cascade `c`: (texel x, texel y, depth), or `None` outside the map.
pub fn project(c: &Cascade, res: u32, world: Vec3, normal: Vec3) -> Option<(i32, i32, f32)> {
    let p = world + normal * (c.texel * NORMAL_OFFSET);
    let q = c.view_proj * p.extend(1.0);
    let (u, v) = (q.x * 0.5 + 0.5, 0.5 - q.y * 0.5);
    if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) || q.z > 1.0 {
        return None;
    }
    let r = res as f32;
    Some(((u * r).floor() as i32, (v * r).floor() as i32, q.z))
}

/// How much of the sun reaches a point (0 shadowed … 1 lit). `filtered`: 3×3 PCF, else a
/// single tap. `depth` is the point's view depth (which cascade).
pub fn lit(
    maps: &Maps,
    cascades: &[Cascade],
    world: Vec3,
    normal: Vec3,
    depth: f32,
    filtered: bool,
) -> f32 {
    let Some(k) = pick(cascades, depth) else {
        return 1.0;
    };
    let Some((x, y, z)) = project(&cascades[k], maps.resolution, world, normal) else {
        return 1.0;
    };
    let res = maps.resolution as i32;
    let map = &maps.depth[k];
    let tap = |dx: i32, dy: i32| {
        let tx = (x + dx).clamp(0, res - 1);
        let ty = (y + dy).clamp(0, res - 1);
        if z - DEPTH_BIAS <= map[(ty * res + tx) as usize] {
            1.0
        } else {
            0.0
        }
    };
    if !filtered {
        return tap(0, 0);
    }
    let mut sum = 0.0;
    for dy in -1..=1 {
        for dx in -1..=1 {
            sum += tap(dx, dy);
        }
    }
    sum / 9.0
}
