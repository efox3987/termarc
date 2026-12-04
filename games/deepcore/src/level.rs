//! Deck files: a few `key: value` headers, then `map:` and the map rows.
//!
//! ```text
//! ; comments start with a semicolon
//! name: Intake
//! facing: east
//! ambient: 46 46 56
//! fog: 6 6 10 0.07
//! map:
//! #########
//! #@..L..X#
//! #########
//! ```
//!
//! Map legend (one character per cell):
//!
//! | char | meaning |
//! |---|---|
//! | `#` `%` `=` `\|` `!` | walls: rock, panels, grating, pipes, hazard stripes |
//! | `*` | cracked rock (a wall a seismic charge can open) |
//! | `.` | floor; `,` grated floor; `:` floor under a high ceiling |
//! | `1`–`4` | floor raised by a quarter unit per step |
//! | `D` | door; `R` `B` `Y` keycard doors (red, blue, yellow) |
//! | `L` | floor with a lamp above it; `+` a red emergency strobe |
//! | `@` | start; `X` exit |
//! | lowercase | things: `c` crawler, `s` spitter, `b` brute, `w` the Warden; `h` health, `o` armour, `m` rivets, `g` shells, `e` cells, `q` charges; `r` `u` `y` keycards (red, blue, yellow); `p` scattergun, `z` arc cutter, `x` charge launcher |

use std::fmt;

use termarc::prelude::*;

/// A keycard colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    /// Red.
    Red,
    /// Blue.
    Blue,
    /// Yellow.
    Yellow,
}

impl Key {
    /// All keys.
    pub const ALL: [Key; 3] = [Key::Red, Key::Blue, Key::Yellow];
    /// Its name.
    pub fn name(self) -> &'static str {
        match self {
            Key::Red => "red",
            Key::Blue => "blue",
            Key::Yellow => "yellow",
        }
    }
}

/// Wall materials.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Wall {
    /// Raw rock.
    Rock,
    /// Station panels.
    Panel,
    /// Grating.
    Grate,
    /// Pipes.
    Pipes,
    /// Hazard stripes.
    Hazard,
    /// Cracked rock: blastable.
    Cracked,
}

/// One cell of a deck.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tile {
    /// Solid.
    Wall(Wall),
    /// Open floor.
    Floor {
        /// Floor height.
        height: f32,
        /// Ceiling height.
        ceiling: f32,
        /// Grated floor.
        grate: bool,
    },
}

/// What a lowercase map letter places.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Thing {
    /// Fast melee swarmer.
    Crawler,
    /// Ranged acid spitter.
    Spitter,
    /// Slow, tough charger.
    Brute,
    /// The final boss.
    Warden,
    /// Health.
    Health,
    /// Armour.
    Armour,
    /// Rivets (pistol ammo).
    Rivets,
    /// Shells.
    Shells,
    /// Cells (arc cutter ammo).
    Cells,
    /// Seismic charges.
    Charges,
    /// A keycard.
    Keycard(Key),
    /// The scattergun.
    Scattergun,
    /// The arc cutter.
    ArcCutter,
    /// The charge launcher.
    Launcher,
}

impl Thing {
    fn from_char(c: char) -> Option<Thing> {
        Some(match c {
            'c' => Thing::Crawler,
            's' => Thing::Spitter,
            'b' => Thing::Brute,
            'w' => Thing::Warden,
            'h' => Thing::Health,
            'o' => Thing::Armour,
            'm' => Thing::Rivets,
            'g' => Thing::Shells,
            'e' => Thing::Cells,
            'q' => Thing::Charges,
            'r' => Thing::Keycard(Key::Red),
            'u' => Thing::Keycard(Key::Blue),
            'y' => Thing::Keycard(Key::Yellow),
            'p' => Thing::Scattergun,
            'z' => Thing::ArcCutter,
            'x' => Thing::Launcher,
            _ => return None,
        })
    }
    /// Whether it's an enemy.
    pub fn is_enemy(self) -> bool {
        matches!(
            self,
            Thing::Crawler | Thing::Spitter | Thing::Brute | Thing::Warden
        )
    }
}

/// Ceiling height of ordinary cells.
pub const CEILING: f32 = 1.5;
/// Ceiling height of `:` cells.
pub const HIGH_CEILING: f32 = 3.0;
/// Height of one floor step (`1`–`4`).
pub const STEP: f32 = 0.25;

/// A parsed deck.
#[derive(Clone, Debug, PartialEq)]
pub struct Level {
    /// Its name.
    pub name: String,
    /// Width in cells.
    pub width: i32,
    /// Height in cells.
    pub height: i32,
    /// Cells, row-major.
    pub tiles: Vec<Tile>,
    /// Start cell.
    pub start: Point,
    /// Starting heading (radians).
    pub facing: f32,
    /// Doors and their keys.
    pub doors: Vec<(Point, Option<Key>)>,
    /// Lamps.
    pub lamps: Vec<Point>,
    /// Red emergency strobes.
    pub strobes: Vec<Point>,
    /// Light everywhere.
    pub ambient: Color,
    /// Fog colour and density.
    pub fog: (Color, f32),
    /// Exit cells.
    pub exits: Vec<Point>,
    /// Things to spawn.
    pub things: Vec<(Thing, Point)>,
}

impl Level {
    /// The tile at `p` (outside: rock).
    pub fn tile(&self, p: Point) -> Tile {
        if p.x < 0 || p.y < 0 || p.x >= self.width || p.y >= self.height {
            return Tile::Wall(Wall::Rock);
        }
        self.tiles[(p.y * self.width + p.x) as usize]
    }
    /// Groups of cracked rock (4-connected), each a secret to blast open.
    pub fn secrets(&self) -> Vec<Vec<Point>> {
        let cracked = |p: Point| self.tile(p) == Tile::Wall(Wall::Cracked);
        let mut seen = vec![false; self.tiles.len()];
        let mut groups = Vec::new();
        for y in 0..self.height {
            for x in 0..self.width {
                let p = Point::new(x, y);
                let i = (y * self.width + x) as usize;
                if seen[i] || !cracked(p) {
                    continue;
                }
                let mut group = Vec::new();
                let mut stack = vec![p];
                seen[i] = true;
                while let Some(q) = stack.pop() {
                    group.push(q);
                    for d in [
                        Point::new(1, 0),
                        Point::new(-1, 0),
                        Point::new(0, 1),
                        Point::new(0, -1),
                    ] {
                        let n = q + d;
                        if n.x < 0 || n.y < 0 || n.x >= self.width || n.y >= self.height {
                            continue;
                        }
                        let j = (n.y * self.width + n.x) as usize;
                        if !seen[j] && cracked(n) {
                            seen[j] = true;
                            stack.push(n);
                        }
                    }
                }
                group.sort_by_key(|p| (p.y, p.x));
                groups.push(group);
            }
        }
        groups
    }

    /// The door at `p`, if any.
    pub fn door_at(&self, p: Point) -> Option<Option<Key>> {
        self.doors.iter().find(|(d, _)| *d == p).map(|(_, k)| *k)
    }
}

/// A parse error with its position (1-based).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseError {
    /// Line.
    pub line: usize,
    /// Column.
    pub col: usize,
    /// What's wrong.
    pub message: String,
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.col, self.message)
    }
}

impl std::error::Error for ParseError {}

fn err(line: usize, col: usize, message: impl Into<String>) -> ParseError {
    ParseError {
        line,
        col,
        message: message.into(),
    }
}

/// Parse a deck file.
pub fn parse(src: &str) -> Result<Level, ParseError> {
    let mut name = None;
    let mut facing = 0.0f32;
    let mut ambient = Color::rgb(46, 46, 56);
    let mut fog = (Color::rgb(6, 6, 10), 0.07f32);
    let mut map_at = None;
    let lines: Vec<&str> = src.lines().collect();
    for (i, raw) in lines.iter().enumerate() {
        let line = raw.trim_end();
        if line.trim().is_empty() || line.trim_start().starts_with(';') {
            continue;
        }
        if line.trim() == "map:" {
            map_at = Some(i + 1);
            break;
        }
        let Some((k, v)) = line.split_once(':') else {
            return Err(err(
                i + 1,
                1,
                format!("expected `key: value` or `map:`, found {line:?}"),
            ));
        };
        let v = v.trim();
        match k.trim() {
            "name" => name = Some(v.to_string()),
            "facing" => {
                facing = match v {
                    "east" => 0.0,
                    "south" => std::f32::consts::FRAC_PI_2,
                    "west" => std::f32::consts::PI,
                    "north" => -std::f32::consts::FRAC_PI_2,
                    _ => {
                        return Err(err(
                            i + 1,
                            line.find(v).unwrap_or(0) + 1,
                            format!("facing must be north, south, east or west, not {v:?}"),
                        ));
                    }
                }
            }
            "ambient" | "fog" => {
                let col = line.find(v).unwrap_or(0) + 1;
                let nums: Vec<&str> = v.split_whitespace().collect();
                let want = if k.trim() == "fog" { 4 } else { 3 };
                if nums.len() != want {
                    return Err(err(
                        i + 1,
                        col,
                        format!("{} needs {want} numbers", k.trim()),
                    ));
                }
                let byte = |s: &str| {
                    s.parse::<u8>().map_err(|_| {
                        err(i + 1, col, format!("{s:?} is not a number from 0 to 255"))
                    })
                };
                let c = Color::rgb(byte(nums[0])?, byte(nums[1])?, byte(nums[2])?);
                if want == 4 {
                    let d = nums[3]
                        .parse::<f32>()
                        .ok()
                        .filter(|d| (0.0..=1.0).contains(d))
                        .ok_or_else(|| err(i + 1, col, "fog density must be from 0 to 1"))?;
                    fog = (c, d);
                } else {
                    ambient = c;
                }
            }
            other => return Err(err(i + 1, 1, format!("unknown header {other:?}"))),
        }
    }
    let Some(first) = map_at else {
        return Err(err(lines.len().max(1), 1, "no `map:` section"));
    };
    let rows: Vec<(usize, &str)> = lines[first..]
        .iter()
        .enumerate()
        .map(|(k, l)| (first + k + 1, l.trim_end()))
        .filter(|(_, l)| !l.trim_start().starts_with(';'))
        .collect();
    let rows: Vec<(usize, &str)> = {
        // drop trailing blank lines
        let mut r = rows;
        while r.last().is_some_and(|(_, l)| l.is_empty()) {
            r.pop();
        }
        r
    };
    if rows.is_empty() {
        return Err(err(first, 1, "the map is empty"));
    }
    let height = rows.len() as i32;
    let width = rows
        .iter()
        .map(|(_, l)| l.chars().count())
        .max()
        .unwrap_or(0) as i32;
    let mut level = Level {
        name: name.unwrap_or_else(|| "Unnamed deck".into()),
        width,
        height,
        tiles: vec![Tile::Wall(Wall::Rock); (width * height) as usize],
        start: Point::new(0, 0),
        facing,
        doors: Vec::new(),
        lamps: Vec::new(),
        strobes: Vec::new(),
        ambient,
        fog,
        exits: Vec::new(),
        things: Vec::new(),
    };
    let floor = |height: f32| Tile::Floor {
        height,
        ceiling: CEILING,
        grate: false,
    };
    let mut start = None;
    for (y, (line_no, row)) in rows.iter().enumerate() {
        for (x, ch) in row.chars().enumerate() {
            let p = Point::new(x as i32, y as i32);
            let tile = match ch {
                '#' | ' ' => Tile::Wall(Wall::Rock),
                '%' => Tile::Wall(Wall::Panel),
                '=' => Tile::Wall(Wall::Grate),
                '|' => Tile::Wall(Wall::Pipes),
                '!' => Tile::Wall(Wall::Hazard),
                '*' => Tile::Wall(Wall::Cracked),
                '.' => floor(0.0),
                ',' => Tile::Floor {
                    height: 0.0,
                    ceiling: CEILING,
                    grate: true,
                },
                ':' => Tile::Floor {
                    height: 0.0,
                    ceiling: HIGH_CEILING,
                    grate: false,
                },
                '1'..='4' => {
                    // a raised floor keeps the usual head room above it
                    let h = ch.to_digit(10).unwrap_or(0) as f32 * STEP;
                    Tile::Floor {
                        height: h,
                        ceiling: CEILING + h,
                        grate: false,
                    }
                }
                'D' | 'R' | 'B' | 'Y' => {
                    let key = match ch {
                        'R' => Some(Key::Red),
                        'B' => Some(Key::Blue),
                        'Y' => Some(Key::Yellow),
                        _ => None,
                    };
                    level.doors.push((p, key));
                    floor(0.0)
                }
                'L' => {
                    level.lamps.push(p);
                    floor(0.0)
                }
                '+' => {
                    level.strobes.push(p);
                    floor(0.0)
                }
                'X' => {
                    level.exits.push(p);
                    floor(0.0)
                }
                '@' => {
                    if start.is_some() {
                        return Err(err(*line_no, x + 1, "a second start `@`"));
                    }
                    start = Some(p);
                    floor(0.0)
                }
                c => match Thing::from_char(c) {
                    Some(t) => {
                        level.things.push((t, p));
                        floor(0.0)
                    }
                    None => {
                        return Err(err(*line_no, x + 1, format!("unknown map character {c:?}")));
                    }
                },
            };
            level.tiles[(y as i32 * width + x as i32) as usize] = tile;
        }
    }
    level.start = start.ok_or_else(|| err(first, 1, "the map has no start `@`"))?;
    if level.exits.is_empty() {
        return Err(err(first, 1, "the map has no exit `X`"));
    }
    Ok(level)
}

/// The decks, in order.
pub const DECKS: &[&str] = &[
    include_str!("../levels/deck1.txt"),
    include_str!("../levels/deck2.txt"),
    include_str!("../levels/deck3.txt"),
    include_str!("../levels/deck4.txt"),
    include_str!("../levels/deck5.txt"),
    include_str!("../levels/deck6.txt"),
];

/// Deck `n` (1-based), parsed.
pub fn deck(n: usize) -> Level {
    let src = DECKS[(n.max(1) - 1) % DECKS.len()];
    parse(src).unwrap_or_else(|e| panic!("deck {n}: {e}"))
}
