//! 2D rigid-body physics for termarc.
//!
//! Add [`PhysicsPlugin`] and give entities a [`RigidBody`]. Every fixed step
//! (`Stage::FixedUpdate`) the plugin integrates all bodies with semi-implicit Euler, so motion
//! is independent of the frame rate and deterministic for the same inputs. Systems that apply
//! forces should run in `FixedUpdate` *before* [`PHYSICS`]; drawing uses
//! [`RigidBody::interpolated`] with `Time::alpha` to stay smooth between steps.
//!
//! ```
//! use termarc_core::Vec2;
//! use termarc_ecs::World;
//! use termarc_engine::{App, IntoSystemConfig, Stage};
//! use termarc_physics::{PHYSICS, PhysicsPlugin, RigidBody, inertia};
//!
//! struct Ship;
//! let mut app = App::new().with_plugin(PhysicsPlugin::default());
//! app.world_mut().spawn((Ship, RigidBody::dynamic(2.0, inertia::disc(2.0, 3.0)).at(Vec2::new(0.0, 0.0))));
//! app.add_system(Stage::FixedUpdate, (|w: &mut World| {
//!     for body in w.query::<&mut RigidBody>().with::<Ship>().iter() {
//!         let up = body.dir_to_world(Vec2::new(0.0, -1.0));
//!         body.apply_force(up * 100.0); // thrust
//!     }
//! }).before(PHYSICS));
//! ```

mod body;

pub use body::{BodyKind, RigidBody, inertia};

use termarc_core::Vec2;
use termarc_ecs::World;
use termarc_engine::{App, IntoSystemConfig, Label, Plugin, Stage, Time};

/// Label of the integration system: order force-applying systems `.before(PHYSICS)` and
/// systems reading post-step state `.after(PHYSICS)`.
pub const PHYSICS: Label = Label("physics");

/// World-wide physics settings (a resource).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhysicsSettings {
    /// Gravity acceleration (units/s², +y is down).
    pub gravity: Vec2,
    /// Safety cap on any body's speed (units/s).
    pub max_speed: f32,
    /// Set false to freeze the simulation (pause menus).
    pub running: bool,
}

impl Default for PhysicsSettings {
    fn default() -> Self {
        PhysicsSettings {
            gravity: Vec2::new(0.0, 40.0),
            max_speed: 2_000.0,
            running: true,
        }
    }
}

/// Step counters (a resource), handy for tests and debug overlays.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PhysicsStats {
    /// Fixed steps simulated.
    pub steps: u64,
    /// Bodies integrated in the last step.
    pub bodies: usize,
}

/// Registers [`PhysicsSettings`], [`PhysicsStats`] and the integration system.
#[derive(Default)]
pub struct PhysicsPlugin {
    /// Initial settings (the resource can be changed at runtime).
    pub settings: PhysicsSettings,
}

impl Plugin for PhysicsPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(self.settings);
        app.insert_resource(PhysicsStats::default());
        app.add_system(Stage::FixedUpdate, step.label(PHYSICS));
    }
}

/// Integrate every body by one fixed step (the plugin's system; public for custom loops).
pub fn step(world: &mut World) {
    let settings = *world.resource::<PhysicsSettings>();
    if !settings.running {
        return;
    }
    let dt = world.resource::<Time>().fixed_delta.as_secs_f32();
    let mut n = 0;
    for body in world.query::<&mut RigidBody>().iter() {
        body.integrate(dt, settings.gravity, settings.max_speed);
        n += 1;
    }
    let mut stats = world.resource_mut::<PhysicsStats>();
    stats.steps += 1;
    stats.bodies = n;
}
