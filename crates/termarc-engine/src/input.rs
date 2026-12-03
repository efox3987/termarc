//! Per-frame input state and rebindable actions.

use std::collections::HashMap;
use std::fmt::Debug;
use std::hash::Hash;
use termarc_core::Point;
use termarc_input::{InputEvent, KeyEvent, MouseButton, MouseEvent, MouseKind};

/// Input received this frame.
///
/// Terminals only report key *presses* (no releases), so there is no "held" state: a key is
/// either pressed this frame or not.
#[derive(Debug, Default, Clone)]
pub struct Input {
    keys: Vec<KeyEvent>,
    mouse: Vec<MouseEvent>,
    mouse_pos: Option<Point>,
    focused: bool,
}

impl Input {
    pub(crate) fn begin_frame(&mut self) {
        self.keys.clear();
        self.mouse.clear();
    }

    pub(crate) fn handle(&mut self, ev: &InputEvent) {
        match ev {
            InputEvent::Key(k) => self.keys.push(*k),
            InputEvent::Mouse(m) => {
                self.mouse_pos = Some(m.pos);
                self.mouse.push(*m);
            }
            InputEvent::Focus(f) => self.focused = *f,
            InputEvent::Resize(_) | InputEvent::CloseRequested => {}
        }
    }

    /// Whether exactly this key chord was pressed this frame.
    pub fn just_pressed(&self, key: impl Into<KeyEvent>) -> bool {
        let k = key.into();
        self.keys.contains(&k)
    }

    /// Key presses this frame, in order.
    pub fn keys(&self) -> &[KeyEvent] {
        &self.keys
    }

    /// Printable characters typed this frame (no ctrl/alt).
    pub fn typed_chars(&self) -> impl Iterator<Item = char> + '_ {
        self.keys.iter().filter_map(|k| match k.code {
            termarc_input::KeyCode::Char(c) if !k.mods.ctrl && !k.mods.alt => Some(c),
            _ => None,
        })
    }

    /// Mouse events this frame.
    pub fn mouse_events(&self) -> &[MouseEvent] {
        &self.mouse
    }

    /// Last known mouse position.
    pub fn mouse_pos(&self) -> Option<Point> {
        self.mouse_pos
    }

    /// Where `button` was pressed this frame, if it was.
    pub fn clicked(&self, button: MouseButton) -> Option<Point> {
        self.mouse
            .iter()
            .find(|m| m.kind == MouseKind::Down(button))
            .map(|m| m.pos)
    }

    /// Whether any key was pressed this frame.
    pub fn any_key(&self) -> bool {
        !self.keys.is_empty()
    }
}

/// A game-defined action enum, e.g. `enum Act { Move(Dir), Wait, Quit }`.
pub trait Action: Copy + Eq + Hash + Debug + 'static {}
impl<T: Copy + Eq + Hash + Debug + 'static> Action for T {}

/// Key bindings from chords to actions. Several keys may map to one action.
#[derive(Debug, Clone)]
pub struct ActionMap<A: Action> {
    bindings: HashMap<KeyEvent, A>,
}

impl<A: Action> Default for ActionMap<A> {
    fn default() -> Self {
        ActionMap {
            bindings: HashMap::new(),
        }
    }
}

impl<A: Action> ActionMap<A> {
    /// No bindings.
    pub fn new() -> Self {
        Self::default()
    }

    /// Bind (or rebind) a key. Returns the action it previously triggered.
    pub fn bind(&mut self, key: impl Into<KeyEvent>, action: A) -> Option<A> {
        self.bindings.insert(key.into(), action)
    }

    /// Builder-style [`ActionMap::bind`].
    pub fn with(mut self, key: impl Into<KeyEvent>, action: A) -> Self {
        self.bind(key, action);
        self
    }

    /// Bind many keys.
    pub fn with_all(mut self, pairs: impl IntoIterator<Item = (KeyEvent, A)>) -> Self {
        for (k, a) in pairs {
            self.bind(k, a);
        }
        self
    }

    /// Bind by chord string, e.g. `"ctrl+s"`. Panics on an invalid chord (it's a programming error).
    #[track_caller]
    pub fn with_chord(self, chord: &str, action: A) -> Self {
        let k: KeyEvent = chord.parse().unwrap_or_else(|e| panic!("{e}"));
        self.with(k, action)
    }

    /// Remove a key binding.
    pub fn unbind(&mut self, key: impl Into<KeyEvent>) -> Option<A> {
        self.bindings.remove(&key.into())
    }

    /// Remove every key bound to `action`.
    pub fn unbind_action(&mut self, action: A) {
        self.bindings.retain(|_, a| *a != action);
    }

    /// Action for a key, if bound.
    pub fn get(&self, key: &KeyEvent) -> Option<A> {
        self.bindings.get(key).copied()
    }

    /// Keys bound to `action`, sorted (for help screens).
    pub fn keys_for(&self, action: A) -> Vec<KeyEvent> {
        let mut v: Vec<KeyEvent> = self
            .bindings
            .iter()
            .filter(|(_, a)| **a == action)
            .map(|(k, _)| *k)
            .collect();
        v.sort();
        v
    }
}

/// Actions triggered this frame, derived from [`Input`] through the [`ActionMap`].
#[derive(Debug, Clone)]
pub struct ActionState<A: Action> {
    triggered: Vec<A>,
}

impl<A: Action> Default for ActionState<A> {
    fn default() -> Self {
        ActionState {
            triggered: Vec::new(),
        }
    }
}

impl<A: Action> ActionState<A> {
    /// Whether `a` was triggered this frame.
    pub fn just_triggered(&self, a: A) -> bool {
        self.triggered.contains(&a)
    }
    /// All triggered actions, in key order.
    pub fn triggered(&self) -> &[A] {
        &self.triggered
    }
    /// The first triggered action.
    pub fn first(&self) -> Option<A> {
        self.triggered.first().copied()
    }
    /// Remove and return the first triggered action (so later systems don't act on it too).
    pub fn take_first(&mut self) -> Option<A> {
        (!self.triggered.is_empty()).then(|| self.triggered.remove(0))
    }
    /// Recompute from this frame's input.
    pub fn update(&mut self, input: &Input, map: &ActionMap<A>) {
        self.triggered.clear();
        self.triggered
            .extend(input.keys().iter().filter_map(|k| map.get(k)));
    }
}

/// Ready-made key sets.
pub mod keys {
    use termarc_core::Dir;
    use termarc_input::{KeyCode, KeyEvent};

    /// Movement keys: arrows, vi-keys (`hjklyubn`) and numpad-style digits (`1-9` minus `5`).
    pub fn directions() -> Vec<(KeyEvent, Dir)> {
        use Dir::*;
        let mut v = vec![
            (KeyEvent::new(KeyCode::Up), N),
            (KeyEvent::new(KeyCode::Down), S),
            (KeyEvent::new(KeyCode::Left), W),
            (KeyEvent::new(KeyCode::Right), E),
        ];
        for (c, d) in [
            ('k', N),
            ('j', S),
            ('h', W),
            ('l', E),
            ('y', NW),
            ('u', NE),
            ('b', SW),
            ('n', SE),
        ] {
            v.push((KeyEvent::char(c), d));
        }
        for (c, d) in [
            ('8', N),
            ('2', S),
            ('4', W),
            ('6', E),
            ('7', NW),
            ('9', NE),
            ('1', SW),
            ('3', SE),
        ] {
            v.push((KeyEvent::char(c), d));
        }
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use termarc_core::Dir;
    use termarc_input::{KeyCode, Modifiers};

    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    enum Act {
        Move(Dir),
        Quit,
        Save,
    }

    fn input(keys: &[KeyEvent]) -> Input {
        let mut i = Input::default();
        for k in keys {
            i.handle(&InputEvent::Key(*k));
        }
        i
    }

    #[test]
    fn mapping_and_rebinding() {
        let mut map = ActionMap::new()
            .with_all(
                keys::directions()
                    .into_iter()
                    .map(|(k, d)| (k, Act::Move(d))),
            )
            .with('q', Act::Quit)
            .with_chord("ctrl+s", Act::Save);
        let mut st = ActionState::default();
        st.update(
            &input(&[
                KeyEvent::char('l'),
                KeyEvent::ctrl('s'),
                KeyEvent::char('z'),
            ]),
            &map,
        );
        assert_eq!(st.triggered(), [Act::Move(Dir::E), Act::Save]);
        assert!(st.just_triggered(Act::Save));
        assert_eq!(map.bind('q', Act::Save), Some(Act::Quit));
        st.update(&input(&[KeyEvent::char('q')]), &map);
        assert_eq!(st.first(), Some(Act::Save));
        assert_eq!(st.take_first(), Some(Act::Save));
        assert_eq!(st.first(), None);
        map.unbind_action(Act::Save);
        assert!(map.keys_for(Act::Save).is_empty());
        assert_eq!(map.keys_for(Act::Move(Dir::N)).len(), 3);
        // modifiers matter
        st.update(
            &input(&[KeyEvent::with_mods(KeyCode::Char('l'), Modifiers::ALT)]),
            &map,
        );
        assert!(st.triggered().is_empty());
    }

    #[test]
    fn input_frame_reset_and_queries() {
        let mut i = input(&[KeyEvent::char('a'), KeyEvent::ctrl('b')]);
        assert!(i.just_pressed('a'));
        assert!(!i.just_pressed('b'));
        assert_eq!(i.typed_chars().collect::<String>(), "a");
        i.handle(&InputEvent::Mouse(MouseEvent {
            kind: MouseKind::Down(MouseButton::Left),
            pos: Point::new(3, 4),
            mods: Modifiers::NONE,
        }));
        assert_eq!(i.clicked(MouseButton::Left), Some(Point::new(3, 4)));
        i.begin_frame();
        assert!(!i.any_key());
        assert_eq!(i.clicked(MouseButton::Left), None);
        assert_eq!(i.mouse_pos(), Some(Point::new(3, 4)), "position persists");
    }

    #[test]
    #[should_panic(expected = "invalid key chord")]
    fn bad_chord_panics() {
        let _ = ActionMap::<Act>::new().with_chord("hyper+x", Act::Quit);
    }
}
