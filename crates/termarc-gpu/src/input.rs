//! winit → termarc input translation, following the terminal backend's conventions so that
//! `ActionMap` bindings behave the same on both:
//!
//! - characters arrive already shifted (`shift+a` → `Char('A')`, no SHIFT modifier);
//! - `ctrl`/`alt` chords use the unmodified key (`ctrl+c` → `KeyEvent::ctrl('c')`);
//! - `shift+tab` is `BackTab`; space is `Char(' ')`;
//! - OS auto-repeats are presses (as the terminal reports them), releases are `KeyUp`.
//!
//! winit's event structs can't be built in tests, so the decisions live in pure functions
//! over the parts that can ([`Key`], [`NamedKey`], plain numbers), and `window.rs` only
//! unpacks events into them.

use termarc_core::Point;
use termarc_input::{InputEvent, KeyCode, KeyEvent, Modifiers, MouseButton, MouseEvent, MouseKind};
use winit::keyboard::{Key, NamedKey};

use crate::cells::Layout;

fn named(k: NamedKey, shift: bool) -> Option<KeyCode> {
    Some(match k {
        NamedKey::Enter => KeyCode::Enter,
        NamedKey::Escape => KeyCode::Esc,
        NamedKey::Backspace => KeyCode::Backspace,
        NamedKey::Tab if shift => KeyCode::BackTab,
        NamedKey::Tab => KeyCode::Tab,
        NamedKey::Delete => KeyCode::Delete,
        NamedKey::Insert => KeyCode::Insert,
        NamedKey::Home => KeyCode::Home,
        NamedKey::End => KeyCode::End,
        NamedKey::PageUp => KeyCode::PageUp,
        NamedKey::PageDown => KeyCode::PageDown,
        NamedKey::ArrowUp => KeyCode::Up,
        NamedKey::ArrowDown => KeyCode::Down,
        NamedKey::ArrowLeft => KeyCode::Left,
        NamedKey::ArrowRight => KeyCode::Right,
        NamedKey::Space => KeyCode::Char(' '),
        NamedKey::F1 => KeyCode::F(1),
        NamedKey::F2 => KeyCode::F(2),
        NamedKey::F3 => KeyCode::F(3),
        NamedKey::F4 => KeyCode::F(4),
        NamedKey::F5 => KeyCode::F(5),
        NamedKey::F6 => KeyCode::F(6),
        NamedKey::F7 => KeyCode::F(7),
        NamedKey::F8 => KeyCode::F(8),
        NamedKey::F9 => KeyCode::F(9),
        NamedKey::F10 => KeyCode::F(10),
        NamedKey::F11 => KeyCode::F(11),
        NamedKey::F12 => KeyCode::F(12),
        _ => return None,
    })
}

/// Translate a key. `key` is the logical key; `unmodified` is the same key ignoring
/// ctrl/alt (what `ctrl`/`alt` chords bind to; on macOS, Option otherwise turns `a` into
/// `å`). Returns `None` for keys the engine doesn't model (lone modifiers, media keys).
pub fn translate_key(
    key: &Key,
    unmodified: &Key,
    mods: Modifiers,
    pressed: bool,
) -> Option<InputEvent> {
    let key = if mods.ctrl || mods.alt {
        unmodified
    } else {
        key
    };
    let mut m = mods;
    let code = match key {
        Key::Named(n) => named(*n, mods.shift)?,
        Key::Character(s) => {
            let mut chars = s.chars();
            let c = chars.next()?;
            if chars.next().is_some() {
                return None; // dead-key compositions and the like
            }
            // characters arrive shifted; a base letter + SHIFT (ctrl chords) is shifted here
            let c = if mods.shift && c.is_ascii_lowercase() {
                c.to_ascii_uppercase()
            } else {
                c
            };
            m.shift = false;
            KeyCode::Char(c)
        }
        _ => return None,
    };
    if code == KeyCode::Char(' ') {
        m.shift = false;
    }
    let ev = KeyEvent::with_mods(code, m);
    Some(if pressed {
        InputEvent::Key(ev)
    } else {
        InputEvent::KeyUp(ev)
    })
}

/// The cell under physical pixel position (`x`, `y`), clamped to the grid.
pub fn cell_at(layout: &Layout, grid: termarc_core::Size, x: f64, y: f64) -> Point {
    let cx = ((x - f64::from(layout.origin.0)) / f64::from(layout.cell.0)).floor();
    let cy = ((y - f64::from(layout.origin.1)) / f64::from(layout.cell.1)).floor();
    let max_x = f64::from(grid.w.saturating_sub(1));
    let max_y = f64::from(grid.h.saturating_sub(1));
    Point::new(cx.clamp(0.0, max_x) as i32, cy.clamp(0.0, max_y) as i32)
}

/// Mouse state between events: where the cursor is and which buttons are down.
#[derive(Clone, Debug, Default)]
pub struct MouseTracker {
    cell: Option<Point>,
    held: Vec<MouseButton>,
    scroll: f64,
    motion: (f64, f64),
}

impl MouseTracker {
    /// The cursor moved to `cell`: a `Moved` (or `Drag` while a button is held) event, only
    /// when the cell changes, as terminals report it.
    pub fn moved(&mut self, cell: Point, mods: Modifiers) -> Option<InputEvent> {
        if self.cell == Some(cell) {
            return None;
        }
        self.cell = Some(cell);
        let kind = match self.held.last() {
            Some(b) => MouseKind::Drag(*b),
            None => MouseKind::Moved,
        };
        Some(InputEvent::Mouse(MouseEvent {
            kind,
            pos: cell,
            mods,
        }))
    }

    /// A button changed state at the last known cell.
    pub fn button(&mut self, b: MouseButton, pressed: bool, mods: Modifiers) -> Option<InputEvent> {
        let pos = self.cell?;
        let kind = if pressed {
            if !self.held.contains(&b) {
                self.held.push(b);
            }
            MouseKind::Down(b)
        } else {
            self.held.retain(|h| *h != b);
            MouseKind::Up(b)
        };
        Some(InputEvent::Mouse(MouseEvent { kind, pos, mods }))
    }

    /// The wheel turned by `lines` (positive is up/away). Fractional amounts (trackpads)
    /// accumulate until they make a whole line.
    pub fn wheel(&mut self, lines: f64, mods: Modifiers) -> Vec<InputEvent> {
        let Some(pos) = self.cell else {
            return Vec::new();
        };
        self.scroll += lines;
        let whole = self.scroll.trunc();
        self.scroll -= whole;
        let kind = if whole > 0.0 {
            MouseKind::ScrollUp
        } else {
            MouseKind::ScrollDown
        };
        (0..whole.abs() as usize)
            .map(|_| InputEvent::Mouse(MouseEvent { kind, pos, mods }))
            .collect()
    }

    /// Raw device motion; whole units are reported, fractions carried over.
    pub fn motion(&mut self, dx: f64, dy: f64) -> Option<InputEvent> {
        self.motion.0 += dx;
        self.motion.1 += dy;
        let (wx, wy) = (self.motion.0.trunc(), self.motion.1.trunc());
        self.motion.0 -= wx;
        self.motion.1 -= wy;
        (wx != 0.0 || wy != 0.0).then_some(InputEvent::MouseMotion {
            dx: wx as i32,
            dy: wy as i32,
        })
    }

    /// Focus left: buttons are no longer held.
    pub fn release_all(&mut self) {
        self.held.clear();
    }
}
