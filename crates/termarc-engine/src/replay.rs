//! Recording and replaying sessions.
//!
//! A frame's outcome depends only on the world before it, the input events it consumed and the
//! time since the previous frame (which decides how many fixed steps run). A [`Recording`]
//! therefore stores, per frame, the time delta and the consumed events, plus the start-up state
//! the backend supplied (viewport size, hold mode). Replaying feeds those back in place of the
//! clock and the backend's input, so a deterministic game (seeded RNGs, no wall-clock reads in
//! systems) reproduces the session bit for bit, at any playback speed.
//!
//! Recordings are a small line-based text format (`termarc-replay 1`), stable across platforms.
//! An optional per-frame state checksum ([`App::checksum`](crate::App::checksum)) lets a replay
//! detect the first frame where it diverges.

use std::fmt::Write as _;
use std::time::Duration;
use termarc_core::{Error, Point, Result, Size};
use termarc_input::{InputEvent, KeyCode, KeyEvent, Modifiers, MouseButton, MouseEvent, MouseKind};

use crate::input::HoldMode;

const MAGIC: &str = "termarc-replay";
const VERSION: u32 = 1;

/// One recorded frame.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameRecord {
    /// Time since the previous frame (zero for the first).
    pub delta: Duration,
    /// Input events the frame consumed, in order.
    pub events: Vec<InputEvent>,
    /// State checksum after the frame, if a checksum function was set while recording.
    pub checksum: Option<u64>,
}

/// A recorded session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recording {
    /// Viewport size at start.
    pub viewport: Size,
    /// How held keys were detected while recording.
    pub hold_mode: HoldMode,
    /// Free-form key/value pairs (e.g. the game's seed and version).
    pub meta: Vec<(String, String)>,
    /// Every frame, in order.
    pub frames: Vec<FrameRecord>,
}

impl Recording {
    /// An empty recording.
    pub fn new(viewport: Size, hold_mode: HoldMode) -> Self {
        Recording {
            viewport,
            hold_mode,
            meta: Vec::new(),
            frames: Vec::new(),
        }
    }

    /// A metadata value.
    pub fn meta(&self, key: &str) -> Option<&str> {
        self.meta
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    /// Set (or replace) a metadata value.
    pub fn set_meta(&mut self, key: impl Into<String>, value: impl Into<String>) {
        let (key, value) = (key.into(), value.into());
        match self.meta.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => self.meta.push((key, value)),
        }
    }

    /// Total recorded time.
    pub fn duration(&self) -> Duration {
        self.frames.iter().map(|f| f.delta).sum()
    }

    /// Serialize to the text format.
    pub fn to_text(&self) -> String {
        let mut s = format!("{MAGIC} {VERSION}\n");
        let _ = writeln!(s, "viewport {} {}", self.viewport.w, self.viewport.h);
        let hold = match self.hold_mode {
            HoldMode::Exact => "exact",
            HoldMode::Repeat => "repeat",
        };
        let _ = writeln!(s, "hold {hold}");
        for (k, v) in &self.meta {
            let _ = writeln!(s, "meta {} {}", escape(k), escape(v));
        }
        for f in &self.frames {
            let _ = write!(s, "f {}", f.delta.as_nanos());
            if let Some(h) = f.checksum {
                let _ = write!(s, " h{h:x}");
            }
            for ev in &f.events {
                s.push(' ');
                encode_event(&mut s, ev);
            }
            s.push('\n');
        }
        s
    }

    /// Parse the text format.
    pub fn from_text(text: &str) -> Result<Recording> {
        let mut lines = text.lines().enumerate().map(|(i, l)| (i + 1, l.trim_end()));
        let bad = |n: usize, msg: &str| Error::parse(format!("replay line {n}: {msg}"));
        let (n, header) = lines.next().ok_or_else(|| Error::parse("empty replay"))?;
        let version = header
            .strip_prefix(MAGIC)
            .map(str::trim)
            .and_then(|v| v.parse::<u32>().ok())
            .ok_or_else(|| bad(n, "not a termarc replay"))?;
        if version != VERSION {
            return Err(bad(
                n,
                &format!("unsupported version {version} (expected {VERSION})"),
            ));
        }
        let mut rec = Recording::new(Size::new(80, 24), HoldMode::Repeat);
        for (n, line) in lines {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let mut parts = line.split(' ');
            match parts.next() {
                Some("viewport") => {
                    let w = parts.next().and_then(|v| v.parse().ok());
                    let h = parts.next().and_then(|v| v.parse().ok());
                    let (Some(w), Some(h)) = (w, h) else {
                        return Err(bad(n, "viewport needs width and height"));
                    };
                    rec.viewport = Size::new(w, h);
                }
                Some("hold") => {
                    rec.hold_mode = match parts.next() {
                        Some("exact") => HoldMode::Exact,
                        Some("repeat") => HoldMode::Repeat,
                        _ => return Err(bad(n, "hold must be exact or repeat")),
                    };
                }
                Some("meta") => {
                    let (Some(k), Some(v)) = (parts.next(), parts.next()) else {
                        return Err(bad(n, "meta needs a key and a value"));
                    };
                    rec.meta.push((
                        unescape(k).map_err(|e| bad(n, &e))?,
                        unescape(v).map_err(|e| bad(n, &e))?,
                    ));
                }
                Some("f") => {
                    let delta = parts
                        .next()
                        .and_then(|v| v.parse::<u64>().ok())
                        .ok_or_else(|| bad(n, "frame needs a delta in nanoseconds"))?;
                    let mut frame = FrameRecord {
                        delta: Duration::from_nanos(delta),
                        events: Vec::new(),
                        checksum: None,
                    };
                    for tok in parts {
                        if let Some(h) = tok.strip_prefix('h') {
                            frame.checksum = Some(
                                u64::from_str_radix(h, 16).map_err(|_| bad(n, "bad checksum"))?,
                            );
                        } else {
                            frame.events.push(
                                decode_event(tok).map_err(|e| bad(n, &format!("{e}: {tok:?}")))?,
                            );
                        }
                    }
                    rec.frames.push(frame);
                }
                Some(other) => return Err(bad(n, &format!("unknown record {other:?}"))),
                None => {}
            }
        }
        Ok(rec)
    }

    /// Write to a file.
    pub fn save(&self, path: impl AsRef<std::path::Path>) -> Result<()> {
        std::fs::write(path, self.to_text())?;
        Ok(())
    }

    /// Read from a file.
    pub fn load(path: impl AsRef<std::path::Path>) -> Result<Recording> {
        Recording::from_text(&std::fs::read_to_string(path)?)
    }
}

/// Percent-escape spaces, `%` and control characters so a value is one token.
fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c == '%' || c.is_whitespace() || c.is_control() {
            for b in c.to_string().bytes() {
                let _ = write!(out, "%{b:02X}");
            }
        } else {
            out.push(c);
        }
    }
    if out.is_empty() { "%".into() } else { out }
}

fn unescape(s: &str) -> std::result::Result<String, String> {
    if s == "%" {
        return Ok(String::new());
    }
    let mut bytes = Vec::new();
    let mut it = s.bytes();
    while let Some(b) = it.next() {
        if b == b'%' {
            let hex: Vec<u8> = it.by_ref().take(2).collect();
            let h = std::str::from_utf8(&hex)
                .ok()
                .and_then(|h| u8::from_str_radix(h, 16).ok())
                .ok_or("bad escape")?;
            bytes.push(h);
        } else {
            bytes.push(b);
        }
    }
    String::from_utf8(bytes).map_err(|_| "bad utf-8".to_string())
}

const NAMED: [(KeyCode, &str); 15] = [
    (KeyCode::Enter, "enter"),
    (KeyCode::Esc, "esc"),
    (KeyCode::Backspace, "bs"),
    (KeyCode::Tab, "tab"),
    (KeyCode::BackTab, "btab"),
    (KeyCode::Delete, "del"),
    (KeyCode::Insert, "ins"),
    (KeyCode::Home, "home"),
    (KeyCode::End, "end"),
    (KeyCode::PageUp, "pgup"),
    (KeyCode::PageDown, "pgdn"),
    (KeyCode::Up, "up"),
    (KeyCode::Down, "down"),
    (KeyCode::Left, "left"),
    (KeyCode::Right, "right"),
];

fn encode_mods(s: &mut String, m: Modifiers) {
    if m.shift {
        s.push('s');
    }
    if m.ctrl {
        s.push('c');
    }
    if m.alt {
        s.push('a');
    }
}

fn encode_key(s: &mut String, k: &KeyEvent) {
    encode_mods(s, k.mods);
    s.push(':');
    match k.code {
        KeyCode::Char(c) => {
            let _ = write!(s, "x{:x}", c as u32);
        }
        KeyCode::F(n) => {
            let _ = write!(s, "f{n}");
        }
        code => {
            let name = NAMED
                .iter()
                .find(|(c, _)| *c == code)
                .map_or("?", |(_, n)| n);
            s.push_str(name);
        }
    }
}

fn button(b: MouseButton) -> char {
    match b {
        MouseButton::Left => 'l',
        MouseButton::Right => 'r',
        MouseButton::Middle => 'm',
    }
}

fn encode_event(s: &mut String, ev: &InputEvent) {
    match ev {
        InputEvent::Key(k) => {
            s.push('k');
            encode_key(s, k);
        }
        InputEvent::KeyUp(k) => {
            s.push('u');
            encode_key(s, k);
        }
        InputEvent::Mouse(m) => {
            s.push('m');
            encode_mods(s, m.mods);
            s.push(':');
            match m.kind {
                MouseKind::Down(b) => {
                    s.push('d');
                    s.push(button(b));
                }
                MouseKind::Up(b) => {
                    s.push('u');
                    s.push(button(b));
                }
                MouseKind::Drag(b) => {
                    s.push('g');
                    s.push(button(b));
                }
                MouseKind::Moved => s.push_str("mv"),
                MouseKind::ScrollUp => s.push_str("su"),
                MouseKind::ScrollDown => s.push_str("sd"),
            }
            let _ = write!(s, ":{},{}", m.pos.x, m.pos.y);
        }
        InputEvent::MouseMotion { dx, dy } => {
            let _ = write!(s, "v{dx},{dy}");
        }
        InputEvent::Resize(size) => {
            let _ = write!(s, "r{}x{}", size.w, size.h);
        }
        InputEvent::Focus(f) => s.push_str(if *f { "F1" } else { "F0" }),
        InputEvent::CloseRequested => s.push('X'),
    }
}

fn decode_mods(m: &str) -> std::result::Result<Modifiers, String> {
    let mut out = Modifiers::NONE;
    for c in m.chars() {
        match c {
            's' => out.shift = true,
            'c' => out.ctrl = true,
            'a' => out.alt = true,
            _ => return Err(format!("unknown modifier {c:?}")),
        }
    }
    Ok(out)
}

fn decode_key(body: &str) -> std::result::Result<KeyEvent, String> {
    let (mods, code) = body.split_once(':').ok_or("missing ':'")?;
    let mods = decode_mods(mods)?;
    let code = if let Some(hex) = code.strip_prefix('x') {
        let c = u32::from_str_radix(hex, 16)
            .ok()
            .and_then(char::from_u32)
            .ok_or("bad character code")?;
        KeyCode::Char(c)
    } else if let Some(n) = code.strip_prefix('f').and_then(|n| n.parse().ok()) {
        KeyCode::F(n)
    } else {
        NAMED
            .iter()
            .find(|(_, n)| *n == code)
            .map(|(c, _)| *c)
            .ok_or("unknown key")?
    };
    Ok(KeyEvent::with_mods(code, mods))
}

fn decode_event(tok: &str) -> std::result::Result<InputEvent, String> {
    let (kind, body) = tok.split_at(tok.chars().next().map_or(0, char::len_utf8));
    Ok(match kind {
        "k" => InputEvent::Key(decode_key(body)?),
        "u" => InputEvent::KeyUp(decode_key(body)?),
        "m" => {
            let mut parts = body.split(':');
            let mods = decode_mods(parts.next().ok_or("missing modifiers")?)?;
            let what = parts.next().ok_or("missing mouse kind")?;
            let pos = parts.next().ok_or("missing position")?;
            let btn = |c: Option<char>| match c {
                Some('l') => Ok(MouseButton::Left),
                Some('r') => Ok(MouseButton::Right),
                Some('m') => Ok(MouseButton::Middle),
                _ => Err("bad mouse button".to_string()),
            };
            let mut cs = what.chars();
            let k = match (cs.next(), what) {
                (_, "mv") => MouseKind::Moved,
                (_, "su") => MouseKind::ScrollUp,
                (_, "sd") => MouseKind::ScrollDown,
                (Some('d'), _) => MouseKind::Down(btn(cs.next())?),
                (Some('u'), _) => MouseKind::Up(btn(cs.next())?),
                (Some('g'), _) => MouseKind::Drag(btn(cs.next())?),
                _ => return Err("bad mouse kind".into()),
            };
            let (x, y) = pos.split_once(',').ok_or("bad position")?;
            let p = Point::new(
                x.parse().map_err(|_| "bad x")?,
                y.parse().map_err(|_| "bad y")?,
            );
            InputEvent::Mouse(MouseEvent {
                kind: k,
                pos: p,
                mods,
            })
        }
        "v" => {
            let (dx, dy) = body.split_once(',').ok_or("bad motion")?;
            InputEvent::MouseMotion {
                dx: dx.parse().map_err(|_| "bad dx")?,
                dy: dy.parse().map_err(|_| "bad dy")?,
            }
        }
        "r" => {
            let (w, h) = body.split_once('x').ok_or("bad size")?;
            InputEvent::Resize(Size::new(
                w.parse().map_err(|_| "bad width")?,
                h.parse().map_err(|_| "bad height")?,
            ))
        }
        "F" => match body {
            "1" => InputEvent::Focus(true),
            "0" => InputEvent::Focus(false),
            _ => return Err("bad focus".into()),
        },
        "X" if body.is_empty() => InputEvent::CloseRequested,
        _ => return Err("unknown event".into()),
    })
}

/// A stable 64-bit FNV-1a hasher for state checksums (the same on every platform and Rust
/// version, unlike `DefaultHasher`).
#[derive(Clone, Copy, Debug)]
pub struct StateHash(u64);

impl Default for StateHash {
    fn default() -> Self {
        StateHash(0xcbf2_9ce4_8422_2325)
    }
}

impl StateHash {
    /// A fresh hasher.
    pub fn new() -> Self {
        Self::default()
    }
    /// Mix in bytes.
    pub fn bytes(mut self, bytes: &[u8]) -> Self {
        for b in bytes {
            self.0 ^= u64::from(*b);
            self.0 = self.0.wrapping_mul(0x0100_0000_01b3);
        }
        self
    }
    /// Mix in an integer.
    pub fn u64(self, v: u64) -> Self {
        self.bytes(&v.to_le_bytes())
    }
    /// Mix in an integer.
    pub fn i64(self, v: i64) -> Self {
        self.bytes(&v.to_le_bytes())
    }
    /// Mix in a float's exact bits.
    pub fn f32(self, v: f32) -> Self {
        self.bytes(&v.to_bits().to_le_bytes())
    }
    /// The hash.
    pub fn finish(self) -> u64 {
        self.0
    }
}

/// Where a replay stands (a resource while replaying).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ReplayStatus {
    /// Frames replayed so far.
    pub frame: usize,
    /// Frames in the recording.
    pub total: usize,
    /// All frames have been replayed.
    pub finished: bool,
    /// First frame whose checksum differed from the recording's, if any.
    pub diverged_at: Option<usize>,
}

/// What happens when a replay runs out of frames.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ReplayEnd {
    /// Exit the app.
    #[default]
    Exit,
    /// Hand control to the player: input comes from the backend again (e.g. "take over" from a
    /// demo, or reproduce a bug and keep playing).
    Continue,
}

/// Replay settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReplayOptions {
    /// Playback speed when running with a real clock (`0` = as fast as possible). Speed never
    /// changes the result, only how long playback takes.
    pub speed: f32,
    /// Cap on any single wait during playback (long pauses in turn-based sessions).
    pub max_wait: Duration,
    /// What to do at the end.
    pub at_end: ReplayEnd,
}

impl Default for ReplayOptions {
    fn default() -> Self {
        ReplayOptions {
            speed: 1.0,
            max_wait: Duration::from_secs(1),
            at_end: ReplayEnd::Exit,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn key_code() -> impl Strategy<Value = KeyCode> {
        prop_oneof![
            any::<char>().prop_map(KeyCode::Char),
            (1u8..=24).prop_map(KeyCode::F),
            (0usize..15).prop_map(|i| NAMED[i].0),
        ]
    }
    fn mods() -> impl Strategy<Value = Modifiers> {
        (any::<bool>(), any::<bool>(), any::<bool>()).prop_map(|(shift, ctrl, alt)| Modifiers {
            shift,
            ctrl,
            alt,
        })
    }
    fn mouse_kind() -> impl Strategy<Value = MouseKind> {
        let b = prop_oneof![
            Just(MouseButton::Left),
            Just(MouseButton::Right),
            Just(MouseButton::Middle)
        ];
        prop_oneof![
            b.clone().prop_map(MouseKind::Down),
            b.clone().prop_map(MouseKind::Up),
            b.prop_map(MouseKind::Drag),
            Just(MouseKind::Moved),
            Just(MouseKind::ScrollUp),
            Just(MouseKind::ScrollDown),
        ]
    }
    fn event() -> impl Strategy<Value = InputEvent> {
        prop_oneof![
            (key_code(), mods()).prop_map(|(c, m)| InputEvent::Key(KeyEvent::with_mods(c, m))),
            (key_code(), mods()).prop_map(|(c, m)| InputEvent::KeyUp(KeyEvent::with_mods(c, m))),
            (mouse_kind(), -5i32..500, -5i32..500, mods()).prop_map(|(kind, x, y, mods)| {
                InputEvent::Mouse(MouseEvent {
                    kind,
                    pos: Point::new(x, y),
                    mods,
                })
            }),
            (any::<u16>(), any::<u16>()).prop_map(|(w, h)| InputEvent::Resize(Size::new(w, h))),
            (any::<i32>(), any::<i32>()).prop_map(|(dx, dy)| InputEvent::MouseMotion { dx, dy }),
            any::<bool>().prop_map(InputEvent::Focus),
            Just(InputEvent::CloseRequested),
        ]
    }

    proptest! {
        #[test]
        fn text_round_trip(
            frames in prop::collection::vec(
                (any::<u64>(), prop::collection::vec(event(), 0..4), any::<Option<u64>>()),
                0..30,
            ),
            meta in prop::collection::vec((".*", ".*"), 0..4),
            w in any::<u16>(), h in any::<u16>(), exact in any::<bool>(),
        ) {
            let mut rec = Recording::new(Size::new(w, h), if exact { HoldMode::Exact } else { HoldMode::Repeat });
            for (k, v) in meta {
                rec.meta.push((k, v));
            }
            rec.frames = frames
                .into_iter()
                .map(|(d, events, checksum)| FrameRecord { delta: Duration::from_nanos(d), events, checksum })
                .collect();
            let text = rec.to_text();
            prop_assert_eq!(Recording::from_text(&text).unwrap(), rec);
        }
    }

    #[test]
    fn readable_format() {
        let mut rec = Recording::new(Size::new(80, 24), HoldMode::Exact);
        rec.set_meta("seed", "42");
        rec.set_meta("game", "cave fall");
        rec.frames.push(FrameRecord {
            delta: Duration::ZERO,
            events: vec![],
            checksum: None,
        });
        rec.frames.push(FrameRecord {
            delta: Duration::from_millis(16),
            events: vec![
                InputEvent::Key(KeyEvent::char('w')),
                InputEvent::KeyUp(KeyEvent::new(KeyCode::Up)),
            ],
            checksum: Some(0xbeef),
        });
        assert_eq!(
            rec.to_text(),
            "termarc-replay 1\nviewport 80 24\nhold exact\nmeta seed 42\nmeta game cave%20fall\nf 0\nf 16000000 hbeef k:x77 u:up\n"
        );
        assert_eq!(rec.meta("game"), Some("cave fall"));
        assert_eq!(rec.duration(), Duration::from_millis(16));
    }

    #[test]
    fn parse_errors_name_the_line() {
        let err = |t: &str| Recording::from_text(t).unwrap_err().to_string();
        assert!(err("").contains("empty"));
        assert!(err("hello\n").contains("line 1: not a termarc replay"));
        assert!(err("termarc-replay 9\n").contains("unsupported version 9"));
        assert!(err("termarc-replay 1\nviewport 80\n").contains("line 2"));
        assert!(err("termarc-replay 1\nf 10 k:nope\n").contains("line 2: unknown key"));
        assert!(err("termarc-replay 1\nf x\n").contains("delta"));
        assert!(err("termarc-replay 1\nwhat\n").contains("unknown record"));
        assert!(Recording::from_text("termarc-replay 1\n# comment\n\nf 5\n").is_ok());
    }

    #[test]
    fn state_hash_is_stable() {
        // FNV-1a test vectors
        assert_eq!(StateHash::new().finish(), 0xcbf2_9ce4_8422_2325);
        assert_eq!(StateHash::new().bytes(b"a").finish(), 0xaf63_dc4c_8601_ec8c);
        assert_ne!(
            StateHash::new().f32(0.0).finish(),
            StateHash::new().f32(-0.0).finish()
        );
    }
}
