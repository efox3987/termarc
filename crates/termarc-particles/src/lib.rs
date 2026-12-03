//! Particle effects for termarc.
//!
//! A [`Particles`] resource holds a fixed-capacity pool of point particles with their own RNG.
//! Spawn them in bursts ([`Particles::burst`] with a [`ParticleSpec`]) or continuously from
//! [`Emitter`] components; [`ParticlePlugin`] simulates them every fixed step (so effects are
//! deterministic and replayable) and can make them collide with any grid-like resource, e.g. a
//! physics `Terrain`. Draw them into a `BrailleCanvas` (one dot each) with
//! [`Particles::draw_braille`]; colors come from quantized [`ColorRamp`]s, which keeps redraws
//! cheap in a terminal.
//!
//! ```
//! use termarc_core::{Point, Vec2};
//! use termarc_engine::App;
//! use termarc_particles::{ColorRamp, OnHit, ParticlePlugin, ParticleSpec, Particles};
//!
//! struct Rock(Vec<Point>);
//! let mut app = App::new()
//!     .with_plugin(ParticlePlugin::new(2_000).with_solid(|r: &Rock, p| r.0.contains(&p)));
//! app.insert_resource(Rock(vec![Point::new(5, 5)]));
//! let mut particles = app.world().resource_mut::<Particles>();
//! let fire = particles.add_ramp(ColorRamp::fire());
//! let sparks = ParticleSpec::new(fire).speed(20.0..60.0).gravity(1.0).on_hit(OnHit::Bounce(0.4));
//! particles.burst(&sparks, 50, Vec2::new(10.0, 10.0), Vec2::ZERO);
//! ```

mod pool;
mod ramp;

pub use pool::{OnHit, Particle, ParticleSpec, Particles, RampId};
pub use ramp::ColorRamp;

use std::rc::Rc;
use termarc_core::{Point, Vec2};
use termarc_ecs::{Component, World};
use termarc_engine::{App, IntoSystemConfig, Label, Plugin, Stage, Time};

/// Label of the particle update system (`FixedUpdate`).
pub const PARTICLES: Label = Label("particles");

/// Continuous emission, e.g. engine exhaust. The game keeps `pos`/`vel` (and `active`) in sync
/// with whatever the emitter is attached to.
#[derive(Clone, Debug, PartialEq)]
pub struct Emitter {
    /// What to emit.
    pub spec: ParticleSpec,
    /// Particles per second.
    pub rate: f32,
    /// Emit point.
    pub pos: Vec2,
    /// Emitter velocity (see [`ParticleSpec::inherit`]).
    pub vel: Vec2,
    /// Emit only while true.
    pub active: bool,
    carry: f32,
}

impl Emitter {
    /// An active emitter at the origin.
    pub fn new(spec: ParticleSpec, rate: f32) -> Self {
        Emitter {
            spec,
            rate: rate.max(0.0),
            pos: Vec2::ZERO,
            vel: Vec2::ZERO,
            active: true,
            carry: 0.0,
        }
    }

    /// Particles due over `dt` seconds. Fractions carry over, so the long-run rate is exact
    /// however time is sliced.
    pub fn due(&mut self, dt: f32) -> usize {
        if !self.active {
            self.carry = 0.0;
            return 0;
        }
        self.carry += self.rate * dt;
        // tolerate f32 rounding (1.9999999 counts as 2)
        let n = (self.carry + 1e-4).floor();
        self.carry -= n;
        n as usize
    }
}

type Updater = Rc<dyn Fn(&World, f32)>;

/// Adds the [`Particles`] resource and a `FixedUpdate` system that emits from [`Emitter`]s and
/// advances every particle.
pub struct ParticlePlugin {
    capacity: usize,
    seed: u64,
    gravity: Vec2,
    updater: Updater,
}

impl ParticlePlugin {
    /// A pool of `capacity` particles, no collision.
    pub fn new(capacity: usize) -> Self {
        ParticlePlugin {
            capacity,
            seed: 0x5EED,
            gravity: Vec2::new(0.0, 40.0),
            updater: Rc::new(|w: &World, dt: f32| {
                w.resource_mut::<Particles>().update(dt, |_| false);
            }),
        }
    }

    /// Builder: RNG seed for particle randomness.
    pub fn with_seed(mut self, seed: u64) -> Self {
        self.seed = seed;
        self
    }

    /// Builder: gravity acceleration.
    pub fn with_gravity(mut self, g: Vec2) -> Self {
        self.gravity = g;
        self
    }

    /// Builder: collide with cells for which `solid(&resource, cell)` is true, where the
    /// resource is the world's `R` (no collision while it is absent). For a physics terrain:
    /// `.with_solid(|t: &Terrain, p| t.is_solid(p))`.
    pub fn with_solid<R: Component>(mut self, solid: fn(&R, Point) -> bool) -> Self {
        self.updater = Rc::new(move |w: &World, dt: f32| {
            let r = w.get_resource::<R>();
            w.resource_mut::<Particles>()
                .update(dt, |p| r.as_deref().is_some_and(|r| solid(r, p)));
        });
        self
    }
}

impl Plugin for ParticlePlugin {
    fn build(&self, app: &mut App) {
        let mut particles = Particles::new(self.capacity, self.seed);
        particles.gravity = self.gravity;
        app.insert_resource(particles);
        let updater = self.updater.clone();
        app.add_system(
            Stage::FixedUpdate,
            (move |w: &mut World| {
                let dt = w
                    .get_resource::<Time>()
                    .map_or(1.0 / 60.0, |t| t.fixed_delta.as_secs_f32());
                if w.resource::<Particles>().running {
                    emit(w, dt);
                }
                updater(w, dt);
            })
            .label(PARTICLES),
        );
    }
}

/// Emit from every [`Emitter`] for `dt` seconds (part of the plugin's system).
pub fn emit(world: &World, dt: f32) {
    let mut particles = world.resource_mut::<Particles>();
    for e in world.query::<&mut Emitter>().iter() {
        let n = e.due(dt);
        if n > 0 {
            particles.burst(&e.spec, n, e.pos, e.vel);
        }
    }
}
