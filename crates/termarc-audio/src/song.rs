//! Songs: instruments, tracks, step patterns and an order, written as text.
//!
//! ```text
//! # a .song file
//! tempo 112
//! meter 4 4                  # beats per bar, steps per beat
//! instrument bass saw attack=0.005 decay=0.2 sustain=0.5 release=0.1 cutoff=600 volume=0.5
//! instrument pad triangle attack=0.3 release=0.6 detune=7 volume=0.25
//! drum kick wave=sine freq=160 slide=-5 hold=0.02 release=0.18 punch=0.6 volume=0.9
//! track bass bass                        # track NAME INSTRUMENT [layer=N volume=V pan=P]
//! track pad pad layer=1
//! track kick kick layer=2
//! pattern verse 16           # pattern NAME STEPS, then one line per track
//!   bass: C2 - - . C2 . G1 - | C2 - - . Eb2 . G1 .
//!   kick: x . . . x . . . | x . . . x . x .
//! order verse verse          # the patterns in order
//! loop 0                     # where the order repeats from
//! ```
//!
//! In a pattern line, each step is a note (`C4`, `F#2`, `Bb3`; a `:N` suffix sets velocity
//! 1-9), `x` (a drum hit, or the track's last note again), `-` (hold the note before), or
//! `.` (rest). `|` is ignored (bar lines for the eye). `#` starts a comment where it starts
//! a word (so `C#4` is a note). Tracks belong to intensity layers
//! (0 = always heard; see `Audio::set_intensity`).

use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use crate::sfx::Sfx;
use crate::sound::Sound;
use crate::synth::{Adsr, FilterKind, Wave, midi_to_hz};

/// A synthesized instrument.
#[derive(Clone, Debug, PartialEq)]
pub struct Patch {
    /// Waveform.
    pub wave: Wave,
    /// Pulse width for square waves.
    pub duty: f32,
    /// Envelope.
    pub adsr: Adsr,
    /// Filter response.
    pub filter: FilterKind,
    /// Filter cutoff, Hz.
    pub cutoff: f32,
    /// Filter resonance.
    pub resonance: f32,
    /// How far the envelope opens the filter, octaves.
    pub env_filter: f32,
    /// A second oscillator detuned by this many cents (0 = one oscillator).
    pub detune: f32,
    /// Vibrato depth, semitones.
    pub vibrato: f32,
    /// Vibrato rate, Hz.
    pub vibrato_rate: f32,
    /// Gain.
    pub volume: f32,
}

impl Default for Patch {
    fn default() -> Patch {
        Patch {
            wave: Wave::Square,
            duty: 0.5,
            adsr: Adsr::default(),
            filter: FilterKind::Off,
            cutoff: 4000.0,
            resonance: 0.707,
            env_filter: 0.0,
            detune: 0.0,
            vibrato: 0.0,
            vibrato_rate: 5.0,
            volume: 0.4,
        }
    }
}

/// What a track plays with.
#[derive(Clone, Debug, PartialEq)]
pub enum Instrument {
    /// A synthesizer patch: notes have pitch and length.
    Synth(Patch),
    /// A one-shot sound effect recipe (drums): notes trigger it; pitch shifts it relative
    /// to middle C.
    Drum(Sfx),
}

/// A track: an instrument, a layer, a level and a place in the stereo field.
#[derive(Clone, Debug, PartialEq)]
pub struct Track {
    /// Its name.
    pub name: String,
    /// Index into [`Song::instruments`].
    pub instrument: usize,
    /// Intensity layer (0..=3): heard when the intensity is at least this.
    pub layer: u8,
    /// Gain.
    pub volume: f32,
    /// -1..=1.
    pub pan: f32,
}

/// A note in a pattern.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Note {
    /// Track index.
    pub track: usize,
    /// The step it starts on.
    pub step: u32,
    /// Length in steps.
    pub len: u32,
    /// MIDI note number (60 = middle C).
    pub key: u8,
    /// 0..1.
    pub velocity: f32,
}

/// A pattern: some steps of notes on any tracks.
#[derive(Clone, Debug, PartialEq)]
pub struct Pattern {
    /// Its name.
    pub name: String,
    /// Length in steps.
    pub steps: u32,
    /// Its notes, sorted by step.
    pub notes: Vec<Note>,
}

/// A song (independent of sample rate): parse with [`Song::parse`], play with
/// `Audio::music`.
#[derive(Clone, Debug, PartialEq)]
pub struct Song {
    /// Beats per minute.
    pub tempo: f32,
    /// Beats per bar.
    pub beats_per_bar: u32,
    /// Steps per beat (4 = sixteenth notes in 4/4).
    pub steps_per_beat: u32,
    /// Instruments, with names.
    pub instruments: Vec<(String, Instrument)>,
    /// Tracks.
    pub tracks: Vec<Track>,
    /// Patterns.
    pub patterns: Vec<Pattern>,
    /// Pattern indices in play order.
    pub order: Vec<usize>,
    /// Index into `order` to repeat from after the end (`None` = play once).
    pub loop_to: Option<usize>,
}

/// A problem in a song's text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SongError {
    /// 1-based line.
    pub line: usize,
    /// 1-based column.
    pub col: usize,
    /// What's wrong.
    pub msg: String,
}

impl fmt::Display for SongError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.col, self.msg)
    }
}

impl std::error::Error for SongError {}

/// Parse a note name: `C4`, `F#2`, `Bb3`, `c-1` (MIDI 0..127).
pub fn parse_note(s: &str) -> Option<u8> {
    let mut chars = s.chars();
    let letter = chars.next()?.to_ascii_uppercase();
    let base = match letter {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return None,
    };
    let rest: &str = chars.as_str();
    let (acc, octave) = if let Some(r) = rest.strip_prefix('#') {
        (1, r)
    } else if let Some(r) = rest.strip_prefix('b') {
        (-1, r)
    } else {
        (0, rest)
    };
    let octave: i32 = octave.parse().ok()?;
    let n = (octave + 1) * 12 + base + acc;
    u8::try_from(n).ok().filter(|n| *n <= 127)
}

/// The line without its comment: `#` starts one only at the beginning of a token, so sharps
/// in notes (`C#4`) are notes.
fn strip_comment(line: &str) -> &str {
    let mut prev_space = true;
    for (i, c) in line.char_indices() {
        if c == '#' && prev_space {
            return &line[..i];
        }
        prev_space = c.is_whitespace();
    }
    line
}

/// Tokens with their 1-based columns.
fn tokens(line: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, c) in line.char_indices() {
        if c.is_whitespace() {
            if let Some(s) = start.take() {
                out.push((s + 1, &line[s..i]));
            }
        } else if start.is_none() {
            start = Some(i);
        }
    }
    if let Some(s) = start {
        out.push((s + 1, &line[s..]));
    }
    out
}

impl Song {
    /// Parse the text form (see the module docs).
    pub fn parse(text: &str) -> Result<Song, SongError> {
        let mut song = Song {
            tempo: 120.0,
            beats_per_bar: 4,
            steps_per_beat: 4,
            instruments: Vec::new(),
            tracks: Vec::new(),
            patterns: Vec::new(),
            order: Vec::new(),
            loop_to: None,
        };
        let mut inst_ix: HashMap<String, usize> = HashMap::new();
        let mut track_ix: HashMap<String, usize> = HashMap::new();
        let mut pattern_ix: HashMap<String, usize> = HashMap::new();
        let mut order_at: Option<(usize, usize)> = None;
        let mut loop_at: Option<(usize, usize, usize)> = None;
        // the pattern being filled: (index, steps)
        let mut current: Option<usize> = None;
        for (ln, raw) in text.lines().enumerate() {
            let line_no = ln + 1;
            let code = strip_comment(raw);
            let toks = tokens(code);
            let Some(&(col0, head)) = toks.first() else {
                continue;
            };
            let err = |col: usize, msg: String| SongError {
                line: line_no,
                col,
                msg,
            };
            let num = |i: usize, what: &str| -> Result<f32, SongError> {
                let (c, t) = toks
                    .get(i)
                    .copied()
                    .ok_or_else(|| err(col0, format!("{what} is missing")))?;
                t.parse::<f32>()
                    .ok()
                    .filter(|v| v.is_finite())
                    .ok_or_else(|| err(c, format!("{what} must be a number, found `{t}`")))
            };
            // a pattern line: `track: steps...`
            if let Some(track_name) = head.strip_suffix(':') {
                let p =
                    current.ok_or_else(|| err(col0, "a track line outside a pattern".into()))?;
                let t = *track_ix
                    .get(track_name)
                    .ok_or_else(|| err(col0, format!("unknown track `{track_name}`")))?;
                let steps = song.patterns[p].steps;
                let mut step = 0u32;
                let mut last_key: Option<u8> = None;
                // the note being held: index into the pattern's notes
                let mut holding: Option<usize> = None;
                for &(c, tok) in &toks[1..] {
                    if tok == "|" {
                        continue;
                    }
                    if step >= steps {
                        return Err(err(c, format!("more than {steps} steps")));
                    }
                    match tok {
                        "." => holding = None,
                        "-" => match holding {
                            Some(n) => song.patterns[p].notes[n].len += 1,
                            None => return Err(err(c, "`-` holds nothing".into())),
                        },
                        _ => {
                            let (name, vel) = match tok.split_once(':') {
                                Some((n, v)) => {
                                    let v: u8 =
                                        v.parse().ok().filter(|v| (1..=9).contains(v)).ok_or_else(
                                            || err(c, format!("velocity is 1-9, found `{v}`")),
                                        )?;
                                    (n, f32::from(v) / 9.0)
                                }
                                None => (tok, 1.0),
                            };
                            let key = if name == "x" {
                                last_key.unwrap_or(60)
                            } else {
                                parse_note(name)
                                    .ok_or_else(|| err(c, format!("not a note: `{name}`")))?
                            };
                            last_key = Some(key);
                            song.patterns[p].notes.push(Note {
                                track: t,
                                step,
                                len: 1,
                                key,
                                velocity: vel,
                            });
                            holding = Some(song.patterns[p].notes.len() - 1);
                        }
                    }
                    step += 1;
                }
                continue;
            }
            match head {
                "tempo" => {
                    song.tempo = num(1, "tempo")?;
                    if !(10.0..=999.0).contains(&song.tempo) {
                        return Err(err(toks[1].0, "tempo is 10-999 bpm".into()));
                    }
                }
                "meter" => {
                    let b = num(1, "beats per bar")?;
                    let s = num(2, "steps per beat")?;
                    if !(1.0..=32.0).contains(&b)
                        || b.fract() != 0.0
                        || !(1.0..=16.0).contains(&s)
                        || s.fract() != 0.0
                    {
                        return Err(err(toks[1].0, "meter is `BEATS STEPS` (1-32, 1-16)".into()));
                    }
                    song.beats_per_bar = b as u32;
                    song.steps_per_beat = s as u32;
                }
                "instrument" | "drum" => {
                    let &(nc, name) = toks
                        .get(1)
                        .ok_or_else(|| err(col0, format!("{head} needs a name")))?;
                    if inst_ix.contains_key(name) {
                        return Err(err(nc, format!("instrument `{name}` defined twice")));
                    }
                    let inst = if head == "drum" {
                        // the rest of the line is a recipe
                        let rest_col = toks.get(2).map_or(code.len() + 1, |t| t.0);
                        let rest = &code[(rest_col - 1).min(code.len())..];
                        let sfx = Sfx::parse(rest).map_err(|e| err(rest_col - 1 + e.col, e.msg))?;
                        Instrument::Drum(sfx)
                    } else {
                        Instrument::Synth(Self::patch(&toks[2..], &err, col0)?)
                    };
                    inst_ix.insert(name.to_string(), song.instruments.len());
                    song.instruments.push((name.to_string(), inst));
                }
                "track" => {
                    let &(nc, name) = toks
                        .get(1)
                        .ok_or_else(|| err(col0, "track needs a name".into()))?;
                    let &(ic, inst) = toks
                        .get(2)
                        .ok_or_else(|| err(col0, "track needs an instrument".into()))?;
                    let instrument = *inst_ix
                        .get(inst)
                        .ok_or_else(|| err(ic, format!("unknown instrument `{inst}`")))?;
                    if track_ix.contains_key(name) {
                        return Err(err(nc, format!("track `{name}` defined twice")));
                    }
                    let mut track = Track {
                        name: name.to_string(),
                        instrument,
                        layer: 0,
                        volume: 1.0,
                        pan: 0.0,
                    };
                    for &(c, kv) in &toks[3..] {
                        let (k, v) = kv
                            .split_once('=')
                            .ok_or_else(|| err(c, format!("expected key=value, found `{kv}`")))?;
                        let val: f32 = v
                            .parse()
                            .ok()
                            .filter(|x: &f32| x.is_finite())
                            .ok_or_else(|| err(c, format!("`{k}` needs a number")))?;
                        match k {
                            "layer" if (0.0..=3.0).contains(&val) && val.fract() == 0.0 => {
                                track.layer = val as u8
                            }
                            "layer" => return Err(err(c, "layer is 0-3".into())),
                            "volume" => track.volume = val.max(0.0),
                            "pan" => track.pan = val.clamp(-1.0, 1.0),
                            _ => return Err(err(c, format!("unknown track setting `{k}`"))),
                        }
                    }
                    track_ix.insert(name.to_string(), song.tracks.len());
                    song.tracks.push(track);
                }
                "pattern" => {
                    let &(nc, name) = toks
                        .get(1)
                        .ok_or_else(|| err(col0, "pattern needs a name".into()))?;
                    let steps = num(2, "pattern length")?;
                    if !(1.0..=1024.0).contains(&steps) || steps.fract() != 0.0 {
                        return Err(err(toks[2].0, "pattern length is 1-1024 steps".into()));
                    }
                    if pattern_ix.contains_key(name) {
                        return Err(err(nc, format!("pattern `{name}` defined twice")));
                    }
                    pattern_ix.insert(name.to_string(), song.patterns.len());
                    current = Some(song.patterns.len());
                    song.patterns.push(Pattern {
                        name: name.to_string(),
                        steps: steps as u32,
                        notes: Vec::new(),
                    });
                }
                "order" => {
                    order_at = Some((line_no, col0));
                    for &(c, name) in &toks[1..] {
                        let p = *pattern_ix
                            .get(name)
                            .ok_or_else(|| err(c, format!("unknown pattern `{name}`")))?;
                        song.order.push(p);
                    }
                }
                "loop" => {
                    let v = num(1, "loop position")?;
                    if v < 0.0 || v.fract() != 0.0 {
                        return Err(err(
                            toks[1].0,
                            "loop is an order position (0, 1, ...)".into(),
                        ));
                    }
                    loop_at = Some((line_no, toks[1].0, v as usize));
                }
                other => return Err(err(col0, format!("unknown statement `{other}`"))),
            }
        }
        if song.order.is_empty() {
            let (line, col) = order_at.unwrap_or((text.lines().count().max(1), 1));
            return Err(SongError {
                line,
                col,
                msg: "the song has no `order`".into(),
            });
        }
        if let Some((line, col, at)) = loop_at {
            if at >= song.order.len() {
                return Err(SongError {
                    line,
                    col,
                    msg: format!(
                        "loop {at} is past the order's {} patterns",
                        song.order.len()
                    ),
                });
            }
            song.loop_to = Some(at);
        }
        for p in &mut song.patterns {
            p.notes.sort_by_key(|n| n.step);
        }
        Ok(song)
    }

    fn patch(
        toks: &[(usize, &str)],
        err: &dyn Fn(usize, String) -> SongError,
        col0: usize,
    ) -> Result<Patch, SongError> {
        let mut p = Patch::default();
        let mut rest = toks;
        if let Some(&(c, w)) = toks.first()
            && !w.contains('=')
        {
            p.wave = Wave::from_name(w).ok_or_else(|| err(c, format!("unknown wave `{w}`")))?;
            rest = &toks[1..];
        }
        let mut filter_set = false;
        for &(c, kv) in rest {
            let (k, v) = kv
                .split_once('=')
                .ok_or_else(|| err(c, format!("expected key=value, found `{kv}`")))?;
            if k == "filter" {
                p.filter = FilterKind::from_name(v)
                    .ok_or_else(|| err(c, format!("unknown filter `{v}`")))?;
                filter_set = true;
                continue;
            }
            let val: f32 = v
                .parse()
                .ok()
                .filter(|x: &f32| x.is_finite())
                .ok_or_else(|| err(c, format!("`{k}` needs a number, found `{v}`")))?;
            match k {
                "duty" => p.duty = val,
                "attack" => p.adsr.attack = val.max(0.0),
                "decay" => p.adsr.decay = val.max(0.0),
                "sustain" => p.adsr.sustain = val.clamp(0.0, 1.0),
                "release" => p.adsr.release = val.max(0.0),
                "cutoff" => {
                    p.cutoff = val;
                    if !filter_set {
                        p.filter = FilterKind::LowPass;
                    }
                }
                "resonance" => p.resonance = val,
                "env_filter" => p.env_filter = val,
                "detune" => p.detune = val,
                "vibrato" => p.vibrato = val,
                "vibrato_rate" => p.vibrato_rate = val,
                "volume" => p.volume = val.max(0.0),
                _ => return Err(err(c, format!("unknown instrument setting `{k}`"))),
            }
        }
        let _ = col0;
        Ok(p)
    }

    /// Steps in a bar.
    pub fn steps_per_bar(&self) -> u32 {
        self.beats_per_bar * self.steps_per_beat
    }

    /// Seconds per step.
    pub fn step_seconds(&self) -> f64 {
        60.0 / (f64::from(self.tempo) * f64::from(self.steps_per_beat))
    }

    /// Prepare for playback at `rate` (renders drums; done on the game thread).
    pub fn compile(&self, rate: u32) -> CompiledSong {
        let sounds = self
            .instruments
            .iter()
            .map(|(name, i)| match i {
                Instrument::Drum(sfx) => Some(sfx.render(rate, 0).named(leak_name(name))),
                Instrument::Synth(_) => None,
            })
            .collect();
        CompiledSong {
            song: self.clone(),
            rate,
            frames_per_step: f64::from(rate) * self.step_seconds(),
            drums: sounds,
        }
    }
}

/// Instrument names live as long as the program (there are few, and sounds need a
/// `&'static str` name).
fn leak_name(name: &str) -> &'static str {
    use std::sync::Mutex;
    static NAMES: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut names = NAMES.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(n) = names.iter().find(|n| **n == name) {
        return n;
    }
    let leaked: &'static str = Box::leak(name.to_string().into_boxed_str());
    names.push(leaked);
    leaked
}

/// A song ready to play at one sample rate.
#[derive(Debug)]
pub struct CompiledSong {
    /// The song.
    pub song: Song,
    /// The rate it was prepared for.
    pub rate: u32,
    /// Frames per step (fractional; note starts are rounded per step, so they never drift).
    pub frames_per_step: f64,
    /// Rendered drum sounds by instrument index.
    pub drums: Vec<Option<Sound>>,
}

impl CompiledSong {
    /// The frame (from the song's start) at which global step `k` begins.
    pub fn step_frame(&self, k: u64) -> u64 {
        (k as f64 * self.frames_per_step).round() as u64
    }

    /// Frequency of `key` for a synth note.
    pub fn freq(key: u8) -> f32 {
        midi_to_hz(f32::from(key))
    }
}

/// A shared, compiled song (what music commands carry).
#[derive(Clone, Debug)]
pub struct SongRef(pub Arc<CompiledSong>);

impl PartialEq for SongRef {
    fn eq(&self, other: &SongRef) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}
