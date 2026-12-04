//! # termarc
//!
//! A small entity-component-system game engine whose renderer is a pluggable backend.
//! The default backend draws to the terminal.
//!
//! ```no_run
//! use termarc::prelude::*;
//!
//! struct Pos(Point);
//!
//! fn main() -> termarc::Result<()> {
//!     App::new()
//!         .with_backend(TerminalBackend::new()?)
//!         .loop_mode(LoopMode::Reactive { max_wait: None })
//!         .with_plugin(DefaultPlugins)
//!         .with_actions(ActionMap::new().with_all(keys::directions()))
//!         .with_system(Stage::Startup, |w: &mut World| { w.spawn((Pos(Point::new(5, 5)),)); })
//!         .with_system(Stage::Update, |w: &mut World| {
//!             let Some(dir) = w.resource::<ActionState<Dir>>().first() else { return };
//!             for pos in w.query::<&mut Pos>().iter() { pos.0 += dir.offset(); }
//!         })
//!         .with_system(Stage::Render, |w: &mut World| {
//!             let mut frame = w.resource_mut::<Frame>();
//!             for pos in w.query::<&Pos>().iter() {
//!                 frame.layer(0).glyph(pos.0, Glyph::new('@').fg(Color::YELLOW));
//!             }
//!         })
//!         .run()
//! }
//! ```
//!
//! Crates: [`core`] (geometry, color, RNG), [`ecs`], [`input`], [`render`] (frames, layers,
//! backend traits, headless backend, UI helpers), [`engine`] (app, scheduler, loop, states),
//! [`grid`] (FOV, pathfinding, map generation, turn scheduling), [`physics`] (rigid bodies,
//! collisions, destructible terrain), [`particles`] (particle effects)
//! and `term` (terminal backend).

pub use termarc_core as core;

/// Sound: [`termarc_audio`] plus the system's audio device.
pub mod audio {
    pub use termarc_audio::*;

    /// The system's default sound device, or silence when there is none, when the `sound`
    /// feature is off, or when `TERMARC_AUDIO=off` (logged either way).
    pub fn default_output() -> Box<dyn AudioOutput> {
        if std::env::var("TERMARC_AUDIO").is_ok_and(|v| v == "off" || v == "0") {
            return Box::new(NullOutput::new());
        }
        #[cfg(feature = "sound")]
        match termarc_audio_cpal::CpalOutput::open() {
            Ok(out) => return Box::new(out),
            Err(e) => log::warn!("audio: {e}; continuing silently"),
        }
        Box::new(NullOutput::new())
    }

    /// [`AudioPlugin`] on the default device, or silent if `muted`.
    pub fn plugin(muted: bool) -> AudioPlugin {
        if muted {
            AudioPlugin::silent()
        } else {
            AudioPlugin::boxed(default_output())
        }
    }
}
pub use termarc_ecs as ecs;
pub use termarc_engine as engine;
#[cfg(feature = "gpu")]
pub use termarc_gpu as gpu;
pub use termarc_grid as grid;
pub use termarc_input as input;
pub use termarc_particles as particles;
pub use termarc_physics as physics;
pub use termarc_render as render;
#[cfg(feature = "term")]
pub use termarc_term as term;

pub use termarc_core::{Error, Result};

/// Everything a typical game needs.
pub mod prelude {
    pub use termarc_audio::{
        Audio, AudioPlugin, Bus, Capture, NullOutput, Params, Sound, Tween, VoiceId,
    };
    pub use termarc_core::{
        Attrs, Color, Dir, Error, Glyph, Mat4, Named, Point, Quat, Rect, Result, Rng, Size, Vec2,
        Vec3, Vec4,
    };
    pub use termarc_ecs::{
        Bundle, Commands, Entity, EventReader, Events, Res, ResMut, With, Without, World,
    };
    pub use termarc_engine::{
        Action, ActionMap, ActionState, App, AppExit, BackendRequests, Clock, DefaultPlugins,
        HoldMode, Input, IntoSystemConfig, Label, LoopMode, ManualClock, NextState, OnEnter,
        OnExit, Plugin, Recording, Redraw, ReplayEnd, ReplayOptions, ReplayStatus, Stage, State,
        StateHash, Time, Viewport, in_state, keys, resource_exists, state_in_stack,
    };
    #[cfg(feature = "gpu")]
    pub use termarc_gpu::{GpuBackend, GpuOptions};
    pub use termarc_grid::{DijkstraMap, EnergyScheduler, Grid, astar, fov, line, mapgen};
    pub use termarc_input::{
        InputEvent, KeyCode, KeyEvent, Modifiers, MouseButton, MouseEvent, MouseKind,
    };
    pub use termarc_particles::{
        ColorRamp, Emitter, OnHit, PARTICLES, ParticlePlugin, ParticleSpec, Particles,
    };
    pub use termarc_physics::{
        BodyKind, Circle, Collider, CollisionEvent, Contacts, DestructionPlugin, PHYSICS,
        PhysicsPlugin, PhysicsSettings, RigidBody, Rubble, Terrain, Tile, blast, inertia,
    };
    pub use termarc_render::mesh::{
        Animator, Camera3, Environment, Material, Mesh, MeshTexture, PointLight, Scene3D,
        ShadowCast, Skinning, model::Model,
    };
    pub use termarc_render::{
        Backend, BackendRequest, BorderStyle, BrailleCanvas, Camera, Cap, Capabilities, CellBuffer,
        ColorDepth, Frame, HalfBlockCanvas, HeadlessBackend, Image, LayerMut, Line, PixelFallback,
        PixelSpace, Points, Shape, Span, Style, ui,
    };
    #[cfg(feature = "term")]
    pub use termarc_term::TerminalBackend;
}
