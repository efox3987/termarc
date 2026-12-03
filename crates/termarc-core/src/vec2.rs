use crate::Point;
use std::ops::{Add, AddAssign, Div, DivAssign, Mul, MulAssign, Neg, Sub, SubAssign};

/// A 2D vector of `f32` for continuous positions, velocities and forces.
///
/// The y axis points down, matching the cell grid; positive angles therefore rotate
/// clockwise on screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec2 {
    /// X component.
    pub x: f32,
    /// Y component.
    pub y: f32,
}

impl Vec2 {
    /// `(0, 0)`.
    pub const ZERO: Vec2 = Vec2 { x: 0.0, y: 0.0 };
    /// `(1, 0)`.
    pub const X: Vec2 = Vec2 { x: 1.0, y: 0.0 };
    /// `(0, 1)` (down).
    pub const Y: Vec2 = Vec2 { x: 0.0, y: 1.0 };

    /// Create a vector.
    pub const fn new(x: f32, y: f32) -> Self {
        Vec2 { x, y }
    }

    /// Unit vector at `angle` radians from +x.
    pub fn from_angle(angle: f32) -> Self {
        let (s, c) = angle.sin_cos();
        Vec2::new(c, s)
    }

    /// Dot product.
    pub fn dot(self, o: Vec2) -> f32 {
        self.x * o.x + self.y * o.y
    }

    /// 2D cross product (z of the 3D cross): `self.x*o.y - self.y*o.x`.
    pub fn cross(self, o: Vec2) -> f32 {
        self.x * o.y - self.y * o.x
    }

    /// Perpendicular vector, rotated +90° (`(-y, x)`).
    pub fn perp(self) -> Vec2 {
        Vec2::new(-self.y, self.x)
    }

    /// Length.
    pub fn length(self) -> f32 {
        self.length_sq().sqrt()
    }

    /// Squared length.
    pub fn length_sq(self) -> f32 {
        self.dot(self)
    }

    /// Distance to another point.
    pub fn distance(self, o: Vec2) -> f32 {
        (self - o).length()
    }

    /// Unit vector in the same direction, or zero for a (near-)zero vector.
    pub fn normalize_or_zero(self) -> Vec2 {
        let l = self.length();
        if l > f32::EPSILON {
            self / l
        } else {
            Vec2::ZERO
        }
    }

    /// Rotate by `angle` radians.
    pub fn rotate(self, angle: f32) -> Vec2 {
        let (s, c) = angle.sin_cos();
        Vec2::new(self.x * c - self.y * s, self.x * s + self.y * c)
    }

    /// Angle from +x in radians (`atan2`).
    pub fn angle(self) -> f32 {
        self.y.atan2(self.x)
    }

    /// Linear interpolation toward `o`.
    pub fn lerp(self, o: Vec2, t: f32) -> Vec2 {
        self + (o - self) * t
    }

    /// Clamp the length to at most `max`.
    pub fn clamp_length(self, max: f32) -> Vec2 {
        let l = self.length();
        if l > max && l > 0.0 {
            self * (max / l)
        } else {
            self
        }
    }

    /// Whether both components are finite.
    pub fn is_finite(self) -> bool {
        self.x.is_finite() && self.y.is_finite()
    }

    /// The grid cell containing this point (floor of each component).
    pub fn floor_point(self) -> Point {
        Point::new(self.x.floor() as i32, self.y.floor() as i32)
    }

    /// The nearest grid point.
    pub fn round_point(self) -> Point {
        Point::new(self.x.round() as i32, self.y.round() as i32)
    }
}

impl From<Point> for Vec2 {
    fn from(p: Point) -> Self {
        Vec2::new(p.x as f32, p.y as f32)
    }
}

impl From<(f32, f32)> for Vec2 {
    fn from((x, y): (f32, f32)) -> Self {
        Vec2::new(x, y)
    }
}

impl Add for Vec2 {
    type Output = Vec2;
    fn add(self, o: Vec2) -> Vec2 {
        Vec2::new(self.x + o.x, self.y + o.y)
    }
}
impl Sub for Vec2 {
    type Output = Vec2;
    fn sub(self, o: Vec2) -> Vec2 {
        Vec2::new(self.x - o.x, self.y - o.y)
    }
}
impl Mul<f32> for Vec2 {
    type Output = Vec2;
    fn mul(self, k: f32) -> Vec2 {
        Vec2::new(self.x * k, self.y * k)
    }
}
impl Mul<Vec2> for f32 {
    type Output = Vec2;
    fn mul(self, v: Vec2) -> Vec2 {
        v * self
    }
}
impl Div<f32> for Vec2 {
    type Output = Vec2;
    fn div(self, k: f32) -> Vec2 {
        Vec2::new(self.x / k, self.y / k)
    }
}
impl Neg for Vec2 {
    type Output = Vec2;
    fn neg(self) -> Vec2 {
        Vec2::new(-self.x, -self.y)
    }
}
impl AddAssign for Vec2 {
    fn add_assign(&mut self, o: Vec2) {
        *self = *self + o;
    }
}
impl SubAssign for Vec2 {
    fn sub_assign(&mut self, o: Vec2) {
        *self = *self - o;
    }
}
impl MulAssign<f32> for Vec2 {
    fn mul_assign(&mut self, k: f32) {
        *self = *self * k;
    }
}
impl DivAssign<f32> for Vec2 {
    fn div_assign(&mut self, k: f32) {
        *self = *self / k;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::{prop_assert, proptest};
    use std::f32::consts::{FRAC_PI_2, PI};

    fn close(a: Vec2, b: Vec2) -> bool {
        (a - b).length() < 1e-4
    }

    #[test]
    fn basics() {
        let a = Vec2::new(3.0, 4.0);
        assert_eq!(a.length(), 5.0);
        assert_eq!(a.dot(Vec2::new(1.0, 0.0)), 3.0);
        assert_eq!(Vec2::X.cross(Vec2::Y), 1.0);
        assert_eq!(a.perp(), Vec2::new(-4.0, 3.0));
        assert!(close(a.normalize_or_zero(), Vec2::new(0.6, 0.8)));
        assert_eq!(Vec2::ZERO.normalize_or_zero(), Vec2::ZERO);
        assert!(close(Vec2::X.rotate(FRAC_PI_2), Vec2::Y));
        assert!(close(Vec2::from_angle(PI), -Vec2::X));
        assert_eq!(Vec2::new(-0.5, 2.7).floor_point(), Point::new(-1, 2));
        assert_eq!(Vec2::new(-0.4, 2.7).round_point(), Point::new(0, 3));
        assert_eq!(Vec2::from(Point::new(2, -3)), Vec2::new(2.0, -3.0));
        assert!(close(a.clamp_length(1.0), Vec2::new(0.6, 0.8)));
        assert_eq!(a.clamp_length(10.0), a);
        assert!(close(Vec2::ZERO.lerp(a, 0.5), Vec2::new(1.5, 2.0)));
        assert!(!Vec2::new(f32::NAN, 0.0).is_finite());
        let mut v = a;
        v += a;
        v -= Vec2::X;
        v *= 2.0;
        v /= 4.0;
        assert_eq!(v, Vec2::new(2.5, 4.0));
        assert_eq!(2.0 * a, a * 2.0);
    }

    proptest! {
        #[test]
        fn rotation_preserves_length_and_inverts(x in -1e3f32..1e3, y in -1e3f32..1e3, a in -10f32..10.0) {
            let v = Vec2::new(x, y);
            let r = v.rotate(a);
            prop_assert!((r.length() - v.length()).abs() <= 1e-3 * (1.0 + v.length()));
            prop_assert!((r.rotate(-a) - v).length() <= 1e-3 * (1.0 + v.length()));
        }

        #[test]
        fn cross_is_antisymmetric_and_perp_orthogonal(x in -1e3f32..1e3, y in -1e3f32..1e3, u in -1e3f32..1e3, w in -1e3f32..1e3) {
            let (a, b) = (Vec2::new(x, y), Vec2::new(u, w));
            prop_assert!((a.cross(b) + b.cross(a)).abs() <= 1e-2);
            prop_assert!(a.dot(a.perp()).abs() <= 1e-2);
        }
    }
}
