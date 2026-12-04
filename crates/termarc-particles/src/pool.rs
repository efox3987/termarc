//! The particle pool, burst specs, simulation and drawing.

use std::ops::Range;
use termarc_core::{Point, Rng, Vec2};
use termarc_render::{BrailleCanvas, HalfBlockCanvas, Points};

use crate::ramp::ColorRamp;

/// Handle to a ramp registered with [`Particles::add_ramp`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct RampId(u16);

/// What a particle does when it would enter a solid cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OnHit {
    /// Fly through (no collision).
    Pass,
    /// Disappear.
    Die,
    /// Bounce, keeping this fraction of the speed (0..=1).
    Bounce(f32),
}

/// One live particle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Particle {
    /// Position (world units, e.g. Braille dots).
    pub pos: Vec2,
    /// Position at the previous update, for interpolated drawing.
    pub prev: Vec2,
    /// Velocity (units/s).
    pub vel: Vec2,
    /// Seconds alive.
    pub age: f32,
    /// Lifetime in seconds.
    pub life: f32,
    /// Color over life.
    pub ramp: RampId,
    /// Drag coefficient (1/s).
    pub drag: f32,
    /// Multiplier on [`Particles::gravity`].
    pub gravity: f32,
    /// Collision behaviour.
    pub on_hit: OnHit,
}

impl Particle {
    /// Life fraction 0..=1.
    pub fn t(&self) -> f32 {
        if self.life > 0.0 {
            (self.age / self.life).min(1.0)
        } else {
            1.0
        }
    }
}

/// How to spawn a group of particles.
#[derive(Clone, Debug, PartialEq)]
pub struct ParticleSpec {
    /// Speed range (units/s).
    pub speed: Range<f32>,
    /// Direction (radians, y down) the particles are aimed at...
    pub angle: f32,
    /// ...plus or minus this much (π = all directions).
    pub spread: f32,
    /// Lifetime range (s).
    pub life: Range<f32>,
    /// Color over life.
    pub ramp: RampId,
    /// Drag (1/s).
    pub drag: f32,
    /// Gravity multiplier.
    pub gravity: f32,
    /// Fraction of the emitter's velocity the particles inherit.
    pub inherit: f32,
    /// Particles start within this distance of the emit point.
    pub jitter: f32,
    /// Collision behaviour.
    pub on_hit: OnHit,
}

impl ParticleSpec {
    /// A spec with sensible defaults: all directions, 0.5–1 s life, no gravity, no collision.
    pub fn new(ramp: RampId) -> Self {
        ParticleSpec {
            speed: 10.0..30.0,
            angle: 0.0,
            spread: std::f32::consts::PI,
            life: 0.5..1.0,
            ramp,
            drag: 0.0,
            gravity: 0.0,
            inherit: 0.0,
            jitter: 0.0,
            on_hit: OnHit::Pass,
        }
    }
    /// Builder: speed range.
    pub fn speed(mut self, r: Range<f32>) -> Self {
        self.speed = r;
        self
    }
    /// Builder: aim direction and half-angle of the cone.
    pub fn cone(mut self, angle: f32, spread: f32) -> Self {
        self.angle = angle;
        self.spread = spread.abs();
        self
    }
    /// Builder: lifetime range.
    pub fn life(mut self, r: Range<f32>) -> Self {
        self.life = r;
        self
    }
    /// Builder: drag.
    pub fn drag(mut self, d: f32) -> Self {
        self.drag = d.max(0.0);
        self
    }
    /// Builder: gravity multiplier.
    pub fn gravity(mut self, g: f32) -> Self {
        self.gravity = g;
        self
    }
    /// Builder: inherited emitter velocity fraction.
    pub fn inherit(mut self, k: f32) -> Self {
        self.inherit = k;
        self
    }
    /// Builder: spawn jitter radius.
    pub fn jitter(mut self, r: f32) -> Self {
        self.jitter = r.max(0.0);
        self
    }
    /// Builder: collision behaviour.
    pub fn on_hit(mut self, h: OnHit) -> Self {
        self.on_hit = h;
        self
    }
}

fn lerp_range(rng: &mut Rng, r: &Range<f32>) -> f32 {
    if r.end > r.start {
        r.start + (r.end - r.start) * rng.next_f32()
    } else {
        r.start
    }
}

/// All live particles (a resource). Fixed capacity: when full, new particles are dropped (and
/// counted) instead of growing without bound.
#[derive(Clone, Debug)]
pub struct Particles {
    live: Vec<Particle>,
    capacity: usize,
    ramps: Vec<ColorRamp>,
    rng: Rng,
    /// Gravity acceleration (units/s²).
    pub gravity: Vec2,
    /// Particles not spawned because the pool was full.
    pub dropped: u64,
    /// Particles spawned so far.
    pub spawned: u64,
    /// Set false to freeze every particle (pause menus); [`Particles::update`] does nothing.
    pub running: bool,
}

impl Particles {
    /// An empty pool holding up to `capacity` particles, with its own RNG (so effects never
    /// disturb gameplay randomness).
    pub fn new(capacity: usize, seed: u64) -> Self {
        Particles {
            live: Vec::with_capacity(capacity),
            capacity,
            ramps: Vec::new(),
            rng: Rng::seed_from_u64(seed),
            gravity: Vec2::new(0.0, 40.0),
            dropped: 0,
            spawned: 0,
            running: true,
        }
    }

    /// Register a ramp.
    pub fn add_ramp(&mut self, ramp: ColorRamp) -> RampId {
        assert!(self.ramps.len() < usize::from(u16::MAX), "too many ramps");
        self.ramps.push(ramp);
        RampId((self.ramps.len() - 1) as u16)
    }

    /// A registered ramp.
    pub fn ramp(&self, id: RampId) -> &ColorRamp {
        &self.ramps[usize::from(id.0)]
    }

    /// Live particles.
    pub fn iter(&self) -> impl Iterator<Item = &Particle> {
        self.live.iter()
    }

    /// Number of live particles.
    pub fn len(&self) -> usize {
        self.live.len()
    }

    /// Whether no particles are alive.
    pub fn is_empty(&self) -> bool {
        self.live.is_empty()
    }

    /// Maximum live particles.
    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// Remove every particle.
    pub fn clear(&mut self) {
        self.live.clear();
    }

    /// Add one particle (dropped if the pool is full). Returns whether it was added.
    pub fn push(&mut self, p: Particle) -> bool {
        if self.live.len() >= self.capacity {
            self.dropped += 1;
            return false;
        }
        self.spawned += 1;
        self.live.push(p);
        true
    }

    /// Spawn `count` particles at `pos` following `spec`; `base_vel` is the emitter's
    /// velocity (see [`ParticleSpec::inherit`]). Returns how many were added.
    pub fn burst(&mut self, spec: &ParticleSpec, count: usize, pos: Vec2, base_vel: Vec2) -> usize {
        let mut added = 0;
        for _ in 0..count {
            let angle = spec.angle + spec.spread * (self.rng.next_f32() * 2.0 - 1.0);
            let speed = lerp_range(&mut self.rng, &spec.speed);
            let life = lerp_range(&mut self.rng, &spec.life);
            let offset = if spec.jitter > 0.0 {
                Vec2::from_angle(self.rng.next_f32() * std::f32::consts::TAU)
                    * (spec.jitter * self.rng.next_f32())
            } else {
                Vec2::ZERO
            };
            let p = pos + offset;
            added += usize::from(self.push(Particle {
                pos: p,
                prev: p,
                vel: Vec2::from_angle(angle) * speed + base_vel * spec.inherit,
                age: 0.0,
                life,
                ramp: spec.ramp,
                drag: spec.drag,
                gravity: spec.gravity,
                on_hit: spec.on_hit,
            }));
        }
        added
    }

    /// Advance every particle by `dt`; `solid` reports blocked cells for colliding particles.
    /// Dead particles are removed (order is not preserved).
    pub fn update(&mut self, dt: f32, solid: impl Fn(Point) -> bool) {
        if !self.running {
            // keep interpolation still while frozen
            for p in &mut self.live {
                p.prev = p.pos;
            }
            return;
        }
        let g = self.gravity;
        let mut i = 0;
        while i < self.live.len() {
            let p = &mut self.live[i];
            p.age += dt;
            p.prev = p.pos;
            let mut alive = p.age < p.life;
            if alive {
                p.vel += g * (p.gravity * dt);
                p.vel /= 1.0 + p.drag * dt;
                let next = p.pos + p.vel * dt;
                match p.on_hit {
                    OnHit::Pass => p.pos = next,
                    _ if !solid(next.floor_point()) => p.pos = next,
                    OnHit::Die => alive = false,
                    OnHit::Bounce(k) => {
                        // reflect on whichever axis moved into rock (both at a corner)
                        let hit_x = solid(Vec2::new(next.x, p.pos.y).floor_point());
                        let hit_y = solid(Vec2::new(p.pos.x, next.y).floor_point());
                        let (fx, fy) = match (hit_x, hit_y) {
                            (false, false) | (true, true) => (true, true),
                            (x, y) => (x, y),
                        };
                        if fx {
                            p.vel.x = -p.vel.x;
                        }
                        if fy {
                            p.vel.y = -p.vel.y;
                        }
                        p.vel *= k.clamp(0.0, 1.0);
                        // stay put this step; only move along a free axis
                        let slide = Vec2::new(
                            if fx { p.pos.x } else { next.x },
                            if fy { p.pos.y } else { next.y },
                        );
                        if !solid(slide.floor_point()) {
                            p.pos = slide;
                        }
                    }
                }
                alive &= p.pos.is_finite();
            }
            if alive {
                i += 1;
            } else {
                self.live.swap_remove(i);
            }
        }
    }

    /// Plot every particle as one Braille dot at its interpolated position minus `origin`
    /// (e.g. a camera offset in dots).
    pub fn draw_braille(&self, canvas: &mut BrailleCanvas, alpha: f32, origin: Vec2) {
        for p in &self.live {
            let at = p.prev.lerp(p.pos, alpha.clamp(0.0, 1.0)) - origin;
            canvas.plot(at.x, at.y, self.ramp(p.ramp).sample(p.t()));
        }
    }

    /// Every live particle as a [`Points`] batch (positions minus `origin`, interpolated by
    /// `alpha`, coloured by their ramps), for backends that draw pixels.
    pub fn to_points(&self, alpha: f32, origin: Vec2, size: f32) -> Points {
        let a = alpha.clamp(0.0, 1.0);
        let mut points = Points {
            positions: Vec::with_capacity(self.live.len()),
            colors: Vec::with_capacity(self.live.len()),
            size,
        };
        for p in &self.live {
            points.positions.push(p.prev.lerp(p.pos, a) - origin);
            points.colors.push(self.ramp(p.ramp).sample(p.t()));
        }
        points
    }

    /// Plot every particle as one half-block pixel.
    pub fn draw_half_blocks(&self, canvas: &mut HalfBlockCanvas, alpha: f32, origin: Vec2) {
        for p in &self.live {
            let at = p.prev.lerp(p.pos, alpha.clamp(0.0, 1.0)) - origin;
            canvas.plot(at.x, at.y, self.ramp(p.ramp).sample(p.t()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::{any, prop_assert, proptest};
    use termarc_core::Color;

    const DT: f32 = 1.0 / 60.0;

    #[test]
    fn to_points_matches_the_braille_positions_and_ramps() {
        let (mut p, r) = pool();
        one(
            &mut p,
            Vec2::new(4.0, 6.0),
            Vec2::new(60.0, 0.0),
            r,
            OnHit::Pass,
        );
        one(&mut p, Vec2::new(10.0, 2.0), Vec2::ZERO, r, OnHit::Pass);
        p.update(DT, |_| false);
        let pts = p.to_points(0.5, Vec2::new(1.0, 1.0), 0.8);
        assert_eq!(pts.positions.len(), 2);
        assert_eq!(pts.colors.len(), 2);
        assert_eq!(pts.size, 0.8);
        // halfway between prev (4) and pos (5), minus the origin
        assert!(
            (pts.positions[0].x - 3.5).abs() < 1e-4,
            "{:?}",
            pts.positions[0]
        );
        assert_eq!(pts.positions[1], Vec2::new(9.0, 1.0));
        assert!(pts.colors.iter().all(|c| *c == termarc_core::Color::WHITE));
    }

    fn pool() -> (Particles, RampId) {
        let mut p = Particles::new(1000, 1);
        let r = p.add_ramp(ColorRamp::solid(Color::WHITE));
        (p, r)
    }

    fn one(p: &mut Particles, pos: Vec2, vel: Vec2, ramp: RampId, on_hit: OnHit) {
        p.push(Particle {
            pos,
            prev: pos,
            vel,
            age: 0.0,
            life: 100.0,
            ramp,
            drag: 0.0,
            gravity: 0.0,
            on_hit,
        });
    }

    #[test]
    fn capacity_and_lifetime() {
        let mut p = Particles::new(50, 1);
        let r = p.add_ramp(ColorRamp::solid(Color::WHITE));
        let spec = ParticleSpec::new(r).life(0.5..1.0);
        assert_eq!(p.burst(&spec, 80, Vec2::ZERO, Vec2::ZERO), 50);
        assert_eq!((p.len(), p.dropped, p.spawned), (50, 30, 50));
        for _ in 0..29 {
            p.update(DT, |_| false);
        }
        assert!(p.iter().all(|q| q.age < q.life));
        for _ in 0..32 {
            p.update(DT, |_| false);
        }
        assert!(p.is_empty(), "everyone dies within their max life");
    }

    #[test]
    fn gravity_and_drag() {
        let (mut p, r) = pool();
        p.gravity = Vec2::new(0.0, 60.0);
        p.push(Particle {
            pos: Vec2::ZERO,
            prev: Vec2::ZERO,
            vel: Vec2::ZERO,
            age: 0.0,
            life: 10.0,
            ramp: r,
            drag: 0.0,
            gravity: 1.0,
            on_hit: OnHit::Pass,
        });
        p.push(Particle {
            pos: Vec2::ZERO,
            prev: Vec2::ZERO,
            vel: Vec2::new(100.0, 0.0),
            age: 0.0,
            life: 10.0,
            ramp: r,
            drag: 5.0,
            gravity: 0.0,
            on_hit: OnHit::Pass,
        });
        for _ in 0..60 {
            p.update(DT, |_| false);
        }
        let falling = p.iter().find(|q| q.gravity == 1.0).unwrap();
        assert!((falling.vel.y - 60.0).abs() < 1e-3);
        let dragged = p.iter().find(|q| q.drag == 5.0).unwrap();
        let expected = 100.0 / (1.0 + 5.0 * DT).powi(60); // ≈ e^-5 × 100 for small steps
        assert!(
            (dragged.vel.x - expected).abs() < 1e-3,
            "{} vs {expected}",
            dragged.vel.x
        );
    }

    #[test]
    fn die_and_bounce_on_walls() {
        let (mut p, r) = pool();
        let wall = |c: Point| c.x >= 10;
        one(
            &mut p,
            Vec2::new(5.0, 5.5),
            Vec2::new(120.0, 0.0),
            r,
            OnHit::Die,
        );
        one(
            &mut p,
            Vec2::new(5.0, 5.5),
            Vec2::new(120.0, 30.0),
            r,
            OnHit::Bounce(0.5),
        );
        one(
            &mut p,
            Vec2::new(5.0, 5.5),
            Vec2::new(120.0, 0.0),
            r,
            OnHit::Pass,
        );
        for _ in 0..10 {
            p.update(DT, wall);
        }
        assert_eq!(p.len(), 2, "the dying one is gone");
        let b = p
            .iter()
            .find(|q| matches!(q.on_hit, OnHit::Bounce(_)))
            .unwrap();
        assert!(
            b.vel.x < 0.0 && (b.vel.x + 60.0).abs() < 1e-3,
            "reflected and halved: {:?}",
            b.vel
        );
        assert!(b.vel.y > 0.0, "kept moving along the wall");
        assert!(b.pos.x < 10.0);
        assert!(
            p.iter().any(|q| q.pos.x > 10.0),
            "pass-through ignores walls"
        );
    }

    #[test]
    fn paused_pool_freezes() {
        let (mut p, r) = pool();
        one(&mut p, Vec2::ZERO, Vec2::new(60.0, 0.0), r, OnHit::Pass);
        p.update(DT, |_| false);
        p.running = false;
        let before = *p.iter().next().unwrap();
        for _ in 0..100 {
            p.update(DT, |_| false);
        }
        let after = *p.iter().next().unwrap();
        assert_eq!((after.pos, after.age), (before.pos, before.age));
        assert_eq!(after.prev, after.pos, "no interpolation smear while paused");
    }

    #[test]
    fn deterministic_bursts() {
        let run = || {
            let (mut p, r) = pool();
            p.burst(
                &ParticleSpec::new(r).jitter(2.0),
                100,
                Vec2::new(3.0, 4.0),
                Vec2::new(10.0, 0.0),
            );
            p.iter()
                .map(|q| (q.pos.x.to_bits(), q.vel.y.to_bits()))
                .collect::<Vec<_>>()
        };
        assert_eq!(run(), run());
    }

    #[test]
    fn draws_with_interpolation() {
        let (mut p, r) = pool();
        one(
            &mut p,
            Vec2::new(0.0, 0.0),
            Vec2::new(60.0, 0.0),
            r,
            OnHit::Pass,
        );
        p.update(DT, |_| false); // prev x=0, pos x=1
        let mut c = BrailleCanvas::new(4, 1);
        p.draw_braille(&mut c, 0.0, Vec2::ZERO);
        assert!(c.get(Point::new(0, 0)));
        let mut c = BrailleCanvas::new(4, 1);
        p.draw_braille(&mut c, 1.0, Vec2::ZERO);
        assert!(c.get(Point::new(1, 0)) && !c.get(Point::new(0, 0)));
        let mut h = HalfBlockCanvas::new(4, 1);
        p.draw_half_blocks(&mut h, 1.0, Vec2::new(1.0, 0.0));
        assert!(
            h.get(Point::new(0, 0)).is_some(),
            "origin offsets the drawing"
        );
    }

    proptest! {
        #[test]
        fn bursts_respect_the_spec(angle in -3.0f32..3.0, spread in 0f32..1.0, lo in 0f32..50.0, extra in 0f32..50.0, inherit in 0f32..1.0) {
            let (mut p, r) = pool();
            let base = Vec2::new(7.0, -3.0);
            let spec = ParticleSpec::new(r).cone(angle, spread).speed(lo..lo + extra).inherit(inherit);
            p.burst(&spec, 200, Vec2::ZERO, base);
            for q in p.iter() {
                let own = q.vel - base * inherit;
                prop_assert!(own.length() >= lo - 1e-3 && own.length() <= lo + extra + 1e-3);
                if own.length() > 1e-2 {
                    let diff = (own.angle() - angle + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI;
                    prop_assert!(diff.abs() <= spread + 1e-3, "angle off by {diff}");
                }
            }
        }

        /// Colliding particles never end an update inside rock, whatever the terrain.
        #[test]
        fn colliding_particles_stay_out_of_rock(seed in any::<u64>(), bounce in 0f32..1.0) {
            let mut rng = Rng::seed_from_u64(seed);
            let rocks: std::collections::HashSet<Point> = (0..120).map(|_| Point::new(rng.range(0, 40), rng.range(0, 40))).collect();
            let solid = |c: Point| c.x < 0 || c.y < 0 || c.x >= 40 || c.y >= 40 || rocks.contains(&c);
            let (mut p, r) = pool();
            p.gravity = Vec2::new(0.0, 80.0);
            let spec = ParticleSpec::new(r).speed(20.0..200.0).life(2.0..3.0).gravity(1.0).on_hit(OnHit::Bounce(bounce));
            for _ in 0..10 {
                let at = Vec2::new(rng.range(1, 39) as f32 + 0.5, rng.range(1, 39) as f32 + 0.5);
                if !solid(at.floor_point()) {
                    p.burst(&spec, 20, at, Vec2::ZERO);
                }
            }
            for _ in 0..120 {
                p.update(DT, solid);
                for q in p.iter() {
                    prop_assert!(!solid(q.pos.floor_point()), "particle in rock at {:?}", q.pos);
                }
            }
        }
    }
}
