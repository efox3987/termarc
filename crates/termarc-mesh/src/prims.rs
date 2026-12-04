//! Primitive meshes: stand-ins, test scenes and simple props. All are centred on the origin
//! (the plane and capsule sit on z = 0) with outward normals and counter-clockwise fronts.

use std::f32::consts::{PI, TAU};
use std::sync::Arc;

use crate::{Mesh, Vec3, Vertex};

fn v(pos: Vec3, normal: Vec3, uv: [f32; 2]) -> Vertex {
    Vertex { pos, normal, uv }
}

/// A box with half-extents `h`, one UV square per face.
pub fn cuboid(h: Vec3) -> Arc<Mesh> {
    let mut vs = Vec::with_capacity(24);
    let mut is = Vec::with_capacity(36);
    // each face: normal, and two in-plane axes (u, v) with u × v = normal
    let faces = [
        (Vec3::X, Vec3::Y, Vec3::Z),
        (-Vec3::X, -Vec3::Y, Vec3::Z),
        (Vec3::Y, -Vec3::X, Vec3::Z),
        (-Vec3::Y, Vec3::X, Vec3::Z),
        (Vec3::Z, Vec3::X, Vec3::Y),
        (-Vec3::Z, Vec3::X, -Vec3::Y),
    ];
    for (n, u, w) in faces {
        let base = vs.len() as u32;
        for (su, sw) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
            let p = n * 1.0 + u * su + w * sw;
            vs.push(v(
                p.mul_elem(h),
                n,
                [(su + 1.0) * 0.5, 1.0 - (sw + 1.0) * 0.5],
            ));
        }
        is.extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    Mesh::new(vs, is)
}

/// A unit cube (half-extent 0.5).
pub fn cube() -> Arc<Mesh> {
    cuboid(Vec3::splat(0.5))
}

/// A flat square `size` across on z = 0, facing up, with `tiles` UV repeats.
pub fn plane(size: f32, tiles: f32) -> Arc<Mesh> {
    let h = size * 0.5;
    let vs = vec![
        v(Vec3::new(-h, -h, 0.0), Vec3::Z, [0.0, tiles]),
        v(Vec3::new(h, -h, 0.0), Vec3::Z, [tiles, tiles]),
        v(Vec3::new(h, h, 0.0), Vec3::Z, [tiles, 0.0]),
        v(Vec3::new(-h, h, 0.0), Vec3::Z, [0.0, 0.0]),
    ];
    Mesh::new(vs, vec![0, 1, 2, 0, 2, 3])
}

/// A UV sphere of `radius` with `segments` around and `rings` from pole to pole.
pub fn sphere(radius: f32, segments: u32, rings: u32) -> Arc<Mesh> {
    let (seg, ring) = (segments.max(3), rings.max(2));
    let mut vs = Vec::new();
    for r in 0..=ring {
        let phi = PI * r as f32 / ring as f32;
        for s in 0..=seg {
            let th = TAU * s as f32 / seg as f32;
            let n = Vec3::new(phi.sin() * th.cos(), phi.sin() * th.sin(), phi.cos());
            vs.push(v(
                n * radius,
                n,
                [s as f32 / seg as f32, r as f32 / ring as f32],
            ));
        }
    }
    let mut is = Vec::new();
    let row = seg + 1;
    for r in 0..ring {
        for s in 0..seg {
            let a = r * row + s;
            let b = a + row;
            if r != 0 {
                is.extend_from_slice(&[a, b, a + 1]);
            }
            if r != ring - 1 {
                is.extend_from_slice(&[a + 1, b, b + 1]);
            }
        }
    }
    Mesh::new(vs, is)
}

/// A capped cylinder of `radius` from z = 0 to z = `height`.
pub fn cylinder(radius: f32, height: f32, segments: u32) -> Arc<Mesh> {
    let seg = segments.max(3);
    let mut vs = Vec::new();
    let mut is = Vec::new();
    for s in 0..=seg {
        let th = TAU * s as f32 / seg as f32;
        let n = Vec3::new(th.cos(), th.sin(), 0.0);
        let u = s as f32 / seg as f32;
        vs.push(v(n * radius, n, [u, 1.0]));
        vs.push(v(n * radius + Vec3::Z * height, n, [u, 0.0]));
    }
    for s in 0..seg {
        let a = s * 2;
        is.extend_from_slice(&[a, a + 2, a + 3, a, a + 3, a + 1]);
    }
    for (z, n) in [(0.0, -Vec3::Z), (height, Vec3::Z)] {
        let c = vs.len() as u32;
        vs.push(v(Vec3::Z * z, n, [0.5, 0.5]));
        for s in 0..=seg {
            let th = TAU * s as f32 / seg as f32;
            vs.push(v(
                Vec3::new(th.cos() * radius, th.sin() * radius, z),
                n,
                [0.5 + 0.5 * th.cos(), 0.5 + 0.5 * th.sin()],
            ));
        }
        for s in 0..seg {
            let (a, b) = (c + 1 + s, c + 2 + s);
            if n.z > 0.0 {
                is.extend_from_slice(&[c, a, b]);
            } else {
                is.extend_from_slice(&[c, b, a]);
            }
        }
    }
    Mesh::new(vs, is)
}

/// A capsule of `radius` standing on z = 0, `height` tall overall (a body stand-in).
pub fn capsule(radius: f32, height: f32, segments: u32, rings: u32) -> Arc<Mesh> {
    let seg = segments.max(3);
    let half = rings.max(1);
    let r = radius.min(height * 0.5);
    let straight = (height - 2.0 * r).max(0.0);
    // profile from the top pole down to the bottom pole: (radius, z, normal z)
    let mut prof: Vec<(f32, f32, f32)> = Vec::new();
    for i in 0..=half {
        let a = (PI * 0.5) * i as f32 / half as f32; // 0 at the pole
        prof.push((a.sin() * r, r + straight + a.cos() * r, a.cos()));
    }
    for i in 0..=half {
        let a = (PI * 0.5) * i as f32 / half as f32;
        prof.push((a.cos() * r, r - a.sin() * r, -a.sin()));
    }
    let mut vs = Vec::new();
    let n_prof = prof.len() as u32;
    for (k, &(pr, z, nz)) in prof.iter().enumerate() {
        let nr = (1.0 - nz * nz).max(0.0).sqrt();
        for s in 0..=seg {
            let th = TAU * s as f32 / seg as f32;
            let (c, sn) = (th.cos(), th.sin());
            vs.push(v(
                Vec3::new(c * pr, sn * pr, z),
                Vec3::new(c * nr, sn * nr, nz).normalize(),
                [s as f32 / seg as f32, k as f32 / (n_prof - 1) as f32],
            ));
        }
    }
    let row = seg + 1;
    let mut is = Vec::new();
    for k in 0..n_prof - 1 {
        for s in 0..seg {
            let a = k * row + s;
            let b = a + row;
            is.extend_from_slice(&[a, b, a + 1, a + 1, b, b + 1]);
        }
    }
    Mesh::new(vs, is)
}
