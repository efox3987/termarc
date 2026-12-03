//! Progression: caves get harder as you go deeper, each cleared cave is scored, extra ships
//! are earned, and the best runs are kept in a high-score table.

use std::path::{Path, PathBuf};

use termarc::prelude::*;

use crate::Session;
use crate::rescue::Toast;

/// How hard cave `n` is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Difficulty {
    /// Rescue pads in the cave.
    pub rescue_pads: u32,
    /// Miners on each rescue pad: a random count in this range (inclusive).
    pub miners_per_pad: (u32, u32),
    /// At most this many rock plugs (0 = none).
    pub max_plugs: usize,
    /// Fuel burn multiplier.
    pub burn: f32,
}

impl Difficulty {
    /// The difficulty of cave `n` (1-based).
    pub fn for_cave(n: u32) -> Difficulty {
        let n = n.max(1);
        Difficulty {
            rescue_pads: if n <= 2 { 1 } else { 2 },
            miners_per_pad: (if n < 5 { 1 } else { 2 }, (1 + n / 2).min(3)),
            max_plugs: if n == 1 { 0 } else { (n as usize).min(5) },
            burn: (1.0 + 0.1 * (n - 1) as f32).min(1.8),
        }
    }
}

/// Points for landing at base with the cave cleared.
pub const LANDING_POINTS: u64 = 1_000;
/// Points per unit of fuel left on landing.
pub const FUEL_POINTS: u64 = 10;
/// Points per second under par.
pub const TIME_POINTS: u64 = 10;
/// Points per miner when none were lost.
pub const PERFECT_POINTS: u64 = 250;
/// An extra ship every this many points.
pub const EXTRA_SHIP_EVERY: u64 = 10_000;
/// Most ships you can hold.
pub const MAX_LIVES: u32 = 6;
/// Entries kept in the high-score table.
pub const TABLE_SIZE: usize = 5;

/// Par time (seconds) for a cave with `miners` miners.
pub fn par(miners: u32) -> f32 {
    45.0 + 20.0 * miners as f32
}

/// The end-of-cave bonuses.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tally {
    /// For landing at base with the cave cleared.
    pub landing: u64,
    /// For fuel left.
    pub fuel: u64,
    /// For beating par.
    pub time: u64,
    /// For losing nobody.
    pub perfect: u64,
    /// Seconds the cave took.
    pub seconds: f32,
    /// The cave's par time.
    pub par: f32,
}

impl Tally {
    /// Work out the bonuses for a cave cleared in `seconds` with `fuel_left` fuel.
    pub fn new(seconds: f32, fuel_left: f32, miners: u32, lost: u32) -> Tally {
        let par = par(miners);
        Tally {
            landing: LANDING_POINTS,
            fuel: fuel_left.max(0.0) as u64 * FUEL_POINTS,
            time: (par - seconds).max(0.0) as u64 * TIME_POINTS,
            perfect: if lost == 0 {
                u64::from(miners) * PERFECT_POINTS
            } else {
                0
            },
            seconds,
            par,
        }
    }

    /// All the bonuses together.
    pub fn total(&self) -> u64 {
        self.landing + self.fuel + self.time + self.perfect
    }
}

/// Add points, awarding an extra ship each time the score passes a multiple of
/// [`EXTRA_SHIP_EVERY`].
pub fn add_score(w: &mut World, points: u64) {
    let extra = {
        let mut s = w.resource_mut::<Session>();
        let before = s.score / EXTRA_SHIP_EVERY;
        s.score += points;
        let earned = (s.score / EXTRA_SHIP_EVERY - before) as u32;
        let had = s.lives;
        s.lives = (s.lives + earned).min(MAX_LIVES);
        s.lives > had
    };
    if extra {
        w.resource_mut::<Toast>().show("extra ship!");
    }
}

/// `FixedUpdate` while playing: the clock for the time bonus.
pub fn tick_cave_time(w: &mut World) {
    let dt = w.resource::<Time>().fixed_delta.as_secs_f32();
    w.resource_mut::<Session>().cave_time += dt;
}

/// A finished run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry {
    /// Final score.
    pub score: u64,
    /// Deepest cave reached.
    pub cave: u32,
    /// The run's seed (to replay the same caves).
    pub seed: u64,
}

/// The best runs, best first (a resource). With a path, the table is saved there after every
/// change; without one (tests, replays) it lives in memory only.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HighScores {
    /// Where the table is kept.
    pub path: Option<PathBuf>,
    /// Best first, at most [`TABLE_SIZE`].
    pub entries: Vec<Entry>,
    /// Position of the run that just ended, if it made the table.
    pub last: Option<usize>,
    /// Why the table couldn't be saved, if it couldn't.
    pub error: Option<String>,
}

impl HighScores {
    /// Load the table at `path`. A missing file is an empty table; malformed lines are skipped.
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

    /// The default place for the table: `$XDG_DATA_HOME/cavefall/scores`, else
    /// `~/.local/share/cavefall/scores`.
    pub fn default_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| Path::new(&h).join(".local/share")))?;
        Some(base.join("cavefall").join("scores"))
    }

    /// The best score so far (0 if none).
    pub fn best(&self) -> u64 {
        self.entries.first().map_or(0, |e| e.score)
    }

    /// Record a finished run; returns its position if it made the table. A failure to save is
    /// kept in [`HighScores::error`] (and shown), never fatal: losing the table must not crash
    /// the game.
    pub fn record(&mut self, entry: Entry) -> Option<usize> {
        self.last = None;
        if entry.score == 0 {
            return None;
        }
        // ties go below existing entries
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
            .map(|e| format!("{} {} {}\n", e.score, e.cave, e.seed))
            .collect();
        // write then rename, so a crash mid-write can't truncate the table
        let tmp = path.with_extension("tmp");
        std::fs::write(&tmp, text)?;
        std::fs::rename(tmp, path)
    }
}

fn parse_line(line: &str) -> Option<Entry> {
    let mut it = line.split_whitespace();
    let e = Entry {
        score: it.next()?.parse().ok()?,
        cave: it.next()?.parse().ok()?,
        seed: it.next()?.parse().ok()?,
    };
    it.next().is_none().then_some(e)
}

/// End the run: put it in the high-score table.
pub fn record_run(w: &mut World) {
    let entry = Entry {
        score: w.resource::<Session>().score,
        cave: w
            .get_resource::<crate::level::Level>()
            .map_or(1, |l| l.number),
        seed: w.resource::<crate::GameConfig>().seed,
    };
    w.resource_mut::<HighScores>().record(entry);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(score: u64) -> Entry {
        Entry {
            score,
            cave: 1,
            seed: 0,
        }
    }

    #[test]
    fn caves_get_harder() {
        let d: Vec<Difficulty> = (1..=8).map(Difficulty::for_cave).collect();
        assert_eq!(
            d[0].max_plugs, 0,
            "the first cave teaches flying and rescue"
        );
        for w in d.windows(2) {
            assert!(w[1].rescue_pads >= w[0].rescue_pads);
            assert!(w[1].miners_per_pad.1 >= w[0].miners_per_pad.1);
            assert!(w[1].max_plugs >= w[0].max_plugs);
            assert!(w[1].burn >= w[0].burn);
        }
        let deep = Difficulty::for_cave(100);
        assert!(deep.burn <= 1.8 && deep.miners_per_pad.1 <= 3 && deep.max_plugs <= 5);
        assert!(deep.miners_per_pad.0 <= deep.miners_per_pad.1);
    }

    #[test]
    fn tally() {
        let t = Tally::new(50.0, 42.7, 2, 0);
        assert_eq!(t.par, 85.0);
        assert_eq!(
            (t.landing, t.fuel, t.time, t.perfect),
            (1_000, 420, 350, 500)
        );
        assert_eq!(t.total(), 2_270);
        let slow = Tally::new(500.0, 0.0, 2, 1);
        assert_eq!((slow.time, slow.perfect, slow.total()), (0, 0, 1_000));
    }

    #[test]
    fn table_keeps_the_best_five() {
        let mut h = HighScores::default();
        assert_eq!(h.record(e(0)), None, "a zero score isn't a high score");
        for (i, s) in [300, 100, 500, 200, 400].into_iter().enumerate() {
            assert!(h.record(e(s)).is_some(), "entry {i}");
        }
        assert_eq!(h.record(e(50)), None);
        assert_eq!(h.last, None);
        assert_eq!(h.record(e(450)), Some(1));
        assert_eq!(h.last, Some(1));
        let scores: Vec<u64> = h.entries.iter().map(|e| e.score).collect();
        assert_eq!(scores, [500, 450, 400, 300, 200]);
        assert_eq!(h.record(e(500)), Some(1), "ties rank below");
        assert_eq!(h.best(), 500);
    }

    #[test]
    fn table_round_trips_through_a_file_and_survives_junk() {
        let dir = std::env::temp_dir().join(format!("cavefall-scores-{}", std::process::id()));
        let path = dir.join("nested").join("scores");
        let _ = std::fs::remove_dir_all(&dir);
        let mut h = HighScores::load(&path);
        assert!(h.entries.is_empty(), "a missing file is an empty table");
        h.record(Entry {
            score: 1234,
            cave: 3,
            seed: 99,
        });
        h.record(Entry {
            score: 99,
            cave: 1,
            seed: 7,
        });
        let back = HighScores::load(&path);
        assert_eq!(back.entries, h.entries);
        // a hand-edited or damaged file
        std::fs::write(
            &path,
            "garbage\n77 2 5\n1 2\n10 1 1 extra\n-5 1 1\n88 4 6\n",
        )
        .unwrap();
        let scores: Vec<u64> = HighScores::load(&path)
            .entries
            .iter()
            .map(|e| e.score)
            .collect();
        assert_eq!(scores, [88, 77]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
