//! The backend-agnostic rendering front-end.
//!
//! Game code never talks to a terminal (or window). Each frame it records [`DrawCmd`]s into
//! z-ordered [`Layer`]s of a [`Frame`]. A [`RenderBackend`] then presents the frame however it
//! likes — usually by rasterising it into a [`CellBuffer`] with the shared rasteriser here.
//!
//! ```
//! use termarc_render::*;
//! use termarc_core::{Color, Glyph, Point, Size};
//!
//! let mut frame = Frame::new(Size::new(10, 3));
//! frame.layer(0).text(Point::new(1, 1), "hi", Style::fg(Color::GREEN));
//! frame.layer(1).glyph(Point::new(1, 1), Glyph::new('@'));
//! let buf = CellBuffer::rasterize(&frame);
//! assert_eq!(buf.to_text(), "\n @i\n");
//! ```

mod backend;
mod buffer;
mod camera;
pub mod canvas;
mod frame;
pub mod pixels;

/// Ray-traced lighting (re-exported from `termarc-light`).
pub use termarc_light as light;
pub use termarc_light::{Cone, Light, LightMode, LightScene, Occluders};

/// Grid-world 3D (re-exported from `termarc-raycast`).
pub use termarc_raycast as raycast;
pub use termarc_raycast::GridView;

/// Triangle meshes in 3D (re-exported from `termarc-mesh`).
pub use termarc_mesh as mesh;
pub use termarc_mesh::Scene3D;

/// The colour `Color::Reset` stands for as a foreground, where a backend must pick one
/// (pixel renderers, SVG export, lighting).
pub const DEFAULT_FG: (u8, u8, u8) = (204, 204, 204);
/// The colour `Color::Reset` stands for as a background, where a backend must pick one.
pub const DEFAULT_BG: (u8, u8, u8) = (12, 12, 16);
mod style;
pub mod svg;
pub mod ui;

pub use backend::{
    Backend, BackendRequest, Capabilities, ColorDepth, EventLoopDriver, FrameDue, HeadlessBackend,
    InputBackend, RenderBackend, Steppable,
};
pub use buffer::{CONTINUATION, CellBuffer};
pub use camera::Camera;
pub use canvas::{BrailleCanvas, HalfBlockCanvas};
pub use frame::{DrawCmd, Frame, Layer, LayerMut};
pub use pixels::{
    Cap, Image, ImageChange, ImageData, ImageRect, PixelFallback, PixelSpace, Points, Sampling,
    Shape,
};
pub use style::{BorderStyle, Line, Span, Style};
