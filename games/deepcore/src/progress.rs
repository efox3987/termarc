//! A run: difficulty, score, high scores and the arena.

use std::path::{Path, PathBuf};

use termarc::grid::mapgen;
use termarc::prelude::*;

use crate::enemies::Kind;
use crate::level::{self, Level, Thing};

/// How hard the run is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Difficulty {
    /// Fewer creatures, softer hits.
    Easy,
    /// As designed.
    #[default]
    Normal,
    /// Tougher creatures that hit harder.
    Hard,
}

impl Difficulty {
    /// All, in menu order.
    pub const ALL: [Difficulty; 3] = [Difficulty::Easy, Difficulty::Normal, Difficulty::Hard];
    /// Its name.
    pub fn name(self) -> &'static str {
        match self {
            Difficulty::Easy => "easy",
            Difficulty::Normal => "normal",
            Difficulty::Hard => "hard",
        }
    }
    /// The next one (wrapping).
    pub fn next(self) -> Difficulty {
        Difficulty::ALL[(self as usize + 1) % 3]
    }
    /// Damage dealt to the player, scaled.
    pub fn damage(self, d: i32) -> i32 {
        match self {
            Difficulty::Easy => (d * 3 + 2) / 5,
            Difficulty::Normal => d,
            Difficulty::Hard => (d * 7 + 2) / 5,
        }
    }
    /// Creature health, scaled.
    pub fn health(self, h: i32) -> i32 {
        match self {
            Difficulty::Hard => h * 5 / 4,
            _ => h,
        }
    }
    /// Whether the `i`-th creature of a deck appears (easy leaves out every third).
    pub fn spawns(self, i: usize) -> bool {
        !(self == Difficulty::Easy && i % 3 == 2)
    }
    /// Score multiplier (percent).
    pub fn score_percent(self) -> u64 {
        match self {
            Difficulty::Easy => 50,
            Difficulty::Normal => 100,
            Difficulty::Hard => 200,
        }
    }
}

/// Points for a kill.
pub fn kill_points(k: Kind) -> u64 {
    match k {
        Kind::Crawler => 100,
        Kind::Spitter => 200,
        Kind::Brute => 500,
        Kind::Warden => 5_000,
    }
}
/// Points for a secret.
pub const SECRET_POINTS: u64 = 1_000;
/// Points for clearing a deck.
pub const CLEAR_POINTS: u64 = 2_000;
/// Par time for a deck (seconds); each second under it scores [`TIME_POINTS`].
pub const PAR: f32 = 180.0;
/// Points per second under par.
pub const TIME_POINTS: u64 = 10;
/// Points per point of health left at the exit.
pub const HEALTH_POINTS: u64 = 10;

/// The bonus for clearing a deck in `time` seconds with `health` left.
pub fn clear_bonus(time: f32, health: i32) -> u64 {
    CLEAR_POINTS
        + ((PAR - time).max(0.0) as u64) * TIME_POINTS
        + health.max(0) as u64 * HEALTH_POINTS
}

/// The current run (a resource).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Session {
    /// Score.
    pub score: u64,
    /// Difficulty.
    pub difficulty: Difficulty,
    /// Playing the arena instead of the decks.
    pub arena: bool,
    /// Arena: the wave now (1-based; 0 before the first).
    pub wave: u32,
    /// Arena: seconds until the next wave.
    pub wave_timer: f32,
    /// The run was put in the table.
    pub recorded: bool,
    /// Score when the current deck began (a retry goes back to it).
    pub deck_start: u64,
}

impl Session {
    /// Add points, scaled by difficulty.
    pub fn add(&mut self, points: u64) {
        self.score += points * self.difficulty.score_percent() / 100;
    }
}

/// Entries kept in the table.
pub const TABLE_SIZE: usize = 5;

/// A finished run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Final score.
    pub score: u64,
    /// Deck reached (0 for the arena).
    pub deck: u32,
    /// Arena wave reached (0 for decks).
    pub wave: u32,
    /// Difficulty.
    pub difficulty: Difficulty,
    /// Seed.
    pub seed: u64,
}

/// The best runs, best first (a resource). Saved after every change if it has a path.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HighScores {
    /// Where it's kept.
    pub path: Option<PathBuf>,
    /// Best first.
    pub entries: Vec<Entry>,
    /// The position of the run that just ended, if it made the table.
    pub last: Option<usize>,
    /// Why saving failed, if it did.
    pub error: Option<String>,
}

fn parse_line(line: &str) -> Option<Entry> {
    let mut it = line.split_whitespace();
    let e = Entry {
        score: it.next()?.parse().ok()?,
        deck: it.next()?.parse().ok()?,
        wave: it.next()?.parse().ok()?,
        difficulty: match it.next()? {
            "easy" => Difficulty::Easy,
            "normal" => Difficulty::Normal,
            "hard" => Difficulty::Hard,
            _ => return None,
        },
        seed: it.next()?.parse().ok()?,
    };
    it.next().is_none().then_some(e)
}

impl HighScores {
    /// Load the table at `path` (missing: empty; bad lines skipped).
    pub fn load(path: impl Into<PathBuf>) -> HighScores {
        let path = path.into();
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let mut entries: Vec<Entry> = text.lines().filter_map(parse_line).collect();
        entries.sort_by_key(|e| std::cmp::Reverse(e.score));
        entries.truncate(TABLE_SIZE);
        HighScores {
            path: Some(path),
            entries,
            last: None,
            error: None,
        }
    }

    /// `$XDG_DATA_HOME/deepcore/scores`, else `~/.local/share/deepcore/scores`.
    pub fn default_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")))?;
        Some(base.join("deepcore").join("scores"))
    }

    /// Record a run; returns its position if it made the table. Saving errors are kept, not
    /// fatal.
    pub fn record(&mut self, entry: Entry) -> Option<usize> {
        self.last = None;
        if entry.score == 0 {
            return None;
        }
        let at = self
            .entries
            .iter()
            .position(|e| e.score < entry.score)
            .unwrap_or(self.entries.len());
        if at >= TABLE_SIZE {
            return None;
        }
        self.entries.insert(at, entry);
        self.entries.truncate(TABLE_SIZE);
        self.last = Some(at);
        self.error = self.save().err().map(|e| e.to_string());
        Some(at)
    }

    fn save(&self) -> std::io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let text: String = self
            .entries
            .iter()
            .map(|e| {
                format!(
                    "{} {} {} {} {}\n",
                    e.score,
                    e.deck,
                    e.wave,
                    e.difficulty.name(),
                    e.seed
                )
            })
            .collect();
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, path)
    }
}

/// A generated arena: rooms and corridors from `seed`, lamps in every room, no exit in
/// reach (the arena is endless). Returned as deck text, parsed like any deck.
pub fn arena_text(seed: u64) -> String {
    let mut rng = Rng::with_stream(seed, 0xa7e4a);
    let (w, h) = (44, 26);
    let map = mapgen::rooms_and_corridors(w, h, 9, 5, 10, &mut rng);
    let mut rows: Vec<Vec<char>> = (0..h)
        .map(|y| {
            (0..w)
                .map(|x| {
                    if map.is_floor(Point::new(x, y)) {
                        '.'
                    } else {
                        '%'
                    }
                })
                .collect()
        })
        .collect();
    let mut put = |p: Point, c: char| rows[p.y as usize][p.x as usize] = c;
    for (i, r) in map.rooms.iter().enumerate() {
        put(Point::new(r.x + r.w / 2, r.y + r.h / 2), 'L');
        // supplies in every other room
        if i % 2 == 1 {
            put(
                Point::new(r.x + 1, r.y + 1),
                if i % 4 == 1 { 'h' } else { 'm' },
            );
        }
        // the odd raised platform
        if i % 3 == 2 && r.w > 4 && r.h > 3 {
            put(Point::new(r.x + r.w - 2, r.y + r.h - 2), '1');
        }
    }
    put(map.start, '@');
    // an exit sealed in rock (every deck needs one; the arena's can't be reached)
    put(Point::new(0, 0), 'X');
    let mut text =
        String::from("name: The Arena\nfacing: east\nambient: 40 36 50\nfog: 10 6 14 0.06\nmap:\n");
    for r in rows {
        text.extend(r);
        text.push('\n');
    }
    text
}

/// The arena as a level.
pub fn arena(seed: u64) -> Level {
    level::parse(&arena_text(seed)).unwrap_or_else(|e| panic!("arena {seed}: {e}"))
}

/// What a wave sends: `n` creatures, tougher ones as waves go on.
pub fn wave(n: u32, rng: &mut Rng) -> Vec<Thing> {
    let count = 3 + n as usize * 2;
    (0..count)
        .map(|_| {
            let r = rng.range(0, 100);
            if n >= 3 && r < 10 + n as i32 * 2 {
                Thing::Brute
            } else if n >= 2 && r < 45 {
                Thing::Spitter
            } else {
                Thing::Crawler
            }
        })
        .collect()
}
