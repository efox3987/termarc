//! [`GpuBackend`]: a termarc backend that draws into a window with the GPU.
//!
//! **Who owns the main loop.** On macOS a non-blocking `pump_app_events` costs a whole display
//! refresh (~8 ms measured on a 120 Hz panel), so pumping the window system from the engine's
//! `poll` can't hold 60 fps. Instead the backend hands the engine an [`EventLoopDriver`]: under
//! `App::run`, winit owns the thread (`run_app`) and steps the app whenever
//! [`Steppable::frame_due`] says a frame is due, sleeping on the platform's timers in between.
//! The engine's own rules (fixed fps, reactive waits, replay pacing) decide *when*; winit only
//! decides *how* to wait. Without `App::run` (tools calling `App::step` directly) the backend
//! falls back to pumping from `poll`.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use termarc_core::{Error, Result, Size};
use termarc_input::{InputEvent, Modifiers, MouseButton};
use termarc_render::{
    Backend, BackendRequest, Capabilities, ColorDepth, EventLoopDriver, Frame, FrameDue,
    InputBackend, RenderBackend, Steppable,
};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalSize};
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, NamedKey};
use winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};
use winit::window::{CursorGrabMode, Fullscreen, Window, WindowId};

use crate::cells::Layout;
use crate::device::Gpu;
use crate::font::{Fonts, cell_metrics};
use crate::input::{MouseTracker, cell_at, translate_key};
use crate::renderer::FrameRenderer;

/// How the window starts out.
#[derive(Clone, Debug, PartialEq)]
pub struct GpuOptions {
    /// Window title.
    pub title: String,
    /// Initial size of the grid, in cells.
    pub grid: Size,
    /// Font size in logical pixels per em (before HiDPI scaling). The cell size follows
    /// from the font's metrics.
    pub font_size: f32,
    /// Wait for vertical sync (no tearing) rather than presenting as fast as possible.
    pub vsync: bool,
}

impl Default for GpuOptions {
    fn default() -> Self {
        GpuOptions {
            title: "termarc".into(),
            grid: Size::new(100, 32),
            font_size: 15.0,
            vsync: true,
        }
    }
}

/// Window, surface and GPU, created when the event loop first resumes.
struct Surfaced {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    gpu: Gpu,
    renderer: FrameRenderer,
}

/// Everything shared between the backend (owned by the engine) and the driver (owning the
/// event loop): the window, the GPU, and events waiting for the engine.
struct WinState {
    opts: GpuOptions,
    surfaced: Option<Surfaced>,
    events: VecDeque<InputEvent>,
    error: Option<Error>,
    cells: Size,
    closed: bool,
    mods: Modifiers,
    mouse: MouseTracker,
    grabbed: bool,
    /// The F3 performance overlay.
    overlay: Overlay,
}

/// Frame timing shown by the F3 overlay (smoothed).
#[derive(Default)]
struct Overlay {
    on: bool,
    last_present: Option<Instant>,
    frame_ms: f32,
    cpu_ms: f32,
}

impl Overlay {
    fn smooth(old: f32, new: f32) -> f32 {
        if old == 0.0 {
            new
        } else {
            old + (new - old) * 0.1
        }
    }
}

type Shared = Rc<RefCell<WinState>>;

impl WinState {
    fn scale(&self) -> f32 {
        self.surfaced
            .as_ref()
            .map_or(1.0, |s| s.window.scale_factor() as f32)
    }

    /// Font size in physical pixels.
    fn font_px(&self) -> f32 {
        self.opts.font_size * self.scale()
    }

    /// Cell size in whole physical pixels (whole pixels keep every cell edge crisp).
    fn cell_px(&self) -> (f32, f32) {
        let m = cell_metrics(self.font_px());
        (m.width as f32, m.height as f32)
    }

    fn cells_for(&self, px: PhysicalSize<u32>) -> Size {
        let (cw, ch) = self.cell_px();
        Size::new(
            (px.width as f32 / cw)
                .floor()
                .clamp(0.0, f32::from(u16::MAX)) as u16,
            (px.height as f32 / ch)
                .floor()
                .clamp(0.0, f32::from(u16::MAX)) as u16,
        )
    }

    /// Where the grid sits in the window right now.
    fn layout(&self) -> Option<Layout> {
        let s = self.surfaced.as_ref()?;
        let (cw, ch) = self.cell_px();
        Some(Layout::centred(
            self.cells,
            (cw as u32, ch as u32),
            (s.config.width, s.config.height),
        ))
    }

    fn resize(&mut self, px: PhysicalSize<u32>) {
        if let Some(s) = &mut self.surfaced
            && px.width > 0
            && px.height > 0
        {
            s.config.width = px.width;
            s.config.height = px.height;
            s.surface.configure(&s.gpu.device, &s.config);
        }
        let cells = self.cells_for(px);
        if cells != self.cells {
            self.cells = cells;
            self.events.push_back(InputEvent::Resize(cells));
        }
    }

    fn create(&mut self, event_loop: &ActiveEventLoop) -> Result<()> {
        let m = cell_metrics(self.opts.font_size);
        let size = LogicalSize::new(
            f64::from(self.opts.grid.w) * f64::from(m.width),
            f64::from(self.opts.grid.h) * f64::from(m.height),
        );
        let attrs = Window::default_attributes()
            .with_title(self.opts.title.clone())
            .with_inner_size(size);
        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .map_err(|e| Error::backend(format!("open window: {e}")))?,
        );
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        let surface = instance
            .create_surface(window.clone())
            .map_err(|e| Error::backend(format!("GPU surface: {e}")))?;
        let gpu = Gpu::new(instance, Some(&surface))?;
        let px = window.inner_size();
        let mut config = surface
            .get_default_config(&gpu.adapter, px.width.max(1), px.height.max(1))
            .ok_or_else(|| Error::backend("the GPU can't draw to this window"))?;
        let caps = surface.get_capabilities(&gpu.adapter);
        // an sRGB surface, so shaders blend in linear space
        if let Some(f) = caps.formats.iter().find(|f| f.is_srgb()) {
            config.format = *f;
        }
        config.present_mode = if self.opts.vsync {
            if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
                wgpu::PresentMode::Mailbox
            } else {
                wgpu::PresentMode::Fifo
            }
        } else if caps.present_modes.contains(&wgpu::PresentMode::Immediate) {
            wgpu::PresentMode::Immediate
        } else {
            wgpu::PresentMode::AutoNoVsync
        };
        config.desired_maximum_frame_latency = 1;
        surface.configure(&gpu.device, &config);
        log::info!("termarc-gpu: {} → {:?}", gpu.describe(), config.format);
        let font_px = self.opts.font_size * window.scale_factor() as f32;
        let renderer = FrameRenderer::new(&gpu, config.format, Fonts::new(), font_px);
        self.surfaced = Some(Surfaced {
            window,
            surface,
            config,
            gpu,
            renderer,
        });
        self.resize(px);
        Ok(())
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.surfaced.is_none()
            && let Err(e) = self.create(event_loop)
        {
            self.error = Some(e);
        }
    }

    fn window_event(&mut self, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.closed = true;
                self.events.push_back(InputEvent::CloseRequested);
            }
            WindowEvent::Resized(px) => self.resize(px),
            WindowEvent::ScaleFactorChanged { .. } => {
                // glyphs are re-rasterised at the new size
                let font_px = self.font_px();
                if let Some(s) = &mut self.surfaced {
                    s.renderer.cells().set_font_px(font_px);
                    let px = s.window.inner_size();
                    self.resize(px);
                }
            }
            WindowEvent::Focused(f) => {
                if !f {
                    self.mouse.release_all();
                }
                self.events.push_back(InputEvent::Focus(f));
            }
            WindowEvent::ModifiersChanged(m) => {
                let st = m.state();
                self.mods = Modifiers {
                    shift: st.shift_key(),
                    ctrl: st.control_key(),
                    alt: st.alt_key(),
                };
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic: false,
                ..
            } => {
                let unmodified = unmodified_key(&event);
                let pressed = event.state == ElementState::Pressed;
                // F3 toggles the performance overlay; the app never sees it
                if event.logical_key == Key::Named(NamedKey::F3) {
                    if pressed && !event.repeat {
                        self.overlay.on = !self.overlay.on;
                    }
                    return;
                }
                if let Some(ev) = translate_key(&event.logical_key, &unmodified, self.mods, pressed)
                {
                    self.events.push_back(ev);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(layout) = self.layout() {
                    let cell = cell_at(&layout, self.cells, position.x, position.y);
                    if let Some(ev) = self.mouse.moved(cell, self.mods) {
                        self.events.push_back(ev);
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let b = match button {
                    winit::event::MouseButton::Left => MouseButton::Left,
                    winit::event::MouseButton::Right => MouseButton::Right,
                    winit::event::MouseButton::Middle => MouseButton::Middle,
                    _ => return,
                };
                if let Some(ev) = self
                    .mouse
                    .button(b, state == ElementState::Pressed, self.mods)
                {
                    self.events.push_back(ev);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    MouseScrollDelta::LineDelta(_, y) => f64::from(y),
                    MouseScrollDelta::PixelDelta(p) => p.y / f64::from(self.cell_px().1),
                };
                let evs = self.mouse.wheel(lines, self.mods);
                self.events.extend(evs);
            }
            _ => {}
        }
    }

    fn device_event(&mut self, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = event
            && self.grabbed
            && let Some(ev) = self.mouse.motion(delta.0, delta.1)
        {
            self.events.push_back(ev);
        }
    }

    fn apply(&mut self, request: &BackendRequest) {
        let Some(s) = &self.surfaced else { return };
        match request {
            BackendRequest::CursorGrab(true) => {
                let ok = s
                    .window
                    .set_cursor_grab(CursorGrabMode::Locked)
                    .or_else(|_| s.window.set_cursor_grab(CursorGrabMode::Confined));
                self.grabbed = ok.is_ok();
            }
            BackendRequest::CursorGrab(false) => {
                let _ = s.window.set_cursor_grab(CursorGrabMode::None);
                self.grabbed = false;
            }
            BackendRequest::CursorVisible(v) => s.window.set_cursor_visible(*v),
            BackendRequest::Fullscreen(f) => s
                .window
                .set_fullscreen(f.then_some(Fullscreen::Borderless(None))),
        }
    }
}

/// The key ignoring ctrl/alt, where the platform can tell us.
#[cfg(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd"
))]
fn unmodified_key(event: &winit::event::KeyEvent) -> winit::keyboard::Key {
    use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
    event.key_without_modifiers()
}

#[cfg(not(any(
    target_os = "macos",
    target_os = "windows",
    target_os = "linux",
    target_os = "freebsd"
)))]
fn unmodified_key(event: &winit::event::KeyEvent) -> winit::keyboard::Key {
    event.logical_key.clone()
}

/// The handler used while pumping (no app to drive).
struct Pumped(Shared);

impl ApplicationHandler for Pumped {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.0.borrow_mut().resumed(event_loop);
    }
    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        self.0.borrow_mut().window_event(event);
    }
    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        self.0.borrow_mut().device_event(event);
    }
}

/// A backend that draws into a GPU-accelerated window.
pub struct GpuBackend {
    state: Shared,
    event_loop: Option<EventLoop<()>>,
}

impl std::fmt::Debug for GpuBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = self.state.borrow();
        f.debug_struct("GpuBackend")
            .field("cells", &s.cells)
            .field("open", &s.surfaced.is_some())
            .finish()
    }
}

impl GpuBackend {
    /// A backend with default options. The event loop starts in [`Backend::init`].
    pub fn new() -> Result<GpuBackend> {
        GpuBackend::with_options(GpuOptions::default())
    }

    /// A backend with the given options.
    pub fn with_options(opts: GpuOptions) -> Result<GpuBackend> {
        let cells = opts.grid;
        Ok(GpuBackend {
            state: Rc::new(RefCell::new(WinState {
                opts,
                surfaced: None,
                events: VecDeque::new(),
                error: None,
                cells,
                closed: false,
                mods: Modifiers::NONE,
                mouse: MouseTracker::default(),
                grabbed: false,
                overlay: Overlay::default(),
            })),
            event_loop: None,
        })
    }

    /// Pump the window system for up to `timeout` (only without a driver).
    fn pump(&mut self, timeout: Option<Duration>) -> Result<()> {
        let Some(el) = self.event_loop.as_mut() else {
            return Ok(());
        };
        let mut handler = Pumped(self.state.clone());
        if let PumpStatus::Exit(_) = el.pump_app_events(timeout, &mut handler) {
            let mut s = self.state.borrow_mut();
            s.closed = true;
            s.events.push_back(InputEvent::CloseRequested);
        }
        match self.state.borrow_mut().error.take() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// Adapter description, once the window is open.
    pub fn adapter(&self) -> Option<String> {
        self.state
            .borrow()
            .surfaced
            .as_ref()
            .map(|s| s.gpu.describe())
    }
}

impl RenderBackend for GpuBackend {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            color: ColorDepth::TrueColor,
            mouse: true,
            key_release: true,
            pixels: true,
            name: "gpu",
        }
    }

    fn size(&self) -> Result<Size> {
        Ok(self.state.borrow().cells)
    }

    fn present(&mut self, frame: &Frame) -> Result<()> {
        let mut state = self.state.borrow_mut();
        let (cw, ch) = state.cell_px();
        let Some(s) = &mut state.surfaced else {
            return Ok(());
        };
        if s.config.width == 0 || s.config.height == 0 {
            return Ok(()); // minimised
        }
        let texture = match s.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(t)
            | wgpu::CurrentSurfaceTexture::Suboptimal(t) => t,
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                s.surface.configure(&s.gpu.device, &s.config);
                s.renderer.invalidate();
                return Ok(());
            }
            _ => return Ok(()),
        };
        let view = texture
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());
        let layout = Layout::centred(
            frame.size(),
            (cw as u32, ch as u32),
            (s.config.width, s.config.height),
        );
        let started = Instant::now();
        let overlay = state.overlay.on.then(|| {
            let o = &state.overlay;
            format!(
                " frame {:.2} ms ({:.0} fps) · cpu {:.2} ms ",
                o.frame_ms,
                1000.0 / o.frame_ms.max(0.001),
                o.cpu_ms
            )
        });
        let Some(s) = &mut state.surfaced else {
            return Ok(());
        };
        if let Some(mut text) = overlay {
            s.renderer.enable_timing(&s.gpu);
            if let Some(g) = s.renderer.gpu_times(&s.gpu) {
                text.push_str(&format!(
                    "· gpu {:.2} ms (light {:.2}) ",
                    g.total_ms(),
                    g.compute_ms
                ));
            }
            let mut f = frame.clone();
            f.layer(i16::MAX).text(
                termarc_core::Point::new(0, 0),
                text,
                termarc_render::Style::fg(termarc_core::Color::rgb(180, 255, 180))
                    .on(termarc_core::Color::rgb(0, 0, 0)),
            );
            s.renderer.render_to(&s.gpu, &f, layout, &view);
        } else {
            s.renderer.render_to(&s.gpu, frame, layout, &view);
        }
        s.window.pre_present_notify();
        s.gpu.queue.present(texture);
        let cpu = started.elapsed().as_secs_f32() * 1000.0;
        let o = &mut state.overlay;
        o.cpu_ms = Overlay::smooth(o.cpu_ms, cpu);
        if let Some(last) = o.last_present {
            o.frame_ms = Overlay::smooth(o.frame_ms, last.elapsed().as_secs_f32() * 1000.0);
        }
        o.last_present = Some(Instant::now());
        Ok(())
    }

    fn invalidate(&mut self) {
        if let Some(s) = &mut self.state.borrow_mut().surfaced {
            s.renderer.invalidate();
        }
    }
}

impl InputBackend for GpuBackend {
    fn poll(&mut self, timeout: Option<Duration>) -> Result<Option<InputEvent>> {
        if let Some(ev) = self.state.borrow_mut().events.pop_front() {
            return Ok(Some(ev));
        }
        if self.state.borrow().closed {
            return Ok(Some(InputEvent::CloseRequested));
        }
        // with a driver running, events arrive through it and nothing here may block
        self.pump(timeout)?;
        Ok(self.state.borrow_mut().events.pop_front())
    }
}

impl Backend for GpuBackend {
    fn init(&mut self) -> Result<()> {
        if self.event_loop.is_some() {
            return Ok(());
        }
        let el = EventLoop::new().map_err(|e| Error::backend(format!("event loop: {e}")))?;
        self.event_loop = Some(el);
        Ok(())
    }

    fn shutdown(&mut self) -> Result<()> {
        self.state.borrow_mut().surfaced = None;
        self.event_loop = None;
        Ok(())
    }

    fn apply(&mut self, request: &BackendRequest) -> Result<()> {
        self.state.borrow_mut().apply(request);
        Ok(())
    }

    fn take_driver(&mut self) -> Option<Box<dyn EventLoopDriver>> {
        let event_loop = self.event_loop.take()?;
        Some(Box::new(WindowDriver {
            event_loop,
            state: self.state.clone(),
        }))
    }
}

/// How early to wake before a frame is due, to absorb timer lateness.
const TIMER_SLACK: Duration = Duration::from_micros(1500);

/// Runs winit's event loop and steps the app when frames are due.
struct WindowDriver {
    event_loop: EventLoop<()>,
    state: Shared,
}

impl EventLoopDriver for WindowDriver {
    fn run(self: Box<Self>, app: &mut dyn Steppable) -> Result<()> {
        let WindowDriver { event_loop, state } = *self;
        let mut runner = Runner {
            state,
            app,
            result: Ok(()),
        };
        event_loop
            .run_app(&mut runner)
            .map_err(|e| Error::backend(format!("event loop: {e}")))?;
        runner.result
    }
}

struct Runner<'a> {
    state: Shared,
    app: &'a mut dyn Steppable,
    result: Result<()>,
}

impl Runner<'_> {
    fn fail(&mut self, event_loop: &ActiveEventLoop, e: Error) {
        self.result = Err(e);
        event_loop.exit();
    }
}

impl ApplicationHandler for Runner<'_> {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        self.state.borrow_mut().resumed(event_loop);
        let err = self.state.borrow_mut().error.take();
        if let Some(e) = err {
            self.fail(event_loop, e);
        }
    }

    fn window_event(&mut self, _: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        self.state.borrow_mut().window_event(event);
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        self.state.borrow_mut().device_event(event);
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if self.result.is_err() {
            return;
        }
        if self.state.borrow().surfaced.is_none() {
            return; // not resumed yet
        }
        let waiting = !self.state.borrow().events.is_empty();
        let due = match self.app.frame_due(waiting) {
            FrameDue::At(t) if t <= self.app.now() => FrameDue::Now,
            d => d,
        };
        if due == FrameDue::Now {
            if let Err(e) = self.app.step() {
                return self.fail(event_loop, e);
            }
            if self.app.has_exited() {
                event_loop.exit();
                return;
            }
        }
        // sleep until the next frame (or the next input) is due
        let waiting = !self.state.borrow().events.is_empty();
        let flow = match self.app.frame_due(waiting) {
            FrameDue::Now => ControlFlow::Poll,
            FrameDue::At(t) => {
                // platform timers wake late by up to a millisecond or so: sleep until just
                // before the deadline, then poll the last stretch so frames land on time
                let wait = t.saturating_sub(self.app.now());
                if wait > TIMER_SLACK {
                    ControlFlow::WaitUntil(Instant::now() + (wait - TIMER_SLACK))
                } else {
                    ControlFlow::Poll
                }
            }
            FrameDue::OnInput => ControlFlow::Wait,
        };
        event_loop.set_control_flow(flow);
    }
}
