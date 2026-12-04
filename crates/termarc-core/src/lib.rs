//! Core shared types for the termarc engine.
//!
//! Everything here is backend-agnostic plain data: geometry ([`Point`], [`Size`],
//! [`Rect`], [`Dir`], [`Vec2`]), appearance ([`Color`], [`Glyph`], [`Attrs`]), a deterministic
//! random number generator ([`Rng`]) and the shared [`Error`] type.

mod color;
mod error;
mod geom;
mod glyph;
pub mod math3d;
mod rng;
mod vec2;

pub use color::{Color, Named};
pub use error::{Error, Result};
pub use geom::{Dir, Point, Rect, Size};
pub use glyph::{Attrs, Glyph};
pub use math3d::{Mat4, Quat, Vec3, Vec4};
pub use rng::Rng;
pub use vec2::Vec2;
