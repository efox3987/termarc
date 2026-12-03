//! Collision shapes and the solid-tile terrain.

use termarc_core::{Point, Vec2};

use crate::terrain::Terrain;

/// Collision layer bits. A pair collides when each one's mask includes the other's layers.
pub mod layers {
    /// The terrain's layer.
    pub const TERRAIN: u32 = 1;
    /// Default layer for colliders.
    pub const DEFAULT: u32 = 1 << 1;
    /// Collide with everything.
    pub const ALL: u32 = u32::MAX;
}

/// A circle in body-local coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Circle {
    /// Centre relative to the body's centre of mass (unrotated).
    pub offset: Vec2,
    /// Radius.
    pub radius: f32,
}

impl Circle {
    /// A circle at `offset` with `radius`.
    pub fn new(offset: Vec2, radius: f32) -> Self {
        assert!(
            radius > 0.0 && radius.is_finite(),
            "circle radius must be positive"
        );
        Circle { offset, radius }
    }
}

/// The collision shape of a body: one or more circles (a compound approximates a hull, e.g.
/// a lander's body plus two feet), with surface properties and layer filtering.
#[derive(Clone, Debug, PartialEq)]
pub struct Collider {
    /// The circles, in body-local space.
    pub circles: Vec<Circle>,
    /// Bounciness 0..=1 (a contact uses the larger of the two).
    pub restitution: f32,
    /// Coulomb friction coefficient (a contact uses the geometric mean of the two).
    pub friction: f32,
    /// Rolling resistance (a contact uses the larger of the two): opposes spinning while
    /// touching, up to `rolling × normal force × radius`. 0 for balls; rubble uses ~0.5 so
    /// round collision shapes stop like the lumpy rocks they stand for.
    pub rolling: f32,
    /// Layers this collider is on.
    pub layers: u32,
    /// Layers it collides with.
    pub mask: u32,
}

impl Collider {
    /// A single circle centred on the body.
    pub fn circle(radius: f32) -> Self {
        Self::compound(vec![Circle::new(Vec2::ZERO, radius)])
    }

    /// Several circles.
    pub fn compound(circles: Vec<Circle>) -> Self {
        assert!(!circles.is_empty(), "a collider needs at least one circle");
        Collider {
            circles,
            restitution: 0.2,
            friction: 0.5,
            rolling: 0.0,
            layers: layers::DEFAULT,
            mask: layers::ALL,
        }
    }

    /// Builder: restitution (clamped to 0..=1).
    pub fn with_restitution(mut self, e: f32) -> Self {
        self.restitution = e.clamp(0.0, 1.0);
        self
    }

    /// Builder: friction (≥ 0).
    pub fn with_friction(mut self, mu: f32) -> Self {
        self.friction = mu.max(0.0);
        self
    }

    /// Builder: rolling resistance (≥ 0).
    pub fn with_rolling_resistance(mut self, rolling: f32) -> Self {
        self.rolling = rolling.max(0.0);
        self
    }

    /// Builder: layer membership and collision mask.
    pub fn with_layers(mut self, layers: u32, mask: u32) -> Self {
        self.layers = layers;
        self.mask = mask;
        self
    }

    /// Whether two filters allow a collision.
    pub fn can_collide(layers_a: u32, mask_a: u32, layers_b: u32, mask_b: u32) -> bool {
        mask_a & layers_b != 0 && mask_b & layers_a != 0
    }

    /// Distance from the body centre to the farthest point of any circle.
    pub fn bounding_radius(&self) -> f32 {
        self.circles
            .iter()
            .map(|c| c.offset.length() + c.radius)
            .fold(0.0, f32::max)
    }

    /// Smallest circle radius.
    pub fn min_radius(&self) -> f32 {
        self.circles
            .iter()
            .map(|c| c.radius)
            .fold(f32::INFINITY, f32::min)
    }
}

/// Contact between a circle and one solid tile: `(outward normal, separation, point on rock)`.
/// Faces and corners shared with a solid neighbour are internal and produce no contact, so
/// bodies slide across tile seams without catching on them.
pub(crate) fn circle_tile(
    terrain: &Terrain,
    tile: Point,
    center: Vec2,
    radius: f32,
) -> Option<(Vec2, f32, Vec2)> {
    let (x0, y0) = (tile.x as f32, tile.y as f32);
    let (x1, y1) = (x0 + 1.0, y0 + 1.0);
    let rx = if center.x < x0 {
        -1
    } else if center.x > x1 {
        1
    } else {
        0
    };
    let ry = if center.y < y0 {
        -1
    } else if center.y > y1 {
        1
    } else {
        0
    };
    if rx == 0 && ry == 0 {
        // Centre inside the tile: push out through the nearest open face.
        let faces = [
            (center.x - x0, Vec2::new(-1.0, 0.0), Point::new(-1, 0)),
            (x1 - center.x, Vec2::new(1.0, 0.0), Point::new(1, 0)),
            (center.y - y0, Vec2::new(0.0, -1.0), Point::new(0, -1)),
            (y1 - center.y, Vec2::new(0.0, 1.0), Point::new(0, 1)),
        ];
        let open = faces
            .iter()
            .filter(|(_, _, d)| !terrain.is_solid(tile + *d))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let (depth, n, _) = *open.or_else(|| faces.iter().min_by(|a, b| a.0.total_cmp(&b.0)))?;
        let point = center + n * depth;
        return Some((n, -(depth + radius), point));
    }
    if (rx != 0 && terrain.is_solid(tile + Point::new(rx, 0)))
        || (ry != 0 && terrain.is_solid(tile + Point::new(0, ry)))
    {
        return None;
    }
    let closest = Vec2::new(center.x.clamp(x0, x1), center.y.clamp(y0, y1));
    let d = center - closest;
    let dist = d.length();
    let n = if dist > 1e-6 {
        d / dist
    } else {
        Vec2::new(rx as f32, ry as f32).normalize_or_zero()
    };
    Some((n, dist - radius, closest))
}

#[cfg(test)]
mod tests {
    use super::*;
    use termarc_core::Rect;

    #[test]
    fn faces_corners_and_internal_seams() {
        let mut t = Terrain::new(10, 10);
        t.fill(Rect::new(0, 5, 10, 1), true); // a floor row
        // above the middle of tile (3,5): face contact, normal up
        let (n, gap, p) = circle_tile(&t, Point::new(3, 5), Vec2::new(3.5, 4.0), 0.5).unwrap();
        assert_eq!(n, Vec2::new(0.0, -1.0));
        assert!((gap - 0.5).abs() < 1e-6 && p == Vec2::new(3.5, 5.0));
        // the next tile's corner is an internal seam: no contact
        assert!(circle_tile(&t, Point::new(4, 5), Vec2::new(3.5, 4.0), 0.5).is_none());
        // a lone tile's corner is a real corner
        let mut lone = Terrain::new(10, 10);
        lone.set(Point::new(5, 5), true);
        let (n, gap, _) = circle_tile(&lone, Point::new(5, 5), Vec2::new(4.0, 4.0), 1.0).unwrap();
        assert!((n - Vec2::new(-1.0, -1.0).normalize_or_zero()).length() < 1e-5);
        assert!((gap - (2f32.sqrt() - 1.0)).abs() < 1e-5);
        // centre inside: pushed out of the nearest open face
        let (n, gap, _) = circle_tile(&t, Point::new(3, 5), Vec2::new(3.5, 5.2), 0.5).unwrap();
        assert_eq!(n, Vec2::new(0.0, -1.0));
        assert!((gap + 0.7).abs() < 1e-5);
    }

    #[test]
    fn filters_and_extents() {
        let c = Collider::compound(vec![
            Circle::new(Vec2::new(3.0, 4.0), 1.0),
            Circle::new(Vec2::ZERO, 0.5),
        ]);
        assert_eq!(c.bounding_radius(), 6.0);
        assert_eq!(c.min_radius(), 0.5);
        assert!(Collider::can_collide(0b10, 0b01, 0b01, 0b10));
        assert!(!Collider::can_collide(0b10, 0b01, 0b01, 0b01));
        assert_eq!(Collider::circle(1.0).with_restitution(3.0).restitution, 1.0);
    }
}
