//! Per-frame input state, held keys, and rebindable actions.

use std::collections::HashMap;
use std::fmt::Debug;
use std::hash::Hash;
use std::time::Duration;
use termarc_core::Point;
use termarc_input::{InputEvent, KeyCode, KeyEvent, MouseButton, MouseEvent, MouseKind};

/// How [`Input`] knows a key is held down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoldMode {
    /// The backend reports releases: held means "pressed and not yet released".
    Exact,
    /// No release events (most terminals): a key counts as held while auto-repeat presses keep
    /// arriving, and is released after a grace period without one (see [`HoldTiming`]).
    Repeat,
}

/// Grace periods for [`HoldMode::Repeat`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HoldTiming {
    /// After the first press: must exceed the OS key-repeat *delay* (typically 250–600 ms),
    /// or holding a key would flicker off before repeats start.
    pub initial: Duration,
    /// After a repeat: must exceed the repeat *interval* (typically 30–80 ms).
    pub repeat: Duration,
}

impl Default for HoldTiming {
    fn default() -> Self {
        HoldTiming {
            initial: Duration::from_millis(550),
            repeat: Duration::from_millis(120),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct Held {
    since: Duration,
    last: Duration,
    presses: u32,
}

/// Input received this frame, plus which keys are held down.
///
/// Key presses (`just_pressed`, `keys`) are per frame. Held state (`held`, `held_for`,
/// `just_released`) is tracked by key code with letters lowercased, so `w` stays held when
/// shift is pressed mid-hold. How "held" is detected depends on the backend: see [`HoldMode`].
#[derive(Debug, Clone)]
pub struct Input {
    keys: Vec<KeyEvent>,
    released: Vec<KeyCode>,
    mouse: Vec<MouseEvent>,
    mouse_pos: Option<Point>,
    motion: (i32, i32),
    focused: bool,
    held: HashMap<KeyCode, Held>,
    mode: HoldMode,
    timing: HoldTiming,
    now: Duration,
}

impl Default for Input {
    fn default() -> Self {
        Input {
            keys: Vec::new(),
            released: Vec::new(),
            mouse: Vec::new(),
            mouse_pos: None,
            motion: (0, 0),
            focused: true,
            held: HashMap::new(),
            mode: HoldMode::Repeat,
            timing: HoldTiming::default(),
            now: Duration::ZERO,
        }
    }
}

impl Input {
    /// Start a frame at time `now`: forget last frame's presses and releases.
    pub(crate) fn begin_frame(&mut self, now: Duration) {
        self.keys.clear();
        self.mouse.clear();
        self.released.clear();
        self.motion = (0, 0);
        self.now = now;
    }

    /// After this frame's events: in [`HoldMode::Repeat`], release keys whose repeats stopped.
    pub(crate) fn end_events(&mut self) {
        if self.mode != HoldMode::Repeat {
            return;
        }
        let (now, t) = (self.now, self.timing);
        let mut expired = Vec::new();
        self.held.retain(|k, h| {
            let grace = if h.presses > 1 { t.repeat } else { t.initial };
            let alive = now.saturating_sub(h.last) <= grace;
            if !alive {
                expired.push(*k);
            }
            alive
        });
        expired.sort();
        self.released.extend(expired);
    }

    pub(crate) fn handle(&mut self, ev: &InputEvent) {
        match ev {
            InputEvent::Key(k) => {
                self.keys.push(*k);
                let now = self.now;
                self.held
                    .entry(k.code.hold_key())
                    .and_modify(|h| {
                        h.last = now;
                        h.presses += 1;
                    })
                    .or_insert(Held {
                        since: now,
                        last: now,
                        presses: 1,
                    });
            }
            InputEvent::KeyUp(k) => {
                let code = k.code.hold_key();
                if self.held.remove(&code).is_some() {
                    self.released.push(code);
                }
            }
            InputEvent::Mouse(m) => {
                self.mouse_pos = Some(m.pos);
                self.mouse.push(*m);
            }
            InputEvent::MouseMotion { dx, dy } => {
                self.motion.0 = self.motion.0.saturating_add(*dx);
                self.motion.1 = self.motion.1.saturating_add(*dy);
            }
            InputEvent::Focus(f) => {
                self.focused = *f;
                if !f {
                    // Releases that happen while unfocused are never reported.
                    self.release_all();
                }
            }
            InputEvent::Resize(_) | InputEvent::CloseRequested => {}
        }
    }

    fn release_all(&mut self) {
        let mut all: Vec<KeyCode> = self.held.drain().map(|(k, _)| k).collect();
        all.sort();
        self.released.extend(all);
    }

    /// How held keys are detected (set by the engine from the backend's capabilities).
    pub fn hold_mode(&self) -> HoldMode {
        self.mode
    }

    pub(crate) fn set_hold_mode(&mut self, mode: HoldMode) {
        if mode != self.mode {
            self.mode = mode;
            self.release_all();
            self.released.clear();
        }
    }

    /// Grace periods used in [`HoldMode::Repeat`].
    pub fn hold_timing(&self) -> HoldTiming {
        self.timing
    }

    /// Tune the [`HoldMode::Repeat`] grace periods (e.g. from a settings screen).
    pub fn set_hold_timing(&mut self, timing: HoldTiming) {
        self.timing = timing;
    }

    /// Whether a key is held down (letters match either case).
    pub fn held(&self, code: impl Into<KeyCode>) -> bool {
        self.held.contains_key(&code.into().hold_key())
    }

    /// How long a key has been held, if it is.
    pub fn held_for(&self, code: impl Into<KeyCode>) -> Option<Duration> {
        self.held
            .get(&code.into().hold_key())
            .map(|h| self.now.saturating_sub(h.since))
    }

    /// Whether a key stopped being held this frame.
    pub fn just_released(&self, code: impl Into<KeyCode>) -> bool {
        self.released.contains(&code.into().hold_key())
    }

    /// All held keys, sorted.
    pub fn held_keys(&self) -> Vec<KeyCode> {
        let mut v: Vec<KeyCode> = self.held.keys().copied().collect();
        v.sort();
        v
    }

    /// Whether the app has focus (as last reported by the backend).
    pub fn focused(&self) -> bool {
        self.focused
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
            KeyCode::Char(c) if !k.mods.ctrl && !k.mods.alt => Some(c),
            _ => None,
        })
    }

    /// Raw relative mouse motion summed over this frame (see `InputEvent::MouseMotion`).
    pub fn mouse_motion(&self) -> (i32, i32) {
        self.motion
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

/// Actions triggered this frame and actions held down, derived from [`Input`] through the
/// [`ActionMap`].
#[derive(Debug, Clone)]
pub struct ActionState<A: Action> {
    triggered: Vec<A>,
    held: Vec<A>,
}

impl<A: Action> Default for ActionState<A> {
    fn default() -> Self {
        ActionState {
            triggered: Vec::new(),
            held: Vec::new(),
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
    /// Whether any key bound to `a` is held (modifiers ignored), e.g. thrust.
    pub fn held(&self, a: A) -> bool {
        self.held.contains(&a)
    }
    /// All held actions.
    pub fn held_actions(&self) -> &[A] {
        &self.held
    }
    /// Recompute from this frame's input.
    pub fn update(&mut self, input: &Input, map: &ActionMap<A>) {
        self.triggered.clear();
        self.triggered
            .extend(input.keys().iter().filter_map(|k| map.get(k)));
        self.held.clear();
        let mut bindings: Vec<(&KeyEvent, &A)> = map.bindings.iter().collect();
        bindings.sort_by_key(|(k, _)| **k);
        for (k, a) in bindings {
            if input.held(k.code) && !self.held.contains(a) {
                self.held.push(*a);
            }
        }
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
        i.begin_frame(Duration::ZERO);
        assert!(!i.any_key());
        assert_eq!(i.clicked(MouseButton::Left), None);
        assert_eq!(i.mouse_pos(), Some(Point::new(3, 4)), "position persists");
    }

    fn ms(n: u64) -> Duration {
        Duration::from_millis(n)
    }

    /// Run one frame at `t` with `events`.
    fn frame(i: &mut Input, t: u64, events: &[InputEvent]) {
        i.begin_frame(ms(t));
        for e in events {
            i.handle(e);
        }
        i.end_events();
    }

    fn down(c: char) -> InputEvent {
        InputEvent::Key(KeyEvent::char(c))
    }
    fn up(c: char) -> InputEvent {
        InputEvent::KeyUp(KeyEvent::char(c))
    }

    #[test]
    fn exact_mode_press_hold_release() {
        let mut i = Input::default();
        i.set_hold_mode(HoldMode::Exact);
        frame(&mut i, 0, &[down('w')]);
        assert!(i.held('w') && i.just_pressed('w'));
        frame(&mut i, 5_000, &[]);
        assert!(i.held('w'), "no timeout in exact mode");
        assert_eq!(i.held_for('w'), Some(ms(5_000)));
        assert!(!i.just_pressed('w'));
        frame(&mut i, 5_016, &[up('w')]);
        assert!(!i.held('w') && i.just_released('w'));
        frame(&mut i, 5_032, &[]);
        assert!(!i.just_released('w'), "released only for one frame");
        // releasing a key that isn't held is ignored
        frame(&mut i, 5_048, &[up('x')]);
        assert!(!i.just_released('x'));
    }

    #[test]
    fn case_insensitive_hold() {
        let mut i = Input::default();
        i.set_hold_mode(HoldMode::Exact);
        frame(&mut i, 0, &[down('w')]);
        frame(&mut i, 10, &[down('W')]); // shift pressed mid-hold: same key
        assert_eq!(i.held_keys(), [KeyCode::Char('w')]);
        frame(&mut i, 20, &[up('W')]);
        assert!(!i.held('w') && i.just_released('W'));
    }

    #[test]
    fn repeat_mode_follows_autorepeat() {
        let mut i = Input::default();
        assert_eq!(i.hold_mode(), HoldMode::Repeat, "safe default");
        let t = i.hold_timing();
        // single tap: held until the initial grace runs out
        frame(&mut i, 0, &[down('a')]);
        frame(&mut i, 500, &[]);
        assert!(i.held('a'), "within the OS repeat delay");
        frame(&mut i, 551, &[]);
        assert!(!i.held('a') && i.just_released('a'));
        // held key: first repeat after ~400ms, then every 33ms; release after repeats stop
        frame(&mut i, 1_000, &[down('a')]);
        let mut now = 1_400;
        for _ in 0..10 {
            frame(&mut i, now, &[down('a')]);
            assert!(i.held('a'));
            now += 33;
        }
        let last = now - 33;
        frame(&mut i, last + t.repeat.as_millis() as u64, &[]);
        assert!(i.held('a'), "inside the repeat grace");
        frame(&mut i, last + t.repeat.as_millis() as u64 + 1, &[]);
        assert!(
            !i.held('a') && i.just_released('a'),
            "released soon after repeats stop"
        );
        assert_eq!(i.held_for('a'), None);
    }

    #[test]
    fn repeat_mode_still_accepts_key_up() {
        let mut i = Input::default();
        frame(&mut i, 0, &[down('a'), up('a')]);
        assert!(!i.held('a') && i.just_released('a'));
    }

    #[test]
    fn focus_loss_releases_everything() {
        let mut i = Input::default();
        i.set_hold_mode(HoldMode::Exact);
        frame(
            &mut i,
            0,
            &[down('a'), InputEvent::Key(KeyEvent::new(KeyCode::Up))],
        );
        frame(&mut i, 10, &[InputEvent::Focus(false)]);
        assert!(i.held_keys().is_empty());
        assert!(i.just_released('a') && i.just_released(KeyCode::Up));
        assert!(!i.focused());
    }

    #[test]
    fn switching_mode_clears_held() {
        let mut i = Input::default();
        frame(&mut i, 0, &[down('a')]);
        i.set_hold_mode(HoldMode::Exact);
        assert!(i.held_keys().is_empty());
        let custom = HoldTiming {
            initial: ms(100),
            repeat: ms(20),
        };
        i.set_hold_timing(custom);
        assert_eq!(i.hold_timing(), custom);
    }

    #[test]
    fn held_actions_ignore_modifiers_and_dedupe() {
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        enum Ship {
            Thrust,
            Left,
        }
        let map = ActionMap::new()
            .with('w', Ship::Thrust)
            .with(KeyCode::Up, Ship::Thrust)
            .with('a', Ship::Left);
        let mut i = Input::default();
        i.set_hold_mode(HoldMode::Exact);
        let mut st = ActionState::default();
        frame(
            &mut i,
            0,
            &[down('w'), InputEvent::Key(KeyEvent::new(KeyCode::Up))],
        );
        st.update(&i, &map);
        assert_eq!(st.held_actions(), [Ship::Thrust]);
        assert!(st.just_triggered(Ship::Thrust));
        frame(&mut i, 16, &[up('w')]);
        st.update(&i, &map);
        assert!(st.held(Ship::Thrust), "Up still held");
        assert!(st.triggered().is_empty());
        frame(
            &mut i,
            32,
            &[InputEvent::KeyUp(KeyEvent::new(KeyCode::Up)), down('A')],
        );
        st.update(&i, &map);
        assert_eq!(
            st.held_actions(),
            [Ship::Left],
            "shifted letter still maps to its action"
        );
    }

    #[test]
    #[should_panic(expected = "invalid key chord")]
    fn bad_chord_panics() {
        let _ = ActionMap::<Act>::new().with_chord("hyper+x", Act::Quit);
    }
}
