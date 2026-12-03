//! A scrolling camera with a dead zone.
//!
//! Every camera move redraws the whole terminal, so the camera only moves when the ship leaves
//! the middle half of the view, and then in steps of whole 4×2-cell blocks (8 dots). Flying
//! around inside the dead zone costs no extra bandwidth at all.

use termarc::prelude::*;

/// Camera steps (dots) — whole terminal cells in both directions.
pub const STEP: i32 = 8;

/// Top-left corner of the view, in dots (a resource).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Camera {
    /// Left edge (dots).
    pub x: i32,
    /// Top edge (dots).
    pub y: i32,
    placed: bool,
}

impl Camera {
    /// Forget the position: the next [`Camera::follow`] centres on the target.
    pub fn reset(&mut self) {
        self.placed = false;
    }

    /// Track `target` in a `view`-sized window (dots) over a `world`-sized level.
    pub fn follow(&mut self, target: Vec2, view: Size, world: Size) {
        let (vw, vh) = (i32::from(view.w), i32::from(view.h));
        let (ww, wh) = (i32::from(world.w), i32::from(world.h));
        let (tx, ty) = (target.x.round() as i32, target.y.round() as i32);
        if !self.placed {
            self.x = tx - vw / 2;
            self.y = ty - vh / 2;
            self.placed = true;
        } else {
            let (mx, my) = (vw / 4, vh / 4);
            if tx < self.x + mx {
                self.x = tx - mx;
            } else if tx > self.x + vw - mx {
                self.x = tx - (vw - mx);
            }
            if ty < self.y + my {
                self.y = ty - my;
            } else if ty > self.y + vh - my {
                self.y = ty - (vh - my);
            }
        }
        self.x = snap(self.x, vw, ww);
        self.y = snap(self.y, vh, wh);
    }
}

/// Snap to the step grid and keep the view inside the world (centred if the world is smaller).
fn snap(v: i32, view: i32, world: i32) -> i32 {
    if view >= world {
        return -((view - world) / 2);
    }
    let v = v.div_euclid(STEP) * STEP;
    v.clamp(0, (world - view).div_euclid(STEP) * STEP)
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: Size = Size::new(160, 92);
    const WORLD: Size = Size::new(320, 192);

    #[test]
    fn centres_then_holds_still_inside_the_dead_zone() {
        let mut c = Camera::default();
        c.follow(Vec2::new(150.0, 100.0), VIEW, WORLD);
        let start = c;
        assert_eq!((c.x % STEP, c.y % STEP), (0, 0));
        // wander around the middle half: no movement
        for (x, y) in [(130.0, 90.0), (175.0, 110.0), (150.0, 100.0)] {
            c.follow(Vec2::new(x, y), VIEW, WORLD);
            assert_eq!(c, start);
        }
        // leave it to the right: the camera follows in whole steps
        c.follow(Vec2::new(240.0, 100.0), VIEW, WORLD);
        assert!(c.x > start.x && c.x % STEP == 0);
        assert!(
            240 <= c.x + 160 - 40 + STEP,
            "ship back inside the zone (within a step)"
        );
    }

    #[test]
    fn stays_inside_the_level() {
        let mut c = Camera::default();
        c.follow(Vec2::new(-50.0, -50.0), VIEW, WORLD);
        assert_eq!((c.x, c.y), (0, 0));
        c.reset();
        c.follow(Vec2::new(1000.0, 1000.0), VIEW, WORLD);
        assert!(c.x + 160 <= 320 && c.y + 92 <= 192);
        // a level smaller than the view is centred
        let mut c = Camera::default();
        c.follow(Vec2::ZERO, Size::new(400, 92), WORLD);
        assert_eq!(c.x, -40);
    }
}
