//! Weapons, projectiles, blasts and damage.
//!
//! Shots are traced through the same grid traversal the renderer uses, so you can never hit
//! what you can't see, or miss what's in plain view. Aim is horizontal (classic autoaim):
//! the view's pitch is for looking around, and a shot finds whatever is in its column.

use termarc::prelude::*;
use termarc::render::raycast::{Cell, Vec3, WorldData, blocked, cast};

use crate::enemies::{Enemies, Enemy, Mode};
use crate::level::{Tile, Wall};
use crate::world::{self, Deck};

/// The weapons, in slot order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weapon {
    /// Hitscan rivets.
    Pistol,
    /// A spread of pellets.
    Scattergun,
    /// A fast bolt that arcs to nearby creatures.
    ArcCutter,
    /// Lobs seismic charges that blast creatures and cracked rock.
    Launcher,
}

impl Weapon {
    /// All, in slot order.
    pub const ALL: [Weapon; 4] = [
        Weapon::Pistol,
        Weapon::Scattergun,
        Weapon::ArcCutter,
        Weapon::Launcher,
    ];
    /// Display name.
    pub fn name(self) -> &'static str {
        match self {
            Weapon::Pistol => "RIVET PISTOL",
            Weapon::Scattergun => "SCATTERGUN",
            Weapon::ArcCutter => "ARC CUTTER",
            Weapon::Launcher => "CHARGE LAUNCHER",
        }
    }
    /// Ammo name.
    pub fn ammo_name(self) -> &'static str {
        match self {
            Weapon::Pistol => "RIVETS",
            Weapon::Scattergun => "SHELLS",
            Weapon::ArcCutter => "CELLS",
            Weapon::Launcher => "CHARGES",
        }
    }
    /// Seconds between shots.
    pub fn interval(self) -> f32 {
        match self {
            Weapon::Pistol => 0.3,
            Weapon::Scattergun => 0.85,
            Weapon::ArcCutter => 0.16,
            Weapon::Launcher => 0.9,
        }
    }
    /// How far the noise carries (cells along open paths).
    pub fn noise(self) -> i32 {
        match self {
            Weapon::Pistol => 12,
            Weapon::Scattergun => 15,
            Weapon::ArcCutter => 8,
            Weapon::Launcher => 10,
        }
    }
    /// Most ammo carried.
    pub fn max_ammo(self) -> i32 {
        match self {
            Weapon::Pistol => 200,
            Weapon::Scattergun => 50,
            Weapon::ArcCutter => 300,
            Weapon::Launcher => 30,
        }
    }
}

/// What the player carries (a resource).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arsenal {
    /// Weapons owned, by slot.
    pub owned: [bool; 4],
    /// Ammo, by slot.
    pub ammo: [i32; 4],
    /// The weapon in hand.
    pub current: Weapon,
    /// Seconds until the next shot.
    pub cooldown: f32,
    /// Seconds since the last shot (for the muzzle flash and recoil).
    pub since_shot: f32,
}

impl Default for Arsenal {
    fn default() -> Self {
        Arsenal {
            owned: [true, false, false, false],
            ammo: [50, 0, 0, 0],
            current: Weapon::Pistol,
            cooldown: 0.0,
            since_shot: 9.0,
        }
    }
}

impl Arsenal {
    /// Switch to slot `i` if owned.
    pub fn select(&mut self, i: usize) -> bool {
        if i < 4 && self.owned[i] && self.current != Weapon::ALL[i] {
            self.current = Weapon::ALL[i];
            self.cooldown = self.cooldown.max(0.25);
            return true;
        }
        false
    }
    /// The next owned weapon with ammo after the current one (wrapping).
    pub fn next(&self) -> Weapon {
        let i = self.current as usize;
        (1..=4)
            .map(|k| (i + k) % 4)
            .find(|&j| self.owned[j] && self.ammo[j] > 0)
            .map_or(self.current, |j| Weapon::ALL[j])
    }
    /// Add ammo for slot `i`, capped. Returns what was taken.
    pub fn give_ammo(&mut self, i: usize, n: i32) -> i32 {
        let cap = Weapon::ALL[i].max_ammo();
        let took = (cap - self.ammo[i]).clamp(0, n);
        self.ammo[i] += took;
        took
    }
}

/// Projectile kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shot {
    /// A spitter's (or the Warden's) acid.
    Acid,
    /// An arc bolt.
    Arc,
    /// A seismic charge.
    Charge,
}

/// A projectile in flight.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Projectile {
    /// Kind.
    pub kind: Shot,
    /// Position.
    pub pos: Vec3,
    /// Velocity.
    pub vel: Vec3,
    /// Damage on a direct hit.
    pub damage: i32,
    /// Seconds left.
    pub life: f32,
    /// Fired by the player (hits creatures) or a creature (hits the player).
    pub friendly: bool,
}

/// A blast going off (for the picture and the light).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Flash {
    /// Where.
    pub pos: Vec3,
    /// Seconds since.
    pub age: f32,
    /// Size.
    pub radius: f32,
}

/// Projectiles and blasts (a resource).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shots {
    /// In flight.
    pub flying: Vec<Projectile>,
    /// Recent blasts.
    pub flashes: Vec<Flash>,
}

/// A body a ray or projectile can hit: a vertical cylinder.
fn ray_cylinder(o: Vec2, d: Vec2, c: Vec2, r: f32) -> Option<f32> {
    // |o + d t - c| = r, d not necessarily unit
    let m = o - c;
    let a = d.dot(d);
    if a < 1e-12 {
        return None;
    }
    let b = m.dot(d);
    let cc = m.dot(m) - r * r;
    if cc <= 0.0 {
        return Some(0.0);
    }
    let disc = b * b - a * cc;
    if disc < 0.0 {
        return None;
    }
    let t = (-b - disc.sqrt()) / a;
    (t >= 0.0).then_some(t)
}

/// What a hitscan shot from `o` along heading `dir` (unit, on the map) hits first within
/// `range`: `Some(i)` a creature index, or `None` (a wall, or nothing), and the distance.
pub fn hitscan(
    d: &WorldData,
    es: &[Enemy],
    o: Vec3,
    dir: Vec2,
    range: f32,
) -> (Option<usize>, f32) {
    let wall = cast(d, o, Vec3::new(dir.x, dir.y, 0.0), range).map_or(range, |h| h.t);
    let mut best: (Option<usize>, f32) = (None, wall);
    for (i, e) in es.iter().enumerate() {
        if !e.alive() {
            continue;
        }
        let r = e.kind.stats().radius;
        if let Some(t) = ray_cylinder(o.xy(), dir, e.pos, r)
            && t < best.1
        {
            best = (Some(i), t);
        }
    }
    best
}

/// Damage a creature; it may flinch (`roll` in 0..1 decides) and wakes up.
pub fn hurt(e: &mut Enemy, damage: i32, roll: f32) -> bool {
    if !e.alive() {
        return false;
    }
    e.health -= damage;
    e.hurt = 0.0;
    if e.health <= 0 {
        e.mode = Mode::Dead;
        return true;
    }
    let s = e.kind.stats();
    e.mode = match e.mode {
        Mode::Charge(..) => e.mode,
        _ if roll < s.flinch => Mode::Pain(0.22),
        Mode::Idle => Mode::Hunt,
        m => m,
    };
    false
}

/// The player's health, armour and recovery (part of [`crate::player::Player`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Vitals {
    /// Health (0 = dead).
    pub health: i32,
    /// Armour: absorbs a third of each hit while it lasts.
    pub armour: i32,
    /// Seconds of invulnerability left after a hit.
    pub grace: f32,
    /// Seconds since the last hit (for the red flash).
    pub since_hit: f32,
}

impl Default for Vitals {
    fn default() -> Self {
        Vitals {
            health: 100,
            armour: 0,
            grace: 0.0,
            since_hit: 9.0,
        }
    }
}

/// Seconds of invulnerability after a hit.
pub const GRACE: f32 = 0.35;

impl Vitals {
    /// Take `damage`: armour absorbs a third of it (as far as it lasts), then a short grace
    /// period ignores further hits. Returns the health lost.
    pub fn take(&mut self, damage: i32) -> i32 {
        if self.grace > 0.0 || self.health <= 0 || damage <= 0 {
            return 0;
        }
        let absorbed = (damage / 3).min(self.armour);
        self.armour -= absorbed;
        let lost = (damage - absorbed).min(self.health);
        self.health -= lost;
        self.grace = GRACE;
        self.since_hit = 0.0;
        lost
    }
    /// Advance timers.
    pub fn tick(&mut self, dt: f32) {
        self.grace = (self.grace - dt).max(0.0);
        self.since_hit += dt;
    }
}

/// The cells within `radius` of `at` that are cracked rock.
pub fn cracked_near(deck: &Deck, at: Vec2, radius: f32) -> Vec<Point> {
    let r = radius.ceil() as i32 + 1;
    let c = at.floor_point();
    let mut out = Vec::new();
    for y in c.y - r..=c.y + r {
        for x in c.x - r..=c.x + r {
            let p = Point::new(x, y);
            let centre = Vec2::new(x as f32 + 0.5, y as f32 + 0.5);
            if deck.level.tile(p) == Tile::Wall(Wall::Cracked)
                && (centre - at).length() <= radius + 0.5
            {
                out.push(p);
            }
        }
    }
    out
}

/// Turn cracked rock at `cells` into open floor (the level and the world). Returns how many.
pub fn shatter(deck: &mut Deck, cells: &[Point]) -> usize {
    let mut n = 0;
    for &p in cells {
        if deck.level.tile(p) != Tile::Wall(Wall::Cracked) {
            continue;
        }
        let i = (p.y * deck.level.width + p.x) as usize;
        deck.level.tiles[i] = Tile::Floor {
            height: 0.0,
            ceiling: crate::level::CEILING,
            grate: false,
        };
        n += 1;
    }
    if n > 0 {
        deck.world.edit(|set| {
            for &p in cells {
                let c: Cell = world::cell_for(&deck.level, p, 0.0);
                set(p.x as u32, p.y as u32, c);
            }
        });
    }
    n
}

/// Blast radius of a seismic charge.
pub const BLAST_RADIUS: f32 = 2.4;
/// Damage at a blast's centre.
pub const BLAST_DAMAGE: i32 = 110;

/// Damage from a blast at `at` to a body at `p` (eye `pz`): falls off to 0 at the radius,
/// and walls shelter.
pub fn blast_damage(d: &WorldData, at: Vec3, p: Vec2, pz: f32) -> i32 {
    let dist = (p - at.xy()).length();
    if dist >= BLAST_RADIUS {
        return 0;
    }
    let to = Vec3::at(p, pz.max(at.z));
    if blocked(d, at, to) {
        return 0;
    }
    (BLAST_DAMAGE as f32 * (1.0 - dist / BLAST_RADIUS)).round() as i32
}

/// The creatures near creature `from` that an arc can jump to: alive, within `reach`, in a
/// clear line, nearest first, at most `n`.
pub fn arc_targets(d: &WorldData, es: &Enemies, from: usize, reach: f32, n: usize) -> Vec<usize> {
    let src = es.0[from];
    let mut near: Vec<(f32, usize)> =
        es.0.iter()
            .enumerate()
            .filter(|(i, e)| *i != from && e.alive())
            .map(|(i, e)| ((e.pos - src.pos).length(), i))
            .filter(|(dist, i)| {
                *dist <= reach
                    && !blocked(
                        d,
                        Vec3::at(src.pos, src.eye()),
                        Vec3::at(es.0[*i].pos, es.0[*i].eye()),
                    )
            })
            .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    near.into_iter().take(n).map(|(_, i)| i).collect()
}
