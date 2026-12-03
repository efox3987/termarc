use termarc_core::{Point, Rect};

/// Maps world coordinates onto a screen-space viewport, centred on `center`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Camera {
    /// World cell shown at the middle of the viewport.
    pub center: Point,
    /// Screen area the world is drawn into.
    pub viewport: Rect,
}

impl Camera {
    /// A camera over `viewport` looking at `center`.
    pub fn new(center: Point, viewport: Rect) -> Self {
        Camera { center, viewport }
    }

    /// Translation from world to screen.
    pub fn offset(&self) -> Point {
        self.viewport.center() - self.center
    }

    /// World → screen.
    pub fn world_to_screen(&self, p: Point) -> Point {
        p + self.offset()
    }

    /// Screen → world.
    pub fn screen_to_world(&self, p: Point) -> Point {
        p - self.offset()
    }

    /// Whether the world point is inside the viewport.
    pub fn is_visible(&self, p: Point) -> bool {
        self.viewport.contains(self.world_to_screen(p))
    }

    /// The world-space rect currently visible.
    pub fn visible_world_rect(&self) -> Rect {
        self.viewport.translate(-self.offset())
    }

    /// Centre on `target`, but clamp so the view never shows outside `bounds` (when the
    /// bounds are larger than the viewport). Useful for maps smaller/larger than the screen.
    pub fn follow_clamped(&mut self, target: Point, bounds: Rect) {
        let half_w = self.viewport.w / 2;
        let half_h = self.viewport.h / 2;
        let clamp = |v: i32, lo: i32, hi: i32| {
            if lo > hi {
                (lo + hi) / 2
            } else {
                v.clamp(lo, hi)
            }
        };
        self.center = Point::new(
            clamp(
                target.x,
                bounds.x + half_w,
                bounds.right() - (self.viewport.w - half_w),
            ),
            clamp(
                target.y,
                bounds.y + half_h,
                bounds.bottom() - (self.viewport.h - half_h),
            ),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn centering() {
        let cam = Camera::new(Point::new(50, 50), Rect::new(0, 0, 21, 11));
        assert_eq!(cam.world_to_screen(Point::new(50, 50)), Point::new(10, 5));
        assert!(cam.is_visible(Point::new(40, 45)));
        assert!(!cam.is_visible(Point::new(39, 45)));
        assert_eq!(cam.visible_world_rect(), Rect::new(40, 45, 21, 11));
    }

    #[test]
    fn follow_clamps_to_bounds() {
        let mut cam = Camera::new(Point::ZERO, Rect::new(0, 0, 20, 10));
        let bounds = Rect::new(0, 0, 100, 40);
        cam.follow_clamped(Point::new(1, 1), bounds);
        assert_eq!(cam.visible_world_rect().origin(), Point::new(0, 0));
        cam.follow_clamped(Point::new(99, 39), bounds);
        let v = cam.visible_world_rect();
        assert_eq!((v.right(), v.bottom()), (100, 40));
        cam.follow_clamped(Point::new(50, 20), bounds);
        assert_eq!(cam.center, Point::new(50, 20));
        // bounds smaller than the viewport: centre the map
        cam.follow_clamped(Point::new(0, 0), Rect::new(0, 0, 10, 4));
        assert!(
            cam.visible_world_rect()
                .contains_rect(&Rect::new(0, 0, 10, 4))
        );
    }

    proptest! {
        #[test]
        fn roundtrip(cx in -1000i32..1000, cy in -1000i32..1000, px in -1000i32..1000, py in -1000i32..1000,
                     w in 0i32..200, h in 0i32..200) {
            let cam = Camera::new(Point::new(cx, cy), Rect::new(3, 2, w, h));
            let p = Point::new(px, py);
            prop_assert_eq!(cam.screen_to_world(cam.world_to_screen(p)), p);
            prop_assert_eq!(cam.is_visible(p), cam.visible_world_rect().contains(p));
        }
    }
}
