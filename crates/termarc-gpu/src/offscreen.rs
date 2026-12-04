//! [`OffscreenBackend`]: the GPU renderer without a window, for tests, screenshots and CI.
//!
//! It behaves like [`HeadlessBackend`] (scripted input, recorded cell frames) but also draws
//! every presented frame with the real GPU passes and keeps the pixels, so a whole game can
//! be run through the GPU path and checked against the CPU reference.

use std::time::Duration;

use termarc_core::{Result, Size};
use termarc_input::{InputEvent, KeyEvent};
use termarc_render::{
    Backend, Capabilities, CellBuffer, ColorDepth, Frame, HeadlessBackend, InputBackend,
    RenderBackend,
};

use crate::cells::Layout;
use crate::device::{Gpu, Offscreen, TARGET_FORMAT};
use crate::font::{Fonts, cell_metrics};
use crate::renderer::{FrameRenderer, FrameStats};

/// One rendered frame: tightly packed sRGB RGBA8 rows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Image {
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
    /// The pixels.
    pub rgba: Vec<u8>,
}

/// A windowless GPU backend.
pub struct OffscreenBackend {
    gpu: &'static Gpu,
    inner: HeadlessBackend,
    renderer: FrameRenderer,
    scene: Frame,
    stats: FrameStats,
    cell: (u32, u32),
    target: Option<Offscreen>,
    last: Option<Image>,
    keep: Option<Vec<Image>>,
}

impl std::fmt::Debug for OffscreenBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OffscreenBackend")
            .field("size", &self.inner.size().ok())
            .field("cell", &self.cell)
            .finish()
    }
}

impl OffscreenBackend {
    /// A `w`×`h`-cell backend drawing the bundled font at `font_px` pixels per em.
    pub fn new(gpu: &'static Gpu, w: u16, h: u16, font_px: f32) -> OffscreenBackend {
        let m = cell_metrics(font_px);
        OffscreenBackend {
            gpu,
            inner: HeadlessBackend::new(w, h),
            renderer: FrameRenderer::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), font_px),
            scene: Frame::default(),
            stats: FrameStats::default(),
            cell: (m.width, m.height),
            target: None,
            last: None,
            keep: None,
        }
    }

    /// Keep every rendered image (see [`OffscreenBackend::images`]), and every cell frame.
    pub fn record_history(mut self) -> Self {
        self.inner = self.inner.record_history();
        self.keep = Some(Vec::new());
        self
    }

    /// Queue an input event.
    pub fn push_input(&mut self, ev: impl Into<InputEvent>) -> &mut Self {
        self.inner.push_input(ev);
        self
    }

    /// Queue a key press.
    pub fn push_key(&mut self, key: impl Into<KeyEvent>) -> &mut Self {
        self.inner.push_key(key);
        self
    }

    /// Queue a key release.
    pub fn push_key_up(&mut self, key: impl Into<KeyEvent>) -> &mut Self {
        self.inner.push_key_up(key);
        self
    }

    /// The last rendered image.
    pub fn last_image(&self) -> Option<&Image> {
        self.last.as_ref()
    }

    /// Every rendered image, if recording.
    pub fn images(&self) -> &[Image] {
        self.keep.as_deref().unwrap_or(&[])
    }

    /// The last presented cell frame.
    pub fn last_frame(&self) -> &CellBuffer {
        self.inner.last_frame()
    }

    /// Every presented cell frame, if recording.
    pub fn history(&self) -> &[CellBuffer] {
        self.inner.history()
    }

    /// Cell size in pixels.
    pub fn cell(&self) -> (u32, u32) {
        self.cell
    }

    /// The layout frames are drawn with.
    pub fn layout(&self) -> Layout {
        let size = self.inner.last_frame().size();
        let px = (
            u32::from(size.w) * self.cell.0,
            u32::from(size.h) * self.cell.1,
        );
        Layout::centred(size, self.cell, px)
    }

    /// Render `buf` with the CPU reference, using this backend's glyph cache.
    pub fn reference(&mut self, buf: &CellBuffer) -> Image {
        let size = buf.size();
        let px = (
            u32::from(size.w) * self.cell.0,
            u32::from(size.h) * self.cell.1,
        );
        let layout = Layout::centred(size, self.cell, px);
        Image {
            width: px.0,
            height: px.1,
            rgba: crate::reference::render(buf, layout, self.renderer.cells().glyphs()),
        }
    }

    /// Render the last presented frame (cells and pixel graphics) with the CPU reference.
    pub fn reference_scene(&mut self) -> Image {
        let size = self.scene.size();
        let px = (
            u32::from(size.w) * self.cell.0,
            u32::from(size.h) * self.cell.1,
        );
        let layout = Layout::centred(size, self.cell, px);
        let rgba =
            crate::reference::render_frame(&self.scene, layout, self.renderer.cells().glyphs());
        Image {
            width: px.0,
            height: px.1,
            rgba,
        }
    }

    /// The last presented frame.
    pub fn last_scene(&self) -> &Frame {
        &self.scene
    }

    /// What the renderer did for the last frame.
    pub fn stats(&self) -> FrameStats {
        self.stats
    }
}

impl RenderBackend for OffscreenBackend {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            color: ColorDepth::TrueColor,
            mouse: true,
            key_release: true,
            pixels: true,
            name: "gpu-offscreen",
        }
    }

    fn size(&self) -> Result<Size> {
        self.inner.size()
    }

    fn present(&mut self, frame: &Frame) -> Result<()> {
        self.inner.present(frame)?;
        let layout = self.layout();
        let (w, h) = layout.target;
        if self
            .target
            .as_ref()
            .is_none_or(|t| (t.width, t.height) != (w.max(1), h.max(1)))
        {
            self.target = Some(Offscreen::new(self.gpu, w, h));
        }
        let target = self.target.as_ref().expect("created above");
        self.stats = self
            .renderer
            .render_to(self.gpu, frame, layout, &target.view);
        self.scene.clone_from(frame);
        let image = Image {
            width: target.width,
            height: target.height,
            rgba: target.read(self.gpu),
        };
        if let Some(k) = &mut self.keep {
            k.push(image.clone());
        }
        self.last = Some(image);
        Ok(())
    }

    fn invalidate(&mut self) {
        self.inner.invalidate();
        self.renderer.invalidate();
    }
}

impl InputBackend for OffscreenBackend {
    fn poll(&mut self, timeout: Option<Duration>) -> Result<Option<InputEvent>> {
        self.inner.poll(timeout)
    }
}

impl Backend for OffscreenBackend {
    fn init(&mut self) -> Result<()> {
        self.inner.init()
    }

    fn shutdown(&mut self) -> Result<()> {
        self.inner.shutdown()
    }
}
