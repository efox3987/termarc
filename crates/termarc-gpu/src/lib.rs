//! A GPU backend for termarc, built on [wgpu](https://wgpu.rs) and winit.
//!
//! [`GpuBackend`] draws the same frames as the terminal backend into a window: the cell grid
//! with crisp glyphs, plus (in later phases) pixel graphics, ray-traced lighting and 3D grid
//! views. Offscreen rendering with [`device::Offscreen`] lets tests read frames back and compare
//! them with the CPU [`reference`](mod@reference) renderer.

/// The wgpu version this crate is built on.
pub use wgpu;
pub mod atlas;
pub mod cells;
pub mod device;
pub mod font;
pub mod frame;
pub mod gridview;
pub mod image_io;
pub mod images;
pub mod input;
pub mod light;
pub mod mesh;
mod offscreen;
pub mod procedural;
pub mod reference;
pub mod renderer;
pub mod shapes;
pub mod timer;
mod window;

pub use device::{Gpu, Offscreen};
pub use offscreen::{Image, OffscreenBackend};
pub use window::{GpuBackend, GpuOptions};
