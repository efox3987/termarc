//! Terminal backend for termarc, built on crossterm.
//!
//! * [`TerminalBackend::new`] drives the real terminal: raw mode, alternate screen, hidden
//!   cursor, optional mouse capture. The terminal is restored on `shutdown`, on `Drop`, and
//!   from a panic hook — a crashing game never leaves the shell broken.
//! * [`TerminalBackend::virtual_terminal`] writes the exact same byte stream into any
//!   `io::Write` with a fixed size and scripted input. Tests use it with a terminal emulator
//!   parser to verify what a real terminal would display.
//!
//! Output is diffed against the previous frame by [`DiffRenderer`], so only changed cells are
//! written, in a single `write_all` per frame wrapped in a synchronized-update block.

mod color;
mod diff;
mod input;

pub use color::{
    detect_color_depth, detect_color_depth_from, rgb_to_16, rgb_to_256, to_terminal_color,
};
pub use diff::{DiffRenderer, effective_attrs, present_to};
pub use input::translate_event;

use crossterm::QueueableCommand;
use crossterm::cursor::{Hide, Show};
use crossterm::event::{
    DisableMouseCapture, EnableMouseCapture, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
    PushKeyboardEnhancementFlags,
};
use crossterm::style::{Attribute, ResetColor, SetAttribute};
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use std::collections::VecDeque;
use std::io::{self, Stdout, Write};
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use termarc_core::{Error, Result, Size};
use termarc_input::{InputEvent, KeyEvent};
use termarc_render::{Backend, Capabilities, ColorDepth, Frame, InputBackend, RenderBackend};

/// Whether a real terminal is currently in raw/alternate-screen mode (read by the panic hook).
static REAL_TERMINAL_ACTIVE: AtomicBool = AtomicBool::new(false);
/// Whether the real terminal currently has keyboard enhancement flags pushed.
static REAL_KEYBOARD_ENHANCED: AtomicBool = AtomicBool::new(false);
static HOOK: Once = Once::new();

/// Keyboard protocol flags requested when the terminal supports them: press/repeat/release
/// for every key (including plain letters), with shifted keys reported as the shifted
/// character (alternate keys).
fn keyboard_flags() -> KeyboardEnhancementFlags {
    KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES
        | KeyboardEnhancementFlags::REPORT_EVENT_TYPES
        | KeyboardEnhancementFlags::REPORT_ALTERNATE_KEYS
        | KeyboardEnhancementFlags::REPORT_ALL_KEYS_AS_ESCAPE_CODES
}

/// Bytes that put a terminal into game mode.
fn enter_sequence(mouse: bool, keyboard: bool) -> io::Result<Vec<u8>> {
    let mut b = Vec::new();
    b.queue(EnterAlternateScreen)?.queue(Hide)?;
    if mouse {
        b.queue(EnableMouseCapture)?;
    }
    if keyboard {
        b.queue(PushKeyboardEnhancementFlags(keyboard_flags()))?;
    }
    Ok(b)
}

/// Bytes that restore a terminal.
fn leave_sequence(mouse: bool, keyboard: bool) -> io::Result<Vec<u8>> {
    let mut b = Vec::new();
    if keyboard {
        b.queue(PopKeyboardEnhancementFlags)?;
    }
    if mouse {
        b.queue(DisableMouseCapture)?;
    }
    b.queue(SetAttribute(Attribute::Reset))?
        .queue(ResetColor)?
        .queue(Show)?
        .queue(LeaveAlternateScreen)?;
    Ok(b)
}

/// Restore the real terminal (best effort). Safe to call at any time, any number of times.
pub fn restore_terminal() {
    if REAL_TERMINAL_ACTIVE.swap(false, Ordering::SeqCst) {
        let mut out = io::stdout();
        let keyboard = REAL_KEYBOARD_ENHANCED.swap(false, Ordering::SeqCst);
        if let Ok(seq) = leave_sequence(true, keyboard) {
            let _ = out.write_all(&seq);
            let _ = out.flush();
        }
        let _ = terminal::disable_raw_mode();
    }
}

fn install_panic_hook() {
    HOOK.call_once(|| {
        let prev = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            restore_terminal();
            prev(info);
        }));
    });
}

enum Mode {
    Real,
    Virtual {
        size: Size,
        input: VecDeque<InputEvent>,
    },
}

/// A [`Backend`] that renders to a terminal.
pub struct TerminalBackend<W: Write = Stdout> {
    out: W,
    renderer: DiffRenderer,
    mode: Mode,
    mouse: bool,
    active: bool,
    /// Try (real) / simulate (virtual) the keyboard enhancement protocol.
    want_keyboard: bool,
    /// Enhancement flags are pushed right now: key releases are reported.
    keyboard: bool,
}

impl TerminalBackend<Stdout> {
    /// A backend for the process's real terminal (stdout), with auto-detected color depth.
    pub fn new() -> Result<Self> {
        Ok(TerminalBackend {
            out: io::stdout(),
            renderer: DiffRenderer::new(detect_color_depth()),
            mode: Mode::Real,
            mouse: false,
            active: false,
            want_keyboard: std::env::var("TERMARC_KEYBOARD").map_or(true, |v| v != "legacy"),
            keyboard: false,
        })
    }
}

impl<W: Write + 'static> TerminalBackend<W> {
    /// An emulated terminal of a fixed size writing into `out` (no raw mode, no real input).
    /// Feed input with [`TerminalBackend::push_input`].
    pub fn virtual_terminal(out: W, size: Size, depth: ColorDepth) -> Self {
        TerminalBackend {
            out,
            renderer: DiffRenderer::new(depth),
            mode: Mode::Virtual {
                size,
                input: VecDeque::new(),
            },
            mouse: false,
            active: false,
            want_keyboard: false,
            keyboard: false,
        }
    }

    /// Request mouse reporting (applies at `init`).
    pub fn with_mouse(mut self, enabled: bool) -> Self {
        self.mouse = enabled;
        self
    }

    /// Real terminal: whether to try the keyboard enhancement protocol (key releases) at
    /// `init` (default: yes, unless `TERMARC_KEYBOARD=legacy`). Virtual terminal: pretend the
    /// terminal supports it (default: no).
    pub fn with_keyboard_enhancement(mut self, enabled: bool) -> Self {
        self.want_keyboard = enabled;
        self
    }

    /// Whether key releases are currently being reported.
    pub fn keyboard_enhanced(&self) -> bool {
        self.keyboard
    }

    /// Override the detected color depth.
    pub fn with_color_depth(mut self, depth: ColorDepth) -> Self {
        self.renderer = DiffRenderer::new(depth);
        self
    }

    /// The underlying writer.
    pub fn writer(&self) -> &W {
        &self.out
    }

    /// Queue input for a virtual terminal (ignored for a real one).
    pub fn push_input(&mut self, ev: impl Into<InputEvent>) {
        if let Mode::Virtual { input, .. } = &mut self.mode {
            input.push_back(ev.into());
        }
    }

    /// Queue a key press for a virtual terminal.
    pub fn push_key(&mut self, k: impl Into<KeyEvent>) {
        self.push_input(InputEvent::Key(k.into()));
    }

    /// The diff renderer (e.g. for stats).
    pub fn renderer(&self) -> &DiffRenderer {
        &self.renderer
    }

    fn poll_real(&mut self, timeout: Option<Duration>) -> Result<Option<InputEvent>> {
        use crossterm::event;
        let deadline = timeout.map(|t| Instant::now() + t);
        loop {
            match deadline {
                None => {}
                Some(d) => {
                    let left = d.saturating_duration_since(Instant::now());
                    if !event::poll(left)? {
                        return Ok(None);
                    }
                }
            }
            if let Some(ev) = translate_event(event::read()?) {
                if matches!(ev, InputEvent::Resize(_)) {
                    self.renderer.invalidate();
                }
                return Ok(Some(ev));
            }
        }
    }
}

impl<W: Write + 'static> RenderBackend for TerminalBackend<W> {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            color: self.renderer.depth(),
            mouse: self.mouse,
            key_release: self.keyboard,
            pixels: false,
            name: "terminal",
        }
    }

    fn size(&self) -> Result<Size> {
        match &self.mode {
            Mode::Real => {
                let (w, h) = terminal::size()?;
                Ok(Size::new(w, h))
            }
            Mode::Virtual { size, .. } => Ok(*size),
        }
    }

    fn present(&mut self, frame: &Frame) -> Result<()> {
        present_to(&mut self.renderer, frame, &mut self.out)?;
        Ok(())
    }

    fn invalidate(&mut self) {
        self.renderer.invalidate();
    }
}

impl<W: Write + 'static> InputBackend for TerminalBackend<W> {
    fn poll(&mut self, timeout: Option<Duration>) -> Result<Option<InputEvent>> {
        match &mut self.mode {
            Mode::Real => self.poll_real(timeout),
            Mode::Virtual { input, size } => Ok(match input.pop_front() {
                Some(InputEvent::Resize(s)) => {
                    *size = s;
                    self.renderer.invalidate();
                    Some(InputEvent::Resize(s))
                }
                Some(ev) => Some(ev),
                None if timeout.is_none() => Some(InputEvent::CloseRequested),
                None => None,
            }),
        }
    }
}

impl<W: Write + 'static> Backend for TerminalBackend<W> {
    fn init(&mut self) -> Result<()> {
        if self.active {
            return Ok(());
        }
        if matches!(self.mode, Mode::Real) {
            install_panic_hook();
            terminal::enable_raw_mode().map_err(Error::from)?;
            REAL_TERMINAL_ACTIVE.store(true, Ordering::SeqCst);
            // Terminals that don't answer the query time out (an error): treat as unsupported.
            self.keyboard =
                self.want_keyboard && terminal::supports_keyboard_enhancement().unwrap_or(false);
            REAL_KEYBOARD_ENHANCED.store(self.keyboard, Ordering::SeqCst);
        } else {
            self.keyboard = self.want_keyboard;
        }
        self.out
            .write_all(&enter_sequence(self.mouse, self.keyboard)?)?;
        self.out.flush()?;
        self.renderer.invalidate();
        self.active = true;
        Ok(())
    }

    fn shutdown(&mut self) -> Result<()> {
        if !self.active {
            return Ok(());
        }
        self.active = false;
        self.out
            .write_all(&leave_sequence(self.mouse, self.keyboard)?)?;
        self.out.flush()?;
        self.keyboard = false;
        if matches!(self.mode, Mode::Real) {
            REAL_KEYBOARD_ENHANCED.store(false, Ordering::SeqCst);
            REAL_TERMINAL_ACTIVE.store(false, Ordering::SeqCst);
            terminal::disable_raw_mode()?;
        }
        Ok(())
    }
}

impl<W: Write> Drop for TerminalBackend<W> {
    fn drop(&mut self) {
        if self.active {
            if let Ok(seq) = leave_sequence(self.mouse, self.keyboard) {
                let _ = self.out.write_all(&seq);
                let _ = self.out.flush();
            }
            if matches!(self.mode, Mode::Real) {
                REAL_KEYBOARD_ENHANCED.store(false, Ordering::SeqCst);
                REAL_TERMINAL_ACTIVE.store(false, Ordering::SeqCst);
                let _ = terminal::disable_raw_mode();
            }
        }
    }
}

#[cfg(test)]
mod tests;
