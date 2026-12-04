//! Backend-agnostic input events.
//!
//! Backends translate their native events (crossterm, a window system, a test script) into
//! [`InputEvent`]s. No backend types ever leak past this boundary.

use std::fmt;
use std::str::FromStr;
use termarc_core::{Point, Size};

/// A key, independent of modifiers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[allow(missing_docs)]
pub enum KeyCode {
    /// A printable character (already shifted, e.g. `'A'` for shift+a).
    Char(char),
    /// Function key F1..F24.
    F(u8),
    Enter,
    Esc,
    Backspace,
    Tab,
    BackTab,
    Delete,
    Insert,
    Home,
    End,
    PageUp,
    PageDown,
    Up,
    Down,
    Left,
    Right,
}

/// Modifier keys held during a key or mouse event.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Modifiers {
    /// Shift (only reported for non-character keys; characters arrive pre-shifted).
    pub shift: bool,
    /// Control.
    pub ctrl: bool,
    /// Alt / Option / Meta.
    pub alt: bool,
}

impl Modifiers {
    /// No modifiers.
    pub const NONE: Modifiers = Modifiers {
        shift: false,
        ctrl: false,
        alt: false,
    };
    /// Control only.
    pub const CTRL: Modifiers = Modifiers {
        shift: false,
        ctrl: true,
        alt: false,
    };
    /// Alt only.
    pub const ALT: Modifiers = Modifiers {
        shift: false,
        ctrl: false,
        alt: true,
    };
    /// Shift only.
    pub const SHIFT: Modifiers = Modifiers {
        shift: true,
        ctrl: false,
        alt: false,
    };
}

/// A key press (backends do not report releases or repeats).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyEvent {
    /// Which key.
    pub code: KeyCode,
    /// Held modifiers.
    pub mods: Modifiers,
}

impl KeyEvent {
    /// A key with no modifiers.
    pub const fn new(code: KeyCode) -> Self {
        KeyEvent {
            code,
            mods: Modifiers::NONE,
        }
    }
    /// A key with modifiers.
    pub const fn with_mods(code: KeyCode, mods: Modifiers) -> Self {
        KeyEvent { code, mods }
    }
    /// Plain character key.
    pub const fn char(c: char) -> Self {
        KeyEvent::new(KeyCode::Char(c))
    }
    /// Ctrl + character.
    pub const fn ctrl(c: char) -> Self {
        KeyEvent::with_mods(KeyCode::Char(c), Modifiers::CTRL)
    }
}

impl KeyCode {
    /// The code used to track held keys: letters are lowercased, so holding `w` stays held
    /// when shift is pressed or released mid-hold.
    pub fn hold_key(self) -> KeyCode {
        match self {
            KeyCode::Char(c) => KeyCode::Char(c.to_ascii_lowercase()),
            other => other,
        }
    }
}

impl From<char> for KeyCode {
    fn from(c: char) -> Self {
        KeyCode::Char(c)
    }
}

impl From<KeyCode> for KeyEvent {
    fn from(code: KeyCode) -> Self {
        KeyEvent::new(code)
    }
}
impl From<char> for KeyEvent {
    fn from(c: char) -> Self {
        KeyEvent::char(c)
    }
}

/// Error from parsing a key chord string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseKeyError(pub String);

impl fmt::Display for ParseKeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid key chord: {:?}", self.0)
    }
}
impl std::error::Error for ParseKeyError {}

impl FromStr for KeyEvent {
    type Err = ParseKeyError;

    /// Parse chords like `"k"`, `"K"`, `"ctrl+c"`, `"alt+shift+left"`, `"f5"`, `"space"`,
    /// `"plus"`. Names are case-insensitive except single characters.
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let err = || ParseKeyError(s.to_string());
        if s.is_empty() {
            return Err(err());
        }
        let parts: Vec<&str> = if s == "+" {
            vec!["+"]
        } else {
            s.split('+').collect()
        };
        let (key, mods_s) = parts.split_last().ok_or_else(err)?;
        let mut mods = Modifiers::NONE;
        for m in mods_s {
            match m.to_ascii_lowercase().as_str() {
                "ctrl" | "control" | "c" => mods.ctrl = true,
                "alt" | "meta" | "opt" | "a" => mods.alt = true,
                "shift" | "s" => mods.shift = true,
                _ => return Err(err()),
            }
        }
        let mut chars = key.chars();
        let code = match (chars.next(), chars.next()) {
            (Some(c), None) => KeyCode::Char(c),
            (None, _) => return Err(err()),
            _ => match key.to_ascii_lowercase().as_str() {
                "enter" | "return" => KeyCode::Enter,
                "esc" | "escape" => KeyCode::Esc,
                "backspace" => KeyCode::Backspace,
                "tab" => KeyCode::Tab,
                "backtab" => KeyCode::BackTab,
                "delete" | "del" => KeyCode::Delete,
                "insert" | "ins" => KeyCode::Insert,
                "home" => KeyCode::Home,
                "end" => KeyCode::End,
                "pageup" | "pgup" => KeyCode::PageUp,
                "pagedown" | "pgdn" => KeyCode::PageDown,
                "up" => KeyCode::Up,
                "down" => KeyCode::Down,
                "left" => KeyCode::Left,
                "right" => KeyCode::Right,
                "space" => KeyCode::Char(' '),
                "plus" => KeyCode::Char('+'),
                k if k.starts_with('f') => {
                    let n: u8 = k[1..].parse().map_err(|_| err())?;
                    if !(1..=24).contains(&n) {
                        return Err(err());
                    }
                    KeyCode::F(n)
                }
                _ => return Err(err()),
            },
        };
        Ok(KeyEvent { code, mods })
    }
}

impl fmt::Display for KeyEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.mods.ctrl {
            f.write_str("ctrl+")?;
        }
        if self.mods.alt {
            f.write_str("alt+")?;
        }
        if self.mods.shift {
            f.write_str("shift+")?;
        }
        match self.code {
            KeyCode::Char(' ') => f.write_str("space"),
            KeyCode::Char('+') => f.write_str("plus"),
            KeyCode::Char(c) => write!(f, "{c}"),
            KeyCode::F(n) => write!(f, "f{n}"),
            other => write!(f, "{}", format!("{other:?}").to_ascii_lowercase()),
        }
    }
}

/// Mouse buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
}

/// What happened with the mouse.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
pub enum MouseKind {
    Down(MouseButton),
    Up(MouseButton),
    Drag(MouseButton),
    Moved,
    ScrollUp,
    ScrollDown,
}

/// A mouse event at a screen cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MouseEvent {
    /// What happened.
    pub kind: MouseKind,
    /// Screen cell.
    pub pos: Point,
    /// Held modifiers.
    pub mods: Modifiers,
}

/// Any input a backend can report.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InputEvent {
    /// A key was pressed (or auto-repeated).
    Key(KeyEvent),
    /// A key was released. Only sent by backends whose
    /// `Capabilities::key_release` is true.
    KeyUp(KeyEvent),
    /// Mouse activity.
    Mouse(MouseEvent),
    /// Raw relative mouse motion, in device units, independent of the cursor position (for
    /// mouse-look). Only window backends send it; terminals can't report it.
    MouseMotion {
        /// Horizontal motion (right is positive).
        dx: i32,
        /// Vertical motion (down is positive).
        dy: i32,
    },
    /// The drawable area changed size.
    Resize(Size),
    /// Focus gained (`true`) or lost (`false`).
    Focus(bool),
    /// The platform asked the app to close (window closed, input exhausted in tests, ...).
    CloseRequested,
}

impl From<KeyEvent> for InputEvent {
    fn from(k: KeyEvent) -> Self {
        InputEvent::Key(k)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(s: &str) -> KeyEvent {
        s.parse().unwrap()
    }

    #[test]
    fn parse_chords() {
        assert_eq!(k("j"), KeyEvent::char('j'));
        assert_eq!(k("J"), KeyEvent::char('J'));
        assert_eq!(k("ctrl+c"), KeyEvent::ctrl('c'));
        assert_eq!(k("+"), KeyEvent::char('+'));
        assert_eq!(k("plus"), KeyEvent::char('+'));
        assert_eq!(k("space"), KeyEvent::char(' '));
        assert_eq!(
            k("Alt+Shift+Left"),
            KeyEvent::with_mods(
                KeyCode::Left,
                Modifiers {
                    shift: true,
                    alt: true,
                    ctrl: false
                }
            )
        );
        assert_eq!(k("F12"), KeyEvent::new(KeyCode::F(12)));
        assert_eq!(k("esc"), KeyEvent::new(KeyCode::Esc));
        for bad in ["", "ctrl+", "hyper+x", "f0", "f25", "fx", "nope"] {
            assert!(bad.parse::<KeyEvent>().is_err(), "{bad} should fail");
        }
    }

    #[test]
    fn hold_key_normalizes_letters() {
        assert_eq!(KeyCode::Char('W').hold_key(), KeyCode::Char('w'));
        assert_eq!(KeyCode::Char('>').hold_key(), KeyCode::Char('>'));
        assert_eq!(KeyCode::Up.hold_key(), KeyCode::Up);
        assert_eq!(KeyCode::from('x'), KeyCode::Char('x'));
    }

    #[test]
    fn display_roundtrips() {
        for s in [
            "j",
            "ctrl+c",
            "alt+shift+left",
            "f5",
            "space",
            "plus",
            "enter",
            "pageup",
        ] {
            assert_eq!(k(s).to_string(), s);
            assert_eq!(k(&k(s).to_string()), k(s));
        }
    }
}
