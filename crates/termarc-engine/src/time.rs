//! Clocks, the [`Time`] resource and loop modes.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// A monotonic time source. Injected into the [`App`](crate::App) so tests can control time.
pub trait Clock: 'static {
    /// Time since an arbitrary fixed origin.
    fn now(&self) -> Duration;
}

/// Real wall-clock time.
#[derive(Debug, Clone, Copy)]
pub struct SystemClock(Instant);

impl Default for SystemClock {
    fn default() -> Self {
        SystemClock(Instant::now())
    }
}

impl Clock for SystemClock {
    fn now(&self) -> Duration {
        self.0.elapsed()
    }
}

/// A clock that only moves when told to. Clones share the same time.
#[derive(Debug, Clone, Default)]
pub struct ManualClock(Arc<AtomicU64>);

impl ManualClock {
    /// A clock at zero.
    pub fn new() -> Self {
        Self::default()
    }
    /// Move forward.
    pub fn advance(&self, d: Duration) {
        self.0.fetch_add(d.as_nanos() as u64, Ordering::SeqCst);
    }
    /// Jump to an absolute time.
    pub fn set(&self, t: Duration) {
        self.0.store(t.as_nanos() as u64, Ordering::SeqCst);
    }
}

impl Clock for ManualClock {
    fn now(&self) -> Duration {
        Duration::from_nanos(self.0.load(Ordering::SeqCst))
    }
}

/// How the main loop paces frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopMode {
    /// Run frames continuously at up to `fps` frames per second (realtime games).
    Continuous {
        /// Target frame rate.
        fps: u32,
    },
    /// Sleep until input arrives (or a redraw is requested, or `max_wait` passes), then run
    /// one frame. Turn-based games use this: zero CPU while waiting for the player.
    Reactive {
        /// Wake up at least this often even without input (`None` = never).
        max_wait: Option<Duration>,
    },
}

impl Default for LoopMode {
    fn default() -> Self {
        LoopMode::Continuous { fps: 60 }
    }
}

/// Frame timing, updated at the start of every frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Time {
    /// Time since the previous frame (clamped to `max_delta`).
    pub delta: Duration,
    /// Total (clamped) time since the first frame.
    pub elapsed: Duration,
    /// Frames run so far, including the current one.
    pub frame: u64,
    /// The fixed timestep.
    pub fixed_delta: Duration,
    /// Number of `FixedUpdate` runs this frame.
    pub fixed_steps: u32,
    /// Leftover fraction of a fixed step, for interpolating rendering (0..1).
    pub alpha: f32,
    /// Largest delta a single frame may contribute (prevents the "spiral of death").
    pub max_delta: Duration,
    pub(crate) accumulator: Duration,
    pub(crate) last_now: Option<Duration>,
}

impl Default for Time {
    fn default() -> Self {
        Time {
            delta: Duration::ZERO,
            elapsed: Duration::ZERO,
            frame: 0,
            fixed_delta: Duration::from_secs(1) / 60,
            fixed_steps: 0,
            alpha: 0.0,
            max_delta: Duration::from_millis(250),
            accumulator: Duration::ZERO,
            last_now: None,
        }
    }
}

impl Time {
    /// Delta in seconds.
    pub fn delta_secs(&self) -> f32 {
        self.delta.as_secs_f32()
    }

    /// Advance to `now`; returns how many fixed steps to run this frame.
    pub(crate) fn tick(&mut self, now: Duration) -> u32 {
        let raw = self
            .last_now
            .map_or(Duration::ZERO, |l| now.saturating_sub(l));
        self.last_now = Some(now);
        self.delta = raw.min(self.max_delta);
        self.elapsed += self.delta;
        self.frame += 1;
        self.accumulator += self.delta;
        let mut steps = 0;
        if !self.fixed_delta.is_zero() {
            while self.accumulator >= self.fixed_delta {
                self.accumulator -= self.fixed_delta;
                steps += 1;
            }
            self.alpha = self.accumulator.as_secs_f32() / self.fixed_delta.as_secs_f32();
        }
        self.fixed_steps = steps;
        steps
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn one_second_at_60hz_is_60_steps() {
        let mut t = Time::default();
        let mut total = 0;
        t.tick(Duration::ZERO);
        // 100 uneven frames totalling exactly 1s
        let mut now = Duration::ZERO;
        for i in 0..100 {
            now += Duration::from_millis(if i % 2 == 0 { 7 } else { 13 });
            total += t.tick(now);
        }
        assert_eq!(now, Duration::from_secs(1));
        assert_eq!(total, 60);
        assert!(t.alpha < 1.0);
    }

    #[test]
    fn huge_frame_is_clamped() {
        let mut t = Time::default();
        t.tick(Duration::ZERO);
        let steps = t.tick(Duration::from_secs(10));
        assert_eq!(t.delta, Duration::from_millis(250));
        assert_eq!(steps, 15); // 250ms / 16.67ms
    }

    #[test]
    fn alpha_is_leftover_fraction() {
        let mut t = Time {
            fixed_delta: Duration::from_millis(10),
            ..Time::default()
        };
        t.tick(Duration::ZERO);
        assert_eq!(t.tick(Duration::from_millis(25)), 2);
        assert!((t.alpha - 0.5).abs() < 1e-4);
    }

    #[test]
    fn manual_clock_shared() {
        let c = ManualClock::new();
        let c2 = c.clone();
        c.advance(Duration::from_millis(5));
        assert_eq!(c2.now(), Duration::from_millis(5));
        c2.set(Duration::from_secs(1));
        assert_eq!(c.now(), Duration::from_secs(1));
    }

    proptest! {
        /// No time is lost or invented: steps * fixed + accumulator == clamped elapsed.
        #[test]
        fn accumulator_conserves_time(frames in proptest::collection::vec(0u64..400, 1..200)) {
            let mut t = Time::default();
            t.tick(Duration::ZERO);
            let mut now = Duration::ZERO;
            let mut steps: u64 = 0;
            for ms in frames {
                now += Duration::from_millis(ms);
                steps += u64::from(t.tick(now));
                prop_assert!(t.delta <= t.max_delta);
                prop_assert!(t.accumulator < t.fixed_delta);
            }
            prop_assert_eq!(t.fixed_delta * steps as u32 + t.accumulator, t.elapsed);
        }
    }
}
