//! Positional sound: where the listener is, where sounds are, how far and which side.

use termarc_core::Vec2;

/// Where the player hears from: a position, the direction it faces, and which way is right.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Listener {
    /// Position, in the game's world units.
    pub pos: Vec2,
    /// Unit vector the listener faces.
    pub forward: Vec2,
    /// Unit vector to the listener's right.
    pub right: Vec2,
}

impl Default for Listener {
    fn default() -> Listener {
        Listener::new(Vec2::new(0.0, 0.0), 0.0)
    }
}

impl Listener {
    /// A listener in maths axes (y up): `yaw` 0 faces +x, positive turns counter-clockwise
    /// (to the left).
    pub fn new(pos: Vec2, yaw: f32) -> Listener {
        let forward = Vec2::from_angle(yaw);
        Listener {
            pos,
            forward,
            right: Vec2::new(forward.y, -forward.x),
        }
    }

    /// A listener in screen or grid axes (y down, like terminal cells and termarc's grid
    /// worlds): `yaw` 0 faces +x, positive turns clockwise on screen (to the right).
    pub fn screen(pos: Vec2, yaw: f32) -> Listener {
        let forward = Vec2::from_angle(yaw);
        Listener {
            pos,
            forward,
            right: Vec2::new(-forward.y, forward.x),
        }
    }
}

/// Where a sound is and how it carries.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spatial {
    /// Position, in the same units as the [`Listener`].
    pub pos: Vec2,
    /// Within this distance, full volume.
    pub near: f32,
    /// At and beyond this distance, silent (the fade starts halfway).
    pub far: f32,
    /// 0 (clear line of sight) to 1 (behind thick walls): muffles and quiets the sound. The
    /// game decides it (for example by casting a ray from listener to source).
    pub occlusion: f32,
}

impl Spatial {
    /// A sound at `pos`, full volume within 1 unit, gone beyond 30.
    pub fn at(pos: Vec2) -> Spatial {
        Spatial {
            pos,
            near: 1.0,
            far: 30.0,
            occlusion: 0.0,
        }
    }

    /// With a carrying range.
    pub fn range(mut self, near: f32, far: f32) -> Spatial {
        self.near = near;
        self.far = far;
        self
    }

    /// With occlusion.
    pub fn occluded(mut self, amount: f32) -> Spatial {
        self.occlusion = amount;
        self
    }

    pub(crate) fn sanitised(mut self) -> Spatial {
        let fin = |v: f32, d: f32| if v.is_finite() { v } else { d };
        self.pos = if self.pos.is_finite() {
            self.pos
        } else {
            Vec2::new(0.0, 0.0)
        };
        self.near = fin(self.near, 1.0).max(1e-3);
        self.far = fin(self.far, 30.0).max(self.near * 1.01);
        self.occlusion = fin(self.occlusion, 0.0).clamp(0.0, 1.0);
        self
    }
}

/// Gain and pan for a sound at `s` heard by `l`:
/// - gain falls as `near / distance` beyond `near`, fading to 0 between `far / 2` and `far`;
///   sounds behind the listener are a little quieter;
/// - pan is the sideways component of the direction (−1 left … 1 right), narrowing for
///   sounds very close (inside `near`), so walking through a sound doesn't flip it.
pub fn gain_and_pan(l: &Listener, s: &Spatial) -> (f32, f32) {
    let d = s.pos - l.pos;
    let dist = d.length();
    if dist < 1e-5 {
        return (1.0, 0.0);
    }
    let inv = s.near / dist.max(s.near);
    let half = s.far * 0.5;
    let fade = 1.0 - ((dist - half) / half).clamp(0.0, 1.0);
    let dir = d / dist;
    let ahead = dir.dot(l.forward);
    let behind = if ahead < 0.0 { 1.0 + 0.2 * ahead } else { 1.0 };
    let width = (dist / s.near).min(1.0);
    let pan = (dir.dot(l.right) * width).clamp(-1.0, 1.0);
    (inv * fade * behind, pan)
}

/// The low-pass cutoff for an occlusion amount (20 kHz open, about 500 Hz fully occluded;
/// geometric, so it sounds even).
pub fn occlusion_cutoff(amount: f32) -> f32 {
    20_000.0 * (500.0f32 / 20_000.0).powf(amount.clamp(0.0, 1.0))
}

/// The extra gain for an occlusion amount (down to half when fully occluded).
pub fn occlusion_gain(amount: f32) -> f32 {
    1.0 - 0.5 * amount.clamp(0.0, 1.0)
}
