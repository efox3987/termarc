//! Color ramps: a particle's color as a function of its age.

use termarc_core::Color;

/// A gradient over a particle's life (`t` from 0 = born to 1 = dead).
///
/// Ramps can be *quantized* to a few discrete colors. In a terminal every color change costs
/// bytes, so a ramp with ~6 steps keeps particle effects cheap to redraw while still reading
/// as a smooth fade (see the Phase 0 bandwidth numbers in `docs/ARCHITECTURE.md`).
#[derive(Clone, Debug, PartialEq)]
pub struct ColorRamp {
    stops: Vec<(f32, Color)>,
    steps: Option<u16>,
}

impl ColorRamp {
    /// A ramp through `stops` (`(t, color)`, sorted by `t`; at least one).
    pub fn new(stops: impl IntoIterator<Item = (f32, Color)>) -> Self {
        let mut stops: Vec<(f32, Color)> = stops
            .into_iter()
            .map(|(t, c)| (t.clamp(0.0, 1.0), c))
            .collect();
        assert!(!stops.is_empty(), "a color ramp needs at least one stop");
        stops.sort_by(|a, b| a.0.total_cmp(&b.0));
        ColorRamp { stops, steps: None }
    }

    /// One constant color.
    pub fn solid(color: Color) -> Self {
        Self::new([(0.0, color)])
    }

    /// Evenly spaced colors from born to dead.
    pub fn evenly(colors: &[Color]) -> Self {
        let n = colors.len().max(2) - 1;
        Self::new(
            colors
                .iter()
                .enumerate()
                .map(|(i, c)| (i as f32 / n as f32, *c)),
        )
    }

    /// Builder: snap to `n` discrete colors (sampled at the middle of each band).
    pub fn quantized(mut self, n: u16) -> Self {
        self.steps = Some(n.max(1));
        self
    }

    /// The color at life fraction `t` (clamped to 0..=1).
    pub fn sample(&self, t: f32) -> Color {
        let mut t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };
        if let Some(n) = self.steps {
            let n = f32::from(n);
            t = (((t * n).floor().min(n - 1.0)) + 0.5) / n;
        }
        let first = self.stops[0];
        if t <= first.0 {
            return first.1;
        }
        for w in self.stops.windows(2) {
            let ((t0, c0), (t1, c1)) = (w[0], w[1]);
            if t <= t1 {
                let span = t1 - t0;
                let f = if span > 0.0 { (t - t0) / span } else { 1.0 };
                return c0.lerp(c1, f);
            }
        }
        self.stops[self.stops.len() - 1].1
    }

    /// Engine exhaust / explosions: white-hot → yellow → orange → dark red.
    pub fn fire() -> Self {
        Self::evenly(&[
            Color::rgb(255, 255, 220),
            Color::rgb(255, 220, 80),
            Color::rgb(255, 140, 30),
            Color::rgb(200, 50, 20),
            Color::rgb(90, 20, 10),
        ])
        .quantized(6)
    }

    /// Smoke: grey fading to near-black.
    pub fn smoke() -> Self {
        Self::evenly(&[
            Color::rgb(170, 170, 170),
            Color::rgb(90, 90, 90),
            Color::rgb(35, 35, 35),
        ])
        .quantized(4)
    }

    /// Sparks: white → yellow, then a quick fade.
    pub fn sparks() -> Self {
        Self::new([
            (0.0, Color::rgb(255, 255, 255)),
            (0.4, Color::rgb(255, 230, 120)),
            (1.0, Color::rgb(140, 70, 20)),
        ])
        .quantized(4)
    }

    /// Rock dust in the colour of Cavefall's rock.
    pub fn dust() -> Self {
        Self::evenly(&[
            Color::rgb(200, 170, 130),
            Color::rgb(120, 95, 70),
            Color::rgb(60, 48, 36),
        ])
        .quantized(3)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::{prop_assert, proptest};

    #[test]
    fn sampling() {
        let r = ColorRamp::new([(0.0, Color::BLACK), (1.0, Color::WHITE)]);
        assert_eq!(r.sample(0.0), Color::BLACK);
        assert_eq!(r.sample(1.0), Color::WHITE);
        assert_eq!(r.sample(-5.0), Color::BLACK);
        assert_eq!(r.sample(9.0), Color::WHITE);
        assert_eq!(r.sample(f32::NAN), Color::BLACK);
        let (mid, _, _) = r.sample(0.5).to_rgb().unwrap();
        assert!((126..=129).contains(&mid));
        assert_eq!(ColorRamp::solid(Color::RED).sample(0.7), Color::RED);
        // stops are sorted on construction
        let back = ColorRamp::new([(1.0, Color::WHITE), (0.0, Color::BLACK)]);
        assert_eq!(back.sample(0.0), Color::BLACK);
    }

    #[test]
    fn quantized_ramp_has_n_colors() {
        let r = ColorRamp::new([(0.0, Color::BLACK), (1.0, Color::WHITE)]).quantized(4);
        let mut seen: Vec<Color> = (0..=1000).map(|i| r.sample(i as f32 / 1000.0)).collect();
        seen.dedup();
        assert_eq!(seen.len(), 4);
        for preset in [
            ColorRamp::fire(),
            ColorRamp::smoke(),
            ColorRamp::sparks(),
            ColorRamp::dust(),
        ] {
            let mut c: Vec<Color> = (0..=200).map(|i| preset.sample(i as f32 / 200.0)).collect();
            c.dedup();
            assert!(c.len() <= 6, "presets stay cheap to redraw");
        }
    }

    proptest! {
        #[test]
        fn samples_stay_between_neighbouring_stops(t in 0f32..=1.0) {
            let r = ColorRamp::new([(0.0, Color::rgb(0, 100, 200)), (0.5, Color::rgb(100, 100, 100)), (1.0, Color::rgb(200, 100, 0))]);
            let (red, g, b) = r.sample(t).to_rgb().unwrap();
            prop_assert!(g == 100);
            prop_assert!(i32::from(red) + i32::from(b) >= 198 && i32::from(red) + i32::from(b) <= 202);
        }
    }
}
