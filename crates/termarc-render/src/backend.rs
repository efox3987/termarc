use crate::{CellBuffer, Frame};
use std::any::Any;
use std::collections::VecDeque;
use std::time::Duration;
use termarc_core::{Result, Size};
use termarc_input::{InputEvent, KeyEvent};

/// How many colors a backend can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ColorDepth {
    /// No color.
    Mono,
    /// The 16 ANSI colors.
    Ansi16,
    /// The xterm 256-color palette.
    Ansi256,
    /// 24-bit color.
    TrueColor,
}

/// What a backend supports.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Capabilities {
    /// Color support.
    pub color: ColorDepth,
    /// Whether mouse events are reported.
    pub mouse: bool,
    /// Whether key releases are reported (`InputEvent::KeyUp`). When false, the engine
    /// infers held keys from auto-repeat.
    pub key_release: bool,
    /// Whether pixel commands (shapes, points, images) are drawn at full resolution. When
    /// false, the shared rasteriser draws them as Braille or half-block cells, and games with
    /// a hand-tuned cell look may prefer their own cell path.
    pub pixels: bool,
    /// Human-readable backend name.
    pub name: &'static str,
}

/// The output half of a backend.
pub trait RenderBackend {
    /// What this backend can do.
    fn capabilities(&self) -> Capabilities;
    /// Current drawable size in cells.
    fn size(&self) -> Result<Size>;
    /// Show a finished frame.
    fn present(&mut self, frame: &Frame) -> Result<()>;
    /// Forget any cached screen state so the next `present` redraws everything.
    fn invalidate(&mut self);
}

/// The input half of a backend.
pub trait InputBackend {
    /// Wait up to `timeout` for the next event (`None` = block until one arrives,
    /// `Some(ZERO)` = don't block).
    fn poll(&mut self, timeout: Option<Duration>) -> Result<Option<InputEvent>>;
}

/// A complete platform backend: rendering, input and lifecycle.
///
/// The engine owns it as `Box<dyn Backend>`; because `Backend: Any`, tests can downcast it
/// back to the concrete type.
pub trait Backend: RenderBackend + InputBackend + Any {
    /// Take over the device (e.g. enter raw mode / alternate screen).
    fn init(&mut self) -> Result<()>;
    /// Give the device back. Must be safe to call more than once.
    fn shutdown(&mut self) -> Result<()>;
    /// A platform event loop that wants to own the main thread (a window system), if this
    /// backend has one. The engine then lets it drive frames instead of polling with
    /// timeouts. Called once, after [`Backend::init`]; the default is `None`.
    fn take_driver(&mut self) -> Option<Box<dyn EventLoopDriver>> {
        None
    }
    /// Carry out a request from the game (see [`BackendRequest`]). Backends ignore what they
    /// can't do; the default ignores everything.
    fn apply(&mut self, request: &BackendRequest) -> Result<()> {
        let _ = request;
        Ok(())
    }
}

/// Something a game asks of the platform, such as capturing the mouse for mouse-look.
/// Games push these to the engine's `BackendRequests` resource; the engine hands them to
/// [`Backend::apply`] after the frame is presented.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BackendRequest {
    /// Lock the cursor to the window and report [`InputEvent::MouseMotion`] (`true`), or let
    /// it go (`false`).
    CursorGrab(bool),
    /// Show or hide the cursor.
    CursorVisible(bool),
    /// Enter or leave fullscreen.
    Fullscreen(bool),
}

/// When the app wants its next frame (see [`Steppable::frame_due`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FrameDue {
    /// Right away.
    Now,
    /// At this time on the app's clock.
    At(Duration),
    /// Only when input arrives.
    OnInput,
}

/// An app as seen by an [`EventLoopDriver`]: something that can run one frame at a time and
/// say when it next wants to.
pub trait Steppable {
    /// Run one frame, taking whatever input the backend has queued.
    fn step(&mut self) -> Result<()>;
    /// When the next frame is due, given whether input is waiting in the backend.
    fn frame_due(&self, input_waiting: bool) -> FrameDue;
    /// The app's clock.
    fn now(&self) -> Duration;
    /// Whether the app has exited.
    fn has_exited(&self) -> bool;
}

/// A platform event loop that drives the app (see [`Backend::take_driver`]). It must step the
/// app when [`Steppable::frame_due`] says so and return once the app has exited.
pub trait EventLoopDriver {
    /// Run until the app exits.
    fn run(self: Box<Self>, app: &mut dyn Steppable) -> Result<()>;
}

/// An in-memory backend for tests and tooling: scripted input, recorded output.
///
/// When its input script runs dry, a *blocking* poll returns
/// [`InputEvent::CloseRequested`] so an app driven by it always terminates.
#[derive(Debug)]
pub struct HeadlessBackend {
    size: Size,
    input: VecDeque<InputEvent>,
    last: CellBuffer,
    history: Option<Vec<CellBuffer>>,
    presents: usize,
    initialized: bool,
    color: ColorDepth,
    key_release: bool,
}

impl HeadlessBackend {
    /// A `w`×`h` backend with no scripted input.
    pub fn new(w: u16, h: u16) -> Self {
        let size = Size::new(w, h);
        HeadlessBackend {
            size,
            input: VecDeque::new(),
            last: CellBuffer::new(size),
            history: None,
            presents: 0,
            initialized: false,
            color: ColorDepth::TrueColor,
            key_release: true,
        }
    }

    /// Keep a copy of every presented frame (see [`HeadlessBackend::history`]).
    pub fn record_history(mut self) -> Self {
        self.history = Some(Vec::new());
        self
    }

    /// Pretend to support a different color depth.
    pub fn with_color_depth(mut self, depth: ColorDepth) -> Self {
        self.color = depth;
        self
    }

    /// Pretend the platform does (or doesn't) report key releases.
    pub fn with_key_release(mut self, enabled: bool) -> Self {
        self.key_release = enabled;
        self
    }

    /// Queue a key release.
    pub fn push_key_up(&mut self, key: impl Into<KeyEvent>) -> &mut Self {
        self.push_input(InputEvent::KeyUp(key.into()))
    }

    /// Queue an input event.
    pub fn push_input(&mut self, ev: impl Into<InputEvent>) -> &mut Self {
        self.input.push_back(ev.into());
        self
    }

    /// Queue a key press.
    pub fn push_key(&mut self, key: impl Into<KeyEvent>) -> &mut Self {
        self.push_input(InputEvent::Key(key.into()))
    }

    /// Queue one plain key press per character of `s`.
    pub fn push_chars(&mut self, s: &str) -> &mut Self {
        for c in s.chars() {
            self.push_key(c);
        }
        self
    }

    /// Number of queued, unread input events.
    pub fn pending_input(&self) -> usize {
        self.input.len()
    }

    /// Change the size and queue the matching resize event.
    pub fn resize(&mut self, size: Size) {
        self.size = size;
        self.input.push_back(InputEvent::Resize(size));
    }

    /// The most recently presented frame.
    pub fn last_frame(&self) -> &CellBuffer {
        &self.last
    }

    /// Plain text of the most recently presented frame.
    pub fn screen(&self) -> String {
        self.last.to_text()
    }

    /// Every presented frame, if recording was enabled.
    pub fn history(&self) -> &[CellBuffer] {
        self.history.as_deref().unwrap_or(&[])
    }

    /// How many frames were presented.
    pub fn present_count(&self) -> usize {
        self.presents
    }

    /// Whether `init` has been called without a matching `shutdown`.
    pub fn is_initialized(&self) -> bool {
        self.initialized
    }
}

impl RenderBackend for HeadlessBackend {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            color: self.color,
            mouse: true,
            key_release: self.key_release,
            pixels: false,
            name: "headless",
        }
    }
    fn size(&self) -> Result<Size> {
        Ok(self.size)
    }
    fn present(&mut self, frame: &Frame) -> Result<()> {
        self.last.render(frame);
        if let Some(h) = &mut self.history {
            h.push(self.last.clone());
        }
        self.presents += 1;
        Ok(())
    }
    fn invalidate(&mut self) {}
}

impl InputBackend for HeadlessBackend {
    fn poll(&mut self, timeout: Option<Duration>) -> Result<Option<InputEvent>> {
        Ok(match self.input.pop_front() {
            Some(ev) => Some(ev),
            None if timeout.is_none() => Some(InputEvent::CloseRequested),
            None => None,
        })
    }
}

impl Backend for HeadlessBackend {
    fn init(&mut self) -> Result<()> {
        self.initialized = true;
        Ok(())
    }
    fn shutdown(&mut self) -> Result<()> {
        self.initialized = false;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use termarc_core::Point;

    #[test]
    fn scripted_input_in_order_then_close() {
        let mut b = HeadlessBackend::new(4, 2);
        b.push_chars("ab").push_key(KeyEvent::ctrl('c'));
        assert_eq!(b.pending_input(), 3);
        let zero = Some(Duration::ZERO);
        assert_eq!(
            b.poll(zero).unwrap(),
            Some(InputEvent::Key(KeyEvent::char('a')))
        );
        assert_eq!(
            b.poll(None).unwrap(),
            Some(InputEvent::Key(KeyEvent::char('b')))
        );
        assert_eq!(
            b.poll(zero).unwrap(),
            Some(InputEvent::Key(KeyEvent::ctrl('c')))
        );
        assert_eq!(
            b.poll(zero).unwrap(),
            None,
            "non-blocking poll on empty script"
        );
        assert_eq!(b.poll(None).unwrap(), Some(InputEvent::CloseRequested));
    }

    #[test]
    fn present_records() {
        let mut b = HeadlessBackend::new(3, 1).record_history();
        let mut f = Frame::new(Size::new(3, 1));
        f.layer(0).glyph(Point::ZERO, 'x');
        b.present(&f).unwrap();
        f.clear();
        f.layer(0).glyph(Point::new(1, 0), 'y');
        b.present(&f).unwrap();
        assert_eq!(b.present_count(), 2);
        assert_eq!(b.screen(), " y");
        assert_eq!(b.history()[0].to_text(), "x");
    }

    #[test]
    fn lifecycle_and_downcast() {
        let mut boxed: Box<dyn Backend> = Box::new(HeadlessBackend::new(2, 2));
        boxed.init().unwrap();
        boxed.shutdown().unwrap();
        boxed.shutdown().unwrap(); // idempotent
        let any: &dyn Any = &*boxed;
        let h = any.downcast_ref::<HeadlessBackend>().expect("downcast");
        assert!(!h.is_initialized());
        let mut h2 = HeadlessBackend::new(2, 2);
        h2.resize(Size::new(5, 5));
        assert_eq!(h2.size().unwrap(), Size::new(5, 5));
        assert_eq!(
            h2.poll(None).unwrap(),
            Some(InputEvent::Resize(Size::new(5, 5)))
        );
    }
}
