//! Window input translation follows the terminal backend's conventions exactly.
#![allow(missing_docs)]

use termarc_core::{Point, Size};
use termarc_gpu::cells::Layout;
use termarc_gpu::input::{MouseTracker, cell_at, translate_key};
use termarc_input::{InputEvent, KeyCode, KeyEvent, Modifiers, MouseButton, MouseEvent, MouseKind};
use winit::keyboard::{Key, NamedKey};

fn ch(s: &str) -> Key {
    Key::Character(s.into())
}

fn press(key: Key, unmodified: Key, mods: Modifiers) -> Option<InputEvent> {
    translate_key(&key, &unmodified, mods, true)
}

const SHIFT: Modifiers = Modifiers::SHIFT;
const CTRL: Modifiers = Modifiers::CTRL;
const ALT: Modifiers = Modifiers::ALT;

#[test]
fn key_table_matches_the_terminal() {
    let k = |e: KeyEvent| Some(InputEvent::Key(e));
    let cases: Vec<(Key, Key, Modifiers, Option<InputEvent>)> = vec![
        (ch("a"), ch("a"), Modifiers::NONE, k(KeyEvent::char('a'))),
        // characters arrive shifted, with no SHIFT modifier
        (ch("A"), ch("a"), SHIFT, k(KeyEvent::char('A'))),
        (ch(">"), ch("."), SHIFT, k(KeyEvent::char('>'))),
        (ch("1"), ch("1"), Modifiers::NONE, k(KeyEvent::char('1'))),
        // chords use the unmodified key (macOS Option turns 'a' into 'å')
        (ch("\u{3}"), ch("c"), CTRL, k(KeyEvent::ctrl('c'))),
        (
            ch("å"),
            ch("a"),
            ALT,
            k(KeyEvent::with_mods(KeyCode::Char('a'), ALT)),
        ),
        (
            ch("C"),
            ch("c"),
            Modifiers {
                ctrl: true,
                shift: true,
                alt: false,
            },
            k(KeyEvent::ctrl('C')),
        ),
        // space is a character
        (
            Key::Named(NamedKey::Space),
            Key::Named(NamedKey::Space),
            Modifiers::NONE,
            k(KeyEvent::char(' ')),
        ),
        (
            Key::Named(NamedKey::Space),
            Key::Named(NamedKey::Space),
            SHIFT,
            k(KeyEvent::char(' ')),
        ),
        // named keys keep their modifiers
        (
            Key::Named(NamedKey::ArrowUp),
            Key::Named(NamedKey::ArrowUp),
            Modifiers::NONE,
            k(KeyEvent::new(KeyCode::Up)),
        ),
        (
            Key::Named(NamedKey::ArrowUp),
            Key::Named(NamedKey::ArrowUp),
            SHIFT,
            k(KeyEvent::with_mods(KeyCode::Up, SHIFT)),
        ),
        (
            Key::Named(NamedKey::Tab),
            Key::Named(NamedKey::Tab),
            SHIFT,
            k(KeyEvent::with_mods(KeyCode::BackTab, SHIFT)),
        ),
        (
            Key::Named(NamedKey::Tab),
            Key::Named(NamedKey::Tab),
            Modifiers::NONE,
            k(KeyEvent::new(KeyCode::Tab)),
        ),
        (
            Key::Named(NamedKey::Enter),
            Key::Named(NamedKey::Enter),
            Modifiers::NONE,
            k(KeyEvent::new(KeyCode::Enter)),
        ),
        (
            Key::Named(NamedKey::Escape),
            Key::Named(NamedKey::Escape),
            Modifiers::NONE,
            k(KeyEvent::new(KeyCode::Esc)),
        ),
        (
            Key::Named(NamedKey::F3),
            Key::Named(NamedKey::F3),
            Modifiers::NONE,
            k(KeyEvent::new(KeyCode::F(3))),
        ),
        (
            Key::Named(NamedKey::Backspace),
            Key::Named(NamedKey::Backspace),
            Modifiers::NONE,
            k(KeyEvent::new(KeyCode::Backspace)),
        ),
        // lone modifiers and keys the engine doesn't model
        (
            Key::Named(NamedKey::Shift),
            Key::Named(NamedKey::Shift),
            SHIFT,
            None,
        ),
        (
            Key::Named(NamedKey::AudioVolumeUp),
            Key::Named(NamedKey::AudioVolumeUp),
            Modifiers::NONE,
            None,
        ),
        (ch("e\u{301}"), ch("e\u{301}"), Modifiers::NONE, None),
    ];
    for (key, unmod, mods, want) in cases {
        assert_eq!(
            press(key.clone(), unmod, mods),
            want,
            "{key:?} with {mods:?}"
        );
    }
}

#[test]
fn releases_mirror_presses() {
    assert_eq!(
        translate_key(&ch("w"), &ch("w"), Modifiers::NONE, false),
        Some(InputEvent::KeyUp(KeyEvent::char('w')))
    );
    assert_eq!(
        translate_key(
            &Key::Named(NamedKey::ArrowLeft),
            &Key::Named(NamedKey::ArrowLeft),
            Modifiers::NONE,
            false
        ),
        Some(InputEvent::KeyUp(KeyEvent::new(KeyCode::Left)))
    );
}

fn layout() -> (Layout, Size) {
    let grid = Size::new(10, 5);
    (Layout::centred(grid, (8, 16), (100, 100)), grid)
}

#[test]
fn pixels_map_to_cells_through_the_layout() {
    let (l, g) = layout();
    assert_eq!(l.origin, (10, 10));
    assert_eq!(cell_at(&l, g, 10.0, 10.0), Point::new(0, 0));
    assert_eq!(cell_at(&l, g, 17.9, 25.9), Point::new(0, 0));
    assert_eq!(cell_at(&l, g, 18.0, 26.0), Point::new(1, 1));
    assert_eq!(cell_at(&l, g, 89.9, 89.9), Point::new(9, 4));
    // the margin clamps to the nearest edge cell
    assert_eq!(cell_at(&l, g, 0.0, 0.0), Point::new(0, 0));
    assert_eq!(cell_at(&l, g, 500.0, 500.0), Point::new(9, 4));
}

fn mouse(kind: MouseKind, x: i32, y: i32) -> Option<InputEvent> {
    Some(InputEvent::Mouse(MouseEvent {
        kind,
        pos: Point::new(x, y),
        mods: Modifiers::NONE,
    }))
}

#[test]
fn mouse_moves_drags_and_clicks_like_a_terminal() {
    let mut m = MouseTracker::default();
    let none = Modifiers::NONE;
    assert_eq!(
        m.button(MouseButton::Left, true, none),
        None,
        "no position yet"
    );
    assert_eq!(
        m.moved(Point::new(2, 3), none),
        mouse(MouseKind::Moved, 2, 3)
    );
    assert_eq!(m.moved(Point::new(2, 3), none), None, "same cell: no event");
    assert_eq!(
        m.button(MouseButton::Left, true, none),
        mouse(MouseKind::Down(MouseButton::Left), 2, 3)
    );
    assert_eq!(
        m.moved(Point::new(3, 3), none),
        mouse(MouseKind::Drag(MouseButton::Left), 3, 3)
    );
    assert_eq!(
        m.button(MouseButton::Left, false, none),
        mouse(MouseKind::Up(MouseButton::Left), 3, 3)
    );
    assert_eq!(
        m.moved(Point::new(4, 3), none),
        mouse(MouseKind::Moved, 4, 3)
    );
    m.button(MouseButton::Right, true, none);
    m.release_all();
    assert_eq!(
        m.moved(Point::new(5, 3), none),
        mouse(MouseKind::Moved, 5, 3),
        "focus loss drops held buttons"
    );
}

#[test]
fn wheel_accumulates_fractions() {
    let mut m = MouseTracker::default();
    let none = Modifiers::NONE;
    m.moved(Point::new(1, 1), none);
    assert_eq!(m.wheel(2.0, none).len(), 2);
    assert!(m.wheel(0.4, none).is_empty());
    let evs = m.wheel(0.7, none);
    assert_eq!(evs, vec![mouse(MouseKind::ScrollUp, 1, 1).unwrap()]);
    assert_eq!(
        m.wheel(-1.2, none),
        vec![mouse(MouseKind::ScrollDown, 1, 1).unwrap()]
    );
}

#[test]
fn raw_motion_reports_whole_units_and_carries_fractions() {
    let mut m = MouseTracker::default();
    assert_eq!(m.motion(0.4, -0.3), None);
    assert_eq!(
        m.motion(0.7, -0.8),
        Some(InputEvent::MouseMotion { dx: 1, dy: -1 })
    );
    assert_eq!(
        m.motion(3.0, 0.0),
        Some(InputEvent::MouseMotion { dx: 3, dy: 0 })
    );
    let total: (i32, i32) = (0..100)
        .filter_map(|_| m.motion(0.25, 0.5))
        .map(|e| match e {
            InputEvent::MouseMotion { dx, dy } => (dx, dy),
            _ => unreachable!(),
        })
        .fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
    assert!(
        (24..=26).contains(&total.0) && (49..=51).contains(&total.1),
        "nothing lost: {total:?}"
    );
}
