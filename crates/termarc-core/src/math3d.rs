//! 3D maths: vectors, quaternions and 4×4 matrices for meshes, cameras and animation.
//!
//! Conventions:
//! - Right-handed, **z up** (the same axes as the grid caster: x east, y north, z up).
//! - Matrices are column-major, multiplying column vectors (`m * v`), like WGSL.
//! - Clip space has depth 0..1 (wgpu/Metal/Vulkan/D3D).

use crate::Vec2;

/// A 3D vector.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    /// x.
    pub x: f32,
    /// y.
    pub y: f32,
    /// z.
    pub z: f32,
}

impl Vec3 {
    /// Zero.
    pub const ZERO: Vec3 = Vec3::new(0.0, 0.0, 0.0);
    /// One on every axis.
    pub const ONE: Vec3 = Vec3::new(1.0, 1.0, 1.0);
    /// +x.
    pub const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    /// +y.
    pub const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);
    /// +z (up).
    pub const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    /// A vector.
    pub const fn new(x: f32, y: f32, z: f32) -> Vec3 {
        Vec3 { x, y, z }
    }
    /// All three components `v`.
    pub const fn splat(v: f32) -> Vec3 {
        Vec3::new(v, v, v)
    }
    /// From a map position and a height.
    pub fn at(p: Vec2, z: f32) -> Vec3 {
        Vec3::new(p.x, p.y, z)
    }
    /// The map position.
    pub fn xy(self) -> Vec2 {
        Vec2::new(self.x, self.y)
    }
    /// Dot product.
    pub fn dot(self, o: Vec3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    /// Cross product (right-handed).
    pub fn cross(self, o: Vec3) -> Vec3 {
        Vec3::new(
            self.y * o.z - self.z * o.y,
            self.z * o.x - self.x * o.z,
            self.x * o.y - self.y * o.x,
        )
    }
    /// Length.
    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }
    /// Squared length.
    pub fn length_sq(self) -> f32 {
        self.dot(self)
    }
    /// Unit length (zero stays zero).
    pub fn normalize(self) -> Vec3 {
        let l = self.length();
        if l > 0.0 { self * (1.0 / l) } else { self }
    }
    /// Component-wise product.
    pub fn mul_elem(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x * o.x, self.y * o.y, self.z * o.z)
    }
    /// Component-wise minimum.
    pub fn min(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x.min(o.x), self.y.min(o.y), self.z.min(o.z))
    }
    /// Component-wise maximum.
    pub fn max(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x.max(o.x), self.y.max(o.y), self.z.max(o.z))
    }
    /// Linear interpolation.
    pub fn lerp(self, o: Vec3, t: f32) -> Vec3 {
        self + (o - self) * t
    }
    /// All components finite.
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite() && self.z.is_finite()
    }
    /// As an array.
    pub fn to_array(self) -> [f32; 3] {
        [self.x, self.y, self.z]
    }
    /// With a w component.
    pub fn extend(self, w: f32) -> Vec4 {
        Vec4::new(self.x, self.y, self.z, w)
    }
}

impl std::ops::Add for Vec3 {
    type Output = Vec3;
    fn add(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl std::ops::Sub for Vec3 {
    type Output = Vec3;
    fn sub(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl std::ops::Mul<f32> for Vec3 {
    type Output = Vec3;
    fn mul(self, k: f32) -> Vec3 {
        Vec3::new(self.x * k, self.y * k, self.z * k)
    }
}
impl std::ops::Div<f32> for Vec3 {
    type Output = Vec3;
    fn div(self, k: f32) -> Vec3 {
        Vec3::new(self.x / k, self.y / k, self.z / k)
    }
}
impl std::ops::Neg for Vec3 {
    type Output = Vec3;
    fn neg(self) -> Vec3 {
        Vec3::new(-self.x, -self.y, -self.z)
    }
}
impl std::ops::AddAssign for Vec3 {
    fn add_assign(&mut self, o: Vec3) {
        *self = *self + o;
    }
}
impl std::ops::SubAssign for Vec3 {
    fn sub_assign(&mut self, o: Vec3) {
        *self = *self - o;
    }
}
impl std::ops::MulAssign<f32> for Vec3 {
    fn mul_assign(&mut self, k: f32) {
        *self = *self * k;
    }
}

/// A 4D vector (homogeneous coordinates).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec4 {
    /// x.
    pub x: f32,
    /// y.
    pub y: f32,
    /// z.
    pub z: f32,
    /// w.
    pub w: f32,
}

impl Vec4 {
    /// A vector.
    pub const fn new(x: f32, y: f32, z: f32, w: f32) -> Vec4 {
        Vec4 { x, y, z, w }
    }
    /// The first three components.
    pub fn xyz(self) -> Vec3 {
        Vec3::new(self.x, self.y, self.z)
    }
    /// Dot product.
    pub fn dot(self, o: Vec4) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z + self.w * o.w
    }
    /// Linear interpolation.
    pub fn lerp(self, o: Vec4, t: f32) -> Vec4 {
        Vec4::new(
            self.x + (o.x - self.x) * t,
            self.y + (o.y - self.y) * t,
            self.z + (o.z - self.z) * t,
            self.w + (o.w - self.w) * t,
        )
    }
    /// As an array.
    pub fn to_array(self) -> [f32; 4] {
        [self.x, self.y, self.z, self.w]
    }
}

/// A rotation (unit quaternion; `w` is the scalar part).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quat {
    /// x.
    pub x: f32,
    /// y.
    pub y: f32,
    /// z.
    pub z: f32,
    /// w (scalar).
    pub w: f32,
}

impl Default for Quat {
    fn default() -> Quat {
        Quat::IDENTITY
    }
}

impl Quat {
    /// No rotation.
    pub const IDENTITY: Quat = Quat {
        x: 0.0,
        y: 0.0,
        z: 0.0,
        w: 1.0,
    };

    /// A quaternion from its components (normalised).
    pub fn new(x: f32, y: f32, z: f32, w: f32) -> Quat {
        Quat { x, y, z, w }.normalize()
    }

    /// `angle` radians about `axis` (right-handed).
    pub fn from_axis_angle(axis: Vec3, angle: f32) -> Quat {
        let a = axis.normalize();
        let (s, c) = (angle * 0.5).sin_cos();
        Quat {
            x: a.x * s,
            y: a.y * s,
            z: a.z * s,
            w: c,
        }
    }

    /// Yaw about z (up), then pitch about the turned y... as a game camera turns: yaw
    /// `yaw` (0 faces +x, counter-clockwise from above), pitch up `pitch`.
    pub fn from_yaw_pitch(yaw: f32, pitch: f32) -> Quat {
        Quat::from_axis_angle(Vec3::Z, yaw) * Quat::from_axis_angle(Vec3::Y, -pitch)
    }

    /// Unit length.
    pub fn normalize(self) -> Quat {
        let l = (self.x * self.x + self.y * self.y + self.z * self.z + self.w * self.w).sqrt();
        if l > 0.0 {
            Quat {
                x: self.x / l,
                y: self.y / l,
                z: self.z / l,
                w: self.w / l,
            }
        } else {
            Quat::IDENTITY
        }
    }

    /// The inverse rotation.
    pub fn conjugate(self) -> Quat {
        Quat {
            x: -self.x,
            y: -self.y,
            z: -self.z,
            w: self.w,
        }
    }

    /// Dot product (for blending).
    pub fn dot(self, o: Quat) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z + self.w * o.w
    }

    /// Rotate a vector.
    pub fn rotate(self, v: Vec3) -> Vec3 {
        let q = Vec3::new(self.x, self.y, self.z);
        let t = q.cross(v) * 2.0;
        v + t * self.w + q.cross(t)
    }

    /// Spherical interpolation along the shorter arc.
    pub fn slerp(self, o: Quat, t: f32) -> Quat {
        let mut d = self.dot(o);
        let o = if d < 0.0 {
            d = -d;
            Quat {
                x: -o.x,
                y: -o.y,
                z: -o.z,
                w: -o.w,
            }
        } else {
            o
        };
        if d > 0.9995 {
            // nearly parallel: normalised lerp
            return Quat {
                x: self.x + (o.x - self.x) * t,
                y: self.y + (o.y - self.y) * t,
                z: self.z + (o.z - self.z) * t,
                w: self.w + (o.w - self.w) * t,
            }
            .normalize();
        }
        let th = d.clamp(-1.0, 1.0).acos();
        let s = th.sin();
        let (a, b) = (((1.0 - t) * th).sin() / s, (t * th).sin() / s);
        Quat {
            x: self.x * a + o.x * b,
            y: self.y * a + o.y * b,
            z: self.z * a + o.z * b,
            w: self.w * a + o.w * b,
        }
    }
}

impl std::ops::Mul for Quat {
    type Output = Quat;
    /// `a * b` rotates by `b`, then by `a`.
    fn mul(self, b: Quat) -> Quat {
        let a = self;
        Quat {
            w: a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
            x: a.w * b.x + a.x * b.w + a.y * b.z - a.z * b.y,
            y: a.w * b.y - a.x * b.z + a.y * b.w + a.z * b.x,
            z: a.w * b.z + a.x * b.y - a.y * b.x + a.z * b.w,
        }
    }
}

/// A 4×4 matrix, column-major (`cols[c]` is column `c`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mat4 {
    /// Columns.
    pub cols: [Vec4; 4],
}

impl Default for Mat4 {
    fn default() -> Mat4 {
        Mat4::IDENTITY
    }
}

impl Mat4 {
    /// The identity.
    pub const IDENTITY: Mat4 = Mat4 {
        cols: [
            Vec4::new(1.0, 0.0, 0.0, 0.0),
            Vec4::new(0.0, 1.0, 0.0, 0.0),
            Vec4::new(0.0, 0.0, 1.0, 0.0),
            Vec4::new(0.0, 0.0, 0.0, 1.0),
        ],
    };

    /// From columns.
    pub const fn from_cols(c0: Vec4, c1: Vec4, c2: Vec4, c3: Vec4) -> Mat4 {
        Mat4 {
            cols: [c0, c1, c2, c3],
        }
    }

    /// Translation.
    pub fn translation(t: Vec3) -> Mat4 {
        let mut m = Mat4::IDENTITY;
        m.cols[3] = t.extend(1.0);
        m
    }

    /// Scale.
    pub fn scale(s: Vec3) -> Mat4 {
        Mat4::from_cols(
            Vec4::new(s.x, 0.0, 0.0, 0.0),
            Vec4::new(0.0, s.y, 0.0, 0.0),
            Vec4::new(0.0, 0.0, s.z, 0.0),
            Vec4::new(0.0, 0.0, 0.0, 1.0),
        )
    }

    /// Rotation.
    pub fn rotation(q: Quat) -> Mat4 {
        let x = q.rotate(Vec3::X);
        let y = q.rotate(Vec3::Y);
        let z = q.rotate(Vec3::Z);
        Mat4::from_cols(
            x.extend(0.0),
            y.extend(0.0),
            z.extend(0.0),
            Vec4::new(0.0, 0.0, 0.0, 1.0),
        )
    }

    /// Translation × rotation × scale (scale first).
    pub fn trs(t: Vec3, r: Quat, s: Vec3) -> Mat4 {
        let x = r.rotate(Vec3::X) * s.x;
        let y = r.rotate(Vec3::Y) * s.y;
        let z = r.rotate(Vec3::Z) * s.z;
        Mat4::from_cols(x.extend(0.0), y.extend(0.0), z.extend(0.0), t.extend(1.0))
    }

    /// A view matrix: the camera at `eye` looking along `forward`, with `up` roughly up. View
    /// space is right-handed with the camera looking down −z (y up on screen).
    pub fn look_to(eye: Vec3, forward: Vec3, up: Vec3) -> Mat4 {
        let f = forward.normalize();
        let r = f.cross(up).normalize();
        let u = r.cross(f);
        Mat4::from_cols(
            Vec4::new(r.x, u.x, -f.x, 0.0),
            Vec4::new(r.y, u.y, -f.y, 0.0),
            Vec4::new(r.z, u.z, -f.z, 0.0),
            Vec4::new(-r.dot(eye), -u.dot(eye), f.dot(eye), 1.0),
        )
    }

    /// A perspective projection to clip space with depth 0 (near) … 1 (far), for a view
    /// looking down −z. `fov_y` is the vertical field of view in radians.
    pub fn perspective(fov_y: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
        let f = 1.0 / (fov_y * 0.5).tan();
        let r = far / (near - far);
        Mat4::from_cols(
            Vec4::new(f / aspect, 0.0, 0.0, 0.0),
            Vec4::new(0.0, f, 0.0, 0.0),
            Vec4::new(0.0, 0.0, r, -1.0),
            Vec4::new(0.0, 0.0, r * near, 0.0),
        )
    }

    /// An orthographic projection (depth 0..1) for a view looking down −z.
    pub fn orthographic(l: f32, r: f32, b: f32, t: f32, near: f32, far: f32) -> Mat4 {
        Mat4::from_cols(
            Vec4::new(2.0 / (r - l), 0.0, 0.0, 0.0),
            Vec4::new(0.0, 2.0 / (t - b), 0.0, 0.0),
            Vec4::new(0.0, 0.0, 1.0 / (near - far), 0.0),
            Vec4::new(
                -(r + l) / (r - l),
                -(t + b) / (t - b),
                near / (near - far),
                1.0,
            ),
        )
    }

    /// Row `r`.
    pub fn row(&self, r: usize) -> Vec4 {
        let c = &self.cols;
        let g = |v: &Vec4| match r {
            0 => v.x,
            1 => v.y,
            2 => v.z,
            _ => v.w,
        };
        Vec4::new(g(&c[0]), g(&c[1]), g(&c[2]), g(&c[3]))
    }

    /// Transform a point (w = 1, no divide).
    pub fn transform_point(&self, p: Vec3) -> Vec3 {
        (*self * p.extend(1.0)).xyz()
    }

    /// Transform a direction (w = 0).
    pub fn transform_vector(&self, v: Vec3) -> Vec3 {
        (*self * v.extend(0.0)).xyz()
    }

    /// The transpose.
    pub fn transpose(&self) -> Mat4 {
        Mat4::from_cols(self.row(0), self.row(1), self.row(2), self.row(3))
    }

    /// The inverse (general 4×4; the identity if singular).
    pub fn inverse(&self) -> Mat4 {
        let m: [f32; 16] = self.to_cols_array();
        let mut inv = [0.0f32; 16];
        inv[0] = m[5] * m[10] * m[15] - m[5] * m[11] * m[14] - m[9] * m[6] * m[15]
            + m[9] * m[7] * m[14]
            + m[13] * m[6] * m[11]
            - m[13] * m[7] * m[10];
        inv[4] = -m[4] * m[10] * m[15] + m[4] * m[11] * m[14] + m[8] * m[6] * m[15]
            - m[8] * m[7] * m[14]
            - m[12] * m[6] * m[11]
            + m[12] * m[7] * m[10];
        inv[8] = m[4] * m[9] * m[15] - m[4] * m[11] * m[13] - m[8] * m[5] * m[15]
            + m[8] * m[7] * m[13]
            + m[12] * m[5] * m[11]
            - m[12] * m[7] * m[9];
        inv[12] = -m[4] * m[9] * m[14] + m[4] * m[10] * m[13] + m[8] * m[5] * m[14]
            - m[8] * m[6] * m[13]
            - m[12] * m[5] * m[10]
            + m[12] * m[6] * m[9];
        inv[1] = -m[1] * m[10] * m[15] + m[1] * m[11] * m[14] + m[9] * m[2] * m[15]
            - m[9] * m[3] * m[14]
            - m[13] * m[2] * m[11]
            + m[13] * m[3] * m[10];
        inv[5] = m[0] * m[10] * m[15] - m[0] * m[11] * m[14] - m[8] * m[2] * m[15]
            + m[8] * m[3] * m[14]
            + m[12] * m[2] * m[11]
            - m[12] * m[3] * m[10];
        inv[9] = -m[0] * m[9] * m[15] + m[0] * m[11] * m[13] + m[8] * m[1] * m[15]
            - m[8] * m[3] * m[13]
            - m[12] * m[1] * m[11]
            + m[12] * m[3] * m[9];
        inv[13] = m[0] * m[9] * m[14] - m[0] * m[10] * m[13] - m[8] * m[1] * m[14]
            + m[8] * m[2] * m[13]
            + m[12] * m[1] * m[10]
            - m[12] * m[2] * m[9];
        inv[2] = m[1] * m[6] * m[15] - m[1] * m[7] * m[14] - m[5] * m[2] * m[15]
            + m[5] * m[3] * m[14]
            + m[13] * m[2] * m[7]
            - m[13] * m[3] * m[6];
        inv[6] = -m[0] * m[6] * m[15] + m[0] * m[7] * m[14] + m[4] * m[2] * m[15]
            - m[4] * m[3] * m[14]
            - m[12] * m[2] * m[7]
            + m[12] * m[3] * m[6];
        inv[10] = m[0] * m[5] * m[15] - m[0] * m[7] * m[13] - m[4] * m[1] * m[15]
            + m[4] * m[3] * m[13]
            + m[12] * m[1] * m[7]
            - m[12] * m[3] * m[5];
        inv[14] = -m[0] * m[5] * m[14] + m[0] * m[6] * m[13] + m[4] * m[1] * m[14]
            - m[4] * m[2] * m[13]
            - m[12] * m[1] * m[6]
            + m[12] * m[2] * m[5];
        inv[3] = -m[1] * m[6] * m[11] + m[1] * m[7] * m[10] + m[5] * m[2] * m[11]
            - m[5] * m[3] * m[10]
            - m[9] * m[2] * m[7]
            + m[9] * m[3] * m[6];
        inv[7] = m[0] * m[6] * m[11] - m[0] * m[7] * m[10] - m[4] * m[2] * m[11]
            + m[4] * m[3] * m[10]
            + m[8] * m[2] * m[7]
            - m[8] * m[3] * m[6];
        inv[11] = -m[0] * m[5] * m[11] + m[0] * m[7] * m[9] + m[4] * m[1] * m[11]
            - m[4] * m[3] * m[9]
            - m[8] * m[1] * m[7]
            + m[8] * m[3] * m[5];
        inv[15] = m[0] * m[5] * m[10] - m[0] * m[6] * m[9] - m[4] * m[1] * m[10]
            + m[4] * m[2] * m[9]
            + m[8] * m[1] * m[6]
            - m[8] * m[2] * m[5];
        let det = m[0] * inv[0] + m[1] * inv[4] + m[2] * inv[8] + m[3] * inv[12];
        if det.abs() < 1e-20 || !det.is_finite() {
            return Mat4::IDENTITY;
        }
        let k = 1.0 / det;
        let mut out = [0.0f32; 16];
        for (o, v) in out.iter_mut().zip(inv) {
            *o = v * k;
        }
        Mat4::from_cols_array(out)
    }

    /// The upper-left 3×3 inverse-transpose, for transforming normals (as a 4×4 with no
    /// translation).
    pub fn normal_matrix(&self) -> Mat4 {
        let mut m = self.inverse().transpose();
        m.cols[3] = Vec4::new(0.0, 0.0, 0.0, 1.0);
        m.cols[0].w = 0.0;
        m.cols[1].w = 0.0;
        m.cols[2].w = 0.0;
        m
    }

    /// The 16 floats, column by column (what a GPU buffer wants).
    pub fn to_cols_array(&self) -> [f32; 16] {
        let c = &self.cols;
        [
            c[0].x, c[0].y, c[0].z, c[0].w, c[1].x, c[1].y, c[1].z, c[1].w, c[2].x, c[2].y, c[2].z,
            c[2].w, c[3].x, c[3].y, c[3].z, c[3].w,
        ]
    }

    /// From 16 floats, column by column.
    pub fn from_cols_array(a: [f32; 16]) -> Mat4 {
        Mat4::from_cols(
            Vec4::new(a[0], a[1], a[2], a[3]),
            Vec4::new(a[4], a[5], a[6], a[7]),
            Vec4::new(a[8], a[9], a[10], a[11]),
            Vec4::new(a[12], a[13], a[14], a[15]),
        )
    }
}

impl std::ops::Mul<Vec4> for Mat4 {
    type Output = Vec4;
    fn mul(self, v: Vec4) -> Vec4 {
        let c = &self.cols;
        Vec4::new(
            c[0].x * v.x + c[1].x * v.y + c[2].x * v.z + c[3].x * v.w,
            c[0].y * v.x + c[1].y * v.y + c[2].y * v.z + c[3].y * v.w,
            c[0].z * v.x + c[1].z * v.y + c[2].z * v.z + c[3].z * v.w,
            c[0].w * v.x + c[1].w * v.y + c[2].w * v.z + c[3].w * v.w,
        )
    }
}

impl std::ops::Mul for Mat4 {
    type Output = Mat4;
    fn mul(self, o: Mat4) -> Mat4 {
        Mat4::from_cols(
            self * o.cols[0],
            self * o.cols[1],
            self * o.cols[2],
            self * o.cols[3],
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn close(a: Vec3, b: Vec3, eps: f32) -> bool {
        (a - b).length() <= eps * (1.0 + a.length().max(b.length()))
    }

    proptest! {
        #[test]
        fn quaternions_rotate_like_matrices(ax in -1f32..1.0, ay in -1f32..1.0, az in 0.1f32..1.0, ang in -6.0f32..6.0, vx in -9f32..9.0, vy in -9f32..9.0, vz in -9f32..9.0) {
            let q = Quat::from_axis_angle(Vec3::new(ax, ay, az), ang);
            let v = Vec3::new(vx, vy, vz);
            prop_assert!(close(q.rotate(v), Mat4::rotation(q).transform_vector(v), 1e-4));
            // rotation keeps length
            prop_assert!((q.rotate(v).length() - v.length()).abs() < 1e-3 * (1.0 + v.length()));
            // the conjugate undoes it
            prop_assert!(close(q.conjugate().rotate(q.rotate(v)), v, 1e-4));
        }

        #[test]
        fn inverse_undoes_trs(tx in -50f32..50.0, ty in -50f32..50.0, tz in -50f32..50.0, ang in -3.0f32..3.0, s in 0.2f32..5.0, px in -9f32..9.0, py in -9f32..9.0, pz in -9f32..9.0) {
            let m = Mat4::trs(Vec3::new(tx, ty, tz), Quat::from_axis_angle(Vec3::new(0.3, -0.5, 1.0), ang), Vec3::new(s, s * 0.5, s * 2.0));
            let p = Vec3::new(px, py, pz);
            prop_assert!(close(m.inverse().transform_point(m.transform_point(p)), p, 1e-3));
            // composing equals applying in turn
            let n = Mat4::translation(Vec3::new(1.0, 2.0, 3.0));
            prop_assert!(close((n * m).transform_point(p), n.transform_point(m.transform_point(p)), 1e-4));
        }

        #[test]
        fn slerp_stays_unit_and_hits_its_ends(a in -3.0f32..3.0, b in -3.0f32..3.0, t in 0f32..1.0) {
            let qa = Quat::from_axis_angle(Vec3::Z, a);
            let qb = Quat::from_axis_angle(Vec3::new(1.0, 1.0, 0.0), b);
            let q = qa.slerp(qb, t);
            prop_assert!((q.dot(q) - 1.0).abs() < 1e-4);
            prop_assert!(qa.slerp(qb, 0.0).dot(qa).abs() > 0.9999);
            prop_assert!(qa.slerp(qb, 1.0).dot(qb).abs() > 0.9999);
        }
    }

    #[test]
    fn perspective_maps_near_to_0_and_far_to_1() {
        let p = Mat4::perspective(1.0, 1.5, 0.1, 100.0);
        let d = |z: f32| {
            let c = p * Vec4::new(0.0, 0.0, -z, 1.0);
            c.z / c.w
        };
        assert!(d(0.1).abs() < 1e-5);
        assert!((d(100.0) - 1.0).abs() < 1e-5);
        assert!(d(1.0) < d(10.0));
    }

    #[test]
    fn look_to_puts_forward_down_negative_z_and_up_up() {
        let v = Mat4::look_to(Vec3::new(1.0, 2.0, 3.0), Vec3::X, Vec3::Z);
        assert!(close(
            v.transform_point(Vec3::new(5.0, 2.0, 3.0)),
            Vec3::new(0.0, 0.0, -4.0),
            1e-5
        ));
        assert!(close(
            v.transform_point(Vec3::new(1.0, 2.0, 4.0)),
            Vec3::new(0.0, 1.0, 0.0),
            1e-5
        ));
        // +y in the world is to the left when facing +x (z up): view x is negative
        assert!(v.transform_point(Vec3::new(1.0, 3.0, 3.0)).x < 0.0);
    }

    #[test]
    fn yaw_pitch_faces_where_it_says() {
        let q = Quat::from_yaw_pitch(std::f32::consts::FRAC_PI_2, 0.0);
        assert!(close(q.rotate(Vec3::X), Vec3::Y, 1e-5));
        let up = Quat::from_yaw_pitch(0.0, 0.5);
        assert!(up.rotate(Vec3::X).z > 0.4, "pitch up looks up");
    }
}
