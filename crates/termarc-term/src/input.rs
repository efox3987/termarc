//! crossterm → termarc input translation. No crossterm type escapes this module.

use crossterm::event as ct;
use termarc_core::{Point, Size};
use termarc_input::{InputEvent, KeyCode, KeyEvent, Modifiers, MouseButton, MouseEvent, MouseKind};

fn mods(m: ct::KeyModifiers) -> Modifiers {
    Modifiers {
        shift: m.contains(ct::KeyModifiers::SHIFT),
        ctrl: m.contains(ct::KeyModifiers::CONTROL),
        alt: m.contains(ct::KeyModifiers::ALT),
    }
}

fn button(b: ct::MouseButton) -> MouseButton {
    match b {
        ct::MouseButton::Left => MouseButton::Left,
        ct::MouseButton::Right => MouseButton::Right,
        ct::MouseButton::Middle => MouseButton::Middle,
    }
}

fn key_code(c: ct::KeyCode) -> Option<KeyCode> {
    Some(match c {
        ct::KeyCode::Char(c) => KeyCode::Char(c),
        ct::KeyCode::F(n) => KeyCode::F(n),
        ct::KeyCode::Enter => KeyCode::Enter,
        ct::KeyCode::Esc => KeyCode::Esc,
        ct::KeyCode::Backspace => KeyCode::Backspace,
        ct::KeyCode::Tab => KeyCode::Tab,
        ct::KeyCode::BackTab => KeyCode::BackTab,
        ct::KeyCode::Delete => KeyCode::Delete,
        ct::KeyCode::Insert => KeyCode::Insert,
        ct::KeyCode::Home => KeyCode::Home,
        ct::KeyCode::End => KeyCode::End,
        ct::KeyCode::PageUp => KeyCode::PageUp,
        ct::KeyCode::PageDown => KeyCode::PageDown,
        ct::KeyCode::Up => KeyCode::Up,
        ct::KeyCode::Down => KeyCode::Down,
        ct::KeyCode::Left => KeyCode::Left,
        ct::KeyCode::Right => KeyCode::Right,
        _ => return None,
    })
}

/// Translate one crossterm event. Returns `None` for events the engine doesn't model
/// (key releases, pastes, media keys, ...).
pub fn translate_event(ev: ct::Event) -> Option<InputEvent> {
    match ev {
        ct::Event::Key(k) => {
            if k.kind == ct::KeyEventKind::Release {
                return None;
            }
            let code = key_code(k.code)?;
            let mut m = mods(k.modifiers);
            if matches!(code, KeyCode::Char(_)) {
                m.shift = false; // characters arrive already shifted
            }
            Some(InputEvent::Key(KeyEvent::with_mods(code, m)))
        }
        ct::Event::Mouse(m) => {
            let kind = match m.kind {
                ct::MouseEventKind::Down(b) => MouseKind::Down(button(b)),
                ct::MouseEventKind::Up(b) => MouseKind::Up(button(b)),
                ct::MouseEventKind::Drag(b) => MouseKind::Drag(button(b)),
                ct::MouseEventKind::Moved => MouseKind::Moved,
                ct::MouseEventKind::ScrollUp => MouseKind::ScrollUp,
                ct::MouseEventKind::ScrollDown => MouseKind::ScrollDown,
                _ => return None,
            };
            Some(InputEvent::Mouse(MouseEvent {
                kind,
                pos: Point::new(i32::from(m.column), i32::from(m.row)),
                mods: mods(m.modifiers),
            }))
        }
        ct::Event::Resize(w, h) => Some(InputEvent::Resize(Size::new(w, h))),
        ct::Event::FocusGained => Some(InputEvent::Focus(true)),
        ct::Event::FocusLost => Some(InputEvent::Focus(false)),
        ct::Event::Paste(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ct::{KeyEventKind as K, KeyModifiers as M};

    fn key(code: ct::KeyCode, m: M, kind: K) -> ct::Event {
        ct::Event::Key(ct::KeyEvent::new_with_kind(code, m, kind))
    }

    #[test]
    fn key_table() {
        let cases = [
            (ct::KeyCode::Char('a'), M::NONE, Some(KeyEvent::char('a'))),
            (ct::KeyCode::Char('A'), M::SHIFT, Some(KeyEvent::char('A'))),
            (
                ct::KeyCode::Char('c'),
                M::CONTROL,
                Some(KeyEvent::ctrl('c')),
            ),
            (
                ct::KeyCode::Up,
                M::SHIFT,
                Some(KeyEvent::with_mods(KeyCode::Up, Modifiers::SHIFT)),
            ),
            (
                ct::KeyCode::F(5),
                M::ALT,
                Some(KeyEvent::with_mods(KeyCode::F(5), Modifiers::ALT)),
            ),
            (
                ct::KeyCode::Enter,
                M::NONE,
                Some(KeyEvent::new(KeyCode::Enter)),
            ),
            (ct::KeyCode::Esc, M::NONE, Some(KeyEvent::new(KeyCode::Esc))),
            (
                ct::KeyCode::BackTab,
                M::SHIFT,
                Some(KeyEvent::with_mods(KeyCode::BackTab, Modifiers::SHIFT)),
            ),
            (ct::KeyCode::CapsLock, M::NONE, None),
            (ct::KeyCode::Null, M::NONE, None),
        ];
        for (code, m, want) in cases {
            assert_eq!(
                translate_event(key(code, m, K::Press)),
                want.map(InputEvent::Key),
                "{code:?}"
            );
        }
    }

    #[test]
    fn release_ignored_repeat_kept() {
        assert_eq!(
            translate_event(key(ct::KeyCode::Char('x'), M::NONE, K::Release)),
            None
        );
        assert_eq!(
            translate_event(key(ct::KeyCode::Char('x'), M::NONE, K::Repeat)),
            Some(InputEvent::Key(KeyEvent::char('x')))
        );
    }

    #[test]
    fn mouse_resize_focus() {
        let m = ct::Event::Mouse(ct::MouseEvent {
            kind: ct::MouseEventKind::Down(ct::MouseButton::Left),
            column: 3,
            row: 7,
            modifiers: M::CONTROL,
        });
        assert_eq!(
            translate_event(m),
            Some(InputEvent::Mouse(MouseEvent {
                kind: MouseKind::Down(MouseButton::Left),
                pos: Point::new(3, 7),
                mods: Modifiers::CTRL
            }))
        );
        assert_eq!(
            translate_event(ct::Event::Resize(80, 24)),
            Some(InputEvent::Resize(Size::new(80, 24)))
        );
        assert_eq!(
            translate_event(ct::Event::FocusLost),
            Some(InputEvent::Focus(false))
        );
        assert_eq!(translate_event(ct::Event::Paste("x".into())), None);
        let scroll_left = ct::Event::Mouse(ct::MouseEvent {
            kind: ct::MouseEventKind::ScrollLeft,
            column: 0,
            row: 0,
            modifiers: M::NONE,
        });
        assert_eq!(translate_event(scroll_left), None);
    }
}
