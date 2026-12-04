//! The termarc engine core.
//!
//! An [`App`] owns a [`World`](termarc_ecs::World), a set of staged [`Schedule`]s and a
//! [`Backend`](termarc_render::Backend). Each frame it:
//!
//! 1. waits according to the [`LoopMode`] (fixed frame rate, or until input arrives),
//! 2. swaps event buffers, updates [`Time`], and feeds backend input into [`Input`] /
//!    [`ActionState`]s,
//! 3. runs `First`, `FixedUpdate` ×N (fixed-timestep accumulator), `PreUpdate`, `Update`,
//!    applies state transitions, `PostUpdate`, `Render`,
//! 4. hands the [`Frame`](termarc_render::Frame) resource to the backend, then runs `Last`.
//!
//! The engine never imports a concrete backend: rendering is fully abstracted.

mod app;
mod input;
mod plugin;
mod replay;
mod schedule;
mod state;
mod time;

pub use app::{App, AppExit, BackendRequests, Redraw, ScheduleTarget, Viewport};
pub use input::{Action, ActionMap, ActionState, HoldMode, HoldTiming, Input, keys};
pub use plugin::{DefaultPlugins, ExitOnCtrlC, LogPlugin, Plugin};
pub use replay::{FrameRecord, Recording, ReplayEnd, ReplayOptions, ReplayStatus, StateHash};
pub use schedule::{
    Condition, IntoLabel, IntoSystemConfig, Label, Schedule, Stage, SystemConfig, SystemLabel,
};
pub use state::{
    NextState, OnEnter, OnExit, State, StateValue, in_state, resource_exists, state_in_stack,
};
pub use time::{Clock, LoopMode, ManualClock, SystemClock, Time};
