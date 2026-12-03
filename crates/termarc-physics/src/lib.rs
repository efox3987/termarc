//! 2D rigid-body physics for termarc.
//!
//! Add [`PhysicsPlugin`] and give entities a [`RigidBody`] (and a [`Collider`] to collide);
//! insert a [`Terrain`] resource for solid tiles. Every fixed step (`Stage::FixedUpdate`) the
//! plugin integrates bodies with semi-implicit Euler and resolves contacts (see the
//! `solver` module docs), so motion is independent of the frame rate and deterministic for
//! the same inputs. Hits are reported as [`CollisionEvent`]s; [`Contacts`] lists what is
//! touching. [`DestructionPlugin`] makes the terrain destructible: rock that loses its
//! support falls as [`Rubble`] and settles back into the terrain when it comes to rest. Systems that apply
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
mod collider;
mod destruct;
mod solver;
mod terrain;

pub use body::{BodyKind, RigidBody, inertia};
pub use collider::{Circle, Collider, layers};
pub use destruct::{
    Blast, DETACH, DestructionPlugin, DestructionSettings, DestructionStats, Rubble, SETTLE, blast,
    detach_system, install_destruction, settle_system, spawn_rubble,
};
pub use solver::{CollisionEvent, Contacts};
pub use terrain::{Chunk, Piece, Terrain, Tile};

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
    /// Upper bound on sub-steps per fixed step (fast bodies use more).
    pub max_substeps: u32,
    /// Velocity solver iterations per sub-step.
    pub iterations: u32,
    /// Approach speed below which contacts don't bounce (kills resting jitter).
    pub restitution_threshold: f32,
    /// Approach speed at which a contact is reported as a [`CollisionEvent`].
    pub event_speed: f32,
    /// Bodies slower than this (units/s)...
    pub sleep_linear: f32,
    /// ...and spinning slower than this (rad/s)...
    pub sleep_angular: f32,
    /// ...for this long (s) fall asleep.
    pub sleep_time: f32,
}

impl Default for PhysicsSettings {
    fn default() -> Self {
        PhysicsSettings {
            gravity: Vec2::new(0.0, 40.0),
            max_speed: 2_000.0,
            running: true,
            max_substeps: 4,
            iterations: 8,
            restitution_threshold: 3.0,
            event_speed: 2.0,
            sleep_linear: 1.0,
            sleep_angular: 0.5,
            sleep_time: 0.5,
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
    /// Sub-steps used by the last step.
    pub substeps: u32,
    /// Contact constraints in the last sub-step.
    pub contacts: usize,
}

/// Registers [`PhysicsSettings`], [`PhysicsStats`] and the integration system.
#[derive(Default)]
pub struct PhysicsPlugin {
    /// Initial settings (the resource can be changed at runtime).
    pub settings: PhysicsSettings,
}

impl Plugin for PhysicsPlugin {
    fn build(&self, app: &mut App) {
        install(app.world_mut(), self.settings);
        app.add_system(Stage::FixedUpdate, step.label(PHYSICS));
    }
}

/// Register the physics resources and events on a bare `World` (what the plugin does), for
/// running [`step`] without an `App`.
pub fn install(world: &mut World, settings: PhysicsSettings) {
    world.insert_resource(settings);
    world.insert_resource(PhysicsStats::default());
    world.insert_resource(Contacts::default());
    world.add_event::<CollisionEvent>();
}

/// Simulate one fixed step: `Time::fixed_delta` if a `Time` resource exists, else 1/60 s.
/// (The plugin's system; public for custom loops and tests.)
pub fn step(world: &mut World) {
    let settings = *world.resource::<PhysicsSettings>();
    if !settings.running {
        return;
    }
    let dt = world
        .get_resource::<Time>()
        .map_or(1.0 / 60.0, |t| t.fixed_delta.as_secs_f32());
    solver::simulate(world, dt);
    world.resource_mut::<PhysicsStats>().steps += 1;
}
