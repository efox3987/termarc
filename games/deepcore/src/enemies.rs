//! The things that came out of the rock, and how they hunt.
//!
//! Each creature idles until it sees the player (within range and its field of view, with a
//! clear line through the world) or hears gunfire (sound spreads along open cells, so a
//! shot is heard around corners but not through shut doors). Then it hunts: it walks
//! downhill on a Dijkstra map from the player's cell (shared by every creature, rebuilt
//! when the player changes cell or the world changes), straight at the player once in sight
//! and close. Attacks wind up, then land if still in reach; damage can make it flinch.

use termarc::grid::DijkstraMap;
use termarc::prelude::*;
use termarc::render::raycast::{Vec3, WorldData, blocked};

use crate::level::Thing;
use crate::world::{self, Deck};

/// Creature kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    /// A fast melee swarmer.
    Crawler,
    /// Spits acid from range.
    Spitter,
    /// Slow and tough; charges, and smashes cracked rock.
    Brute,
    /// The boss.
    Warden,
}

/// Fixed numbers for a kind.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stats {
    /// Starting health.
    pub health: i32,
    /// Walking speed.
    pub speed: f32,
    /// Body radius.
    pub radius: f32,
    /// Body height.
    pub height: f32,
    /// Melee reach (0: no melee).
    pub reach: f32,
    /// Damage per hit (melee or projectile).
    pub damage: i32,
    /// Seconds between attacks.
    pub cooldown: f32,
    /// Wind-up before an attack lands.
    pub windup: f32,
    /// Chance to flinch when hurt.
    pub flinch: f32,
    /// Sprite frames: walk A, walk B, attack, dead.
    pub frames: [u8; 4],
    /// Sprite width and height.
    pub size: (f32, f32),
}

impl Kind {
    /// Its numbers.
    pub fn stats(self) -> Stats {
        use crate::sprites::id;
        match self {
            Kind::Crawler => Stats {
                health: 30,
                speed: 3.6,
                radius: 0.28,
                height: 0.55,
                reach: 0.75,
                damage: 8,
                cooldown: 0.7,
                windup: 0.2,
                flinch: 0.7,
                frames: id::CRAWLER,
                size: (0.9, 0.6),
            },
            Kind::Spitter => Stats {
                health: 55,
                speed: 1.9,
                radius: 0.3,
                height: 1.0,
                reach: 0.0,
                damage: 12,
                cooldown: 1.9,
                windup: 0.45,
                flinch: 0.5,
                frames: id::SPITTER,
                size: (0.9, 1.1),
            },
            Kind::Brute => Stats {
                health: 170,
                speed: 1.5,
                radius: 0.4,
                height: 1.3,
                reach: 0.95,
                damage: 25,
                cooldown: 1.3,
                windup: 0.4,
                flinch: 0.2,
                frames: id::BRUTE,
                size: (1.25, 1.35),
            },
            Kind::Warden => Stats {
                health: 900,
                speed: 1.2,
                radius: 0.6,
                height: 1.8,
                reach: 1.2,
                damage: 18,
                cooldown: 1.1,
                windup: 0.5,
                flinch: 0.05,
                frames: id::WARDEN,
                size: (1.8, 1.9),
            },
        }
    }

    /// The kind a map thing spawns, if it's a creature.
    pub fn of(t: Thing) -> Option<Kind> {
        match t {
            Thing::Crawler => Some(Kind::Crawler),
            Thing::Spitter => Some(Kind::Spitter),
            Thing::Brute => Some(Kind::Brute),
            Thing::Warden => Some(Kind::Warden),
            _ => None,
        }
    }
}

/// What a creature is doing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    /// Unaware.
    Idle,
    /// Chasing the player.
    Hunt,
    /// Winding up an attack (seconds left).
    Attack(f32),
    /// Flinching (seconds left).
    Pain(f32),
    /// A brute's charge (seconds left, direction).
    Charge(f32, Vec2),
    /// Dead.
    Dead,
}

/// A creature.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Enemy {
    /// Kind.
    pub kind: Kind,
    /// Position.
    pub pos: Vec2,
    /// Feet height.
    pub z: f32,
    /// Facing (radians).
    pub yaw: f32,
    /// Health.
    pub health: i32,
    /// What it's doing.
    pub mode: Mode,
    /// Seconds until it may attack again.
    pub cooldown: f32,
    /// Walk animation phase.
    pub anim: f32,
    /// Seconds since it was hurt (for a flash).
    pub hurt: f32,
    /// The Warden: its phase (0, 1, 2).
    pub phase: u8,
    /// Its death has been counted (kills, score).
    pub counted: bool,
}

impl Enemy {
    /// A new, idle creature at the centre of `cell`, facing `yaw`.
    pub fn new(kind: Kind, cell: Point, yaw: f32) -> Enemy {
        Enemy {
            kind,
            pos: Vec2::new(cell.x as f32 + 0.5, cell.y as f32 + 0.5),
            z: 0.0,
            yaw,
            health: kind.stats().health,
            mode: Mode::Idle,
            cooldown: 0.0,
            anim: 0.0,
            hurt: 9.0,
            phase: 0,
            counted: false,
        }
    }

    /// Alive.
    pub fn alive(&self) -> bool {
        self.mode != Mode::Dead
    }

    /// Eye height (for sight lines).
    pub fn eye(&self) -> f32 {
        self.z + self.kind.stats().height * 0.8
    }

    /// The sprite to show.
    pub fn frame(&self) -> u8 {
        let f = self.kind.stats().frames;
        match self.mode {
            Mode::Dead => f[3],
            Mode::Attack(_) | Mode::Charge(..) => f[2],
            _ if (self.anim as i32) % 2 == 0 => f[0],
            _ => f[1],
        }
    }
}

/// The creatures of the deck (a resource).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Enemies(pub Vec<Enemy>);

impl Enemies {
    /// The creatures a level places, facing the start.
    pub fn of(level: &crate::level::Level) -> Enemies {
        Enemies(
            level
                .things
                .iter()
                .filter_map(|&(t, p)| {
                    let k = Kind::of(t)?;
                    let to = Vec2::new((level.start.x - p.x) as f32, (level.start.y - p.y) as f32);
                    Some(Enemy::new(k, p, to.y.atan2(to.x)))
                })
                .collect(),
        )
    }
}

/// Whether a creature may path through a cell: open space at walking height, or a plain
/// door (they push them open); never a keycard door.
pub fn passable(deck: &Deck, d: &WorldData, p: Point) -> bool {
    if let Some(key) = deck.level.door_at(p) {
        return key.is_none();
    }
    !world::blocks(d.get(p.x, p.y), d.get(p.x, p.y).map_or(0.0, |c| c.floor))
}

/// Shared navigation toward the player (a resource).
#[derive(Clone, Debug, PartialEq)]
pub struct Nav {
    /// Distances from the player's cell.
    pub map: DijkstraMap,
    /// The cell it was built from.
    pub from: Point,
    /// The world version it was built for.
    pub version: u64,
}

impl Nav {
    /// Build (or reuse) the map for the player at `cell`.
    pub fn update(nav: Option<Nav>, deck: &Deck, cell: Point) -> Nav {
        let version = deck.world.version();
        if let Some(n) = nav
            && n.from == cell
            && n.version == version
        {
            return n;
        }
        let map = deck.world.read(|d| {
            DijkstraMap::new(
                deck.level.width,
                deck.level.height,
                &[cell],
                |p| passable(deck, d, p),
                false,
            )
        });
        Nav {
            map,
            from: cell,
            version,
        }
    }
}

/// Range a creature can see across.
pub const SIGHT: f32 = 22.0;
/// Half its field of view (radians).
pub const FIELD: f32 = 1.1;

/// Whether `e` can see a point at `target` (eye height `tz`) through the world.
pub fn sees(d: &WorldData, e: &Enemy, target: Vec2, tz: f32, need_facing: bool) -> bool {
    let to = target - e.pos;
    let dist = to.length();
    if dist > SIGHT {
        return false;
    }
    if need_facing && dist > 1.5 {
        let f = Vec2::new(e.yaw.cos(), e.yaw.sin());
        if to.dot(f) < dist * FIELD.cos() {
            return false;
        }
    }
    !blocked(d, Vec3::at(e.pos, e.eye()), Vec3::at(target, tz))
}

fn turn_toward(yaw: f32, target: f32, rate: f32) -> f32 {
    let mut d = (target - yaw).rem_euclid(std::f32::consts::TAU);
    if d > std::f32::consts::PI {
        d -= std::f32::consts::TAU;
    }
    yaw + d.clamp(-rate, rate)
}

/// What a creature did this step that the rest of the game must act on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Deed {
    /// Melee damage to the player.
    Strike(i32),
    /// Spit a projectile from `from` toward the player.
    Spit {
        /// Launch point.
        from: Vec3,
        /// Damage.
        damage: i32,
    },
    /// Bumped a cell while moving (doors open; charging brutes smash cracked rock).
    Bump(Point, bool),
    /// The Warden calls crawlers.
    Summon(Vec2),
}

/// Advance one creature by `dt`. `player` is the player's position, eye height and whether
/// they're alive.
pub fn think(
    e: &mut Enemy,
    deck: &Deck,
    d: &WorldData,
    nav: &Nav,
    player: (Vec2, f32),
    dt: f32,
) -> Vec<Deed> {
    let mut deeds = Vec::new();
    let s = e.kind.stats();
    e.hurt += dt;
    e.cooldown = (e.cooldown - dt).max(0.0);
    let (ppos, peye) = player;
    let to = ppos - e.pos;
    let dist = to.length();
    match e.mode {
        Mode::Dead => return deeds,
        Mode::Idle => {
            if sees(d, e, ppos, peye, true) {
                e.mode = Mode::Hunt;
            }
            return deeds;
        }
        Mode::Pain(t) => {
            e.mode = if t - dt <= 0.0 {
                Mode::Hunt
            } else {
                Mode::Pain(t - dt)
            };
            return deeds;
        }
        Mode::Attack(t) => {
            e.yaw = turn_toward(e.yaw, to.y.atan2(to.x), 6.0 * dt);
            if t - dt > 0.0 {
                e.mode = Mode::Attack(t - dt);
                return deeds;
            }
            e.mode = Mode::Hunt;
            e.cooldown = s.cooldown;
            if s.reach > 0.0 && dist <= s.reach + 0.35 {
                deeds.push(Deed::Strike(s.damage));
            } else if matches!(e.kind, Kind::Spitter | Kind::Warden)
                && sees(d, e, ppos, peye, false)
            {
                deeds.push(Deed::Spit {
                    from: Vec3::at(e.pos + to * (s.radius / dist.max(1e-3)), e.eye()),
                    damage: s.damage,
                });
            }
            return deeds;
        }
        Mode::Charge(t, dir) => {
            let before = e.pos;
            let bumped = world::slide(d, &mut e.pos, e.z, s.radius, dir * (5.5 * dt));
            for p in &bumped {
                deeds.push(Deed::Bump(*p, true));
            }
            let stopped = (e.pos - before).length() < 5.5 * dt * 0.3;
            if dist <= s.reach + 0.2 && e.cooldown <= 0.0 {
                deeds.push(Deed::Strike(s.damage + 10));
                e.cooldown = s.cooldown;
                e.mode = Mode::Hunt;
            } else if t - dt <= 0.0 || stopped {
                e.mode = Mode::Hunt;
                e.cooldown = s.cooldown;
            } else {
                e.mode = Mode::Charge(t - dt, dir);
            }
            e.anim += dt * 10.0;
            return deeds;
        }
        Mode::Hunt => {}
    }
    // hunting
    let in_sight = sees(d, e, ppos, peye, false);
    // attack if able
    if e.cooldown <= 0.0 {
        let melee = s.reach > 0.0 && dist <= s.reach;
        let ranged = matches!(e.kind, Kind::Spitter) && in_sight && dist < 14.0;
        let boss_ranged = e.kind == Kind::Warden && in_sight && dist > 2.5 && dist < 16.0;
        if melee || ranged || boss_ranged {
            e.mode = Mode::Attack(s.windup);
            return deeds;
        }
        if e.kind == Kind::Brute && in_sight && (2.0..7.0).contains(&dist) {
            e.mode = Mode::Charge(1.2, to * (1.0 / dist));
            e.yaw = to.y.atan2(to.x);
            return deeds;
        }
    }
    // the Warden calls crawlers as it weakens
    if e.kind == Kind::Warden {
        let phase = if e.health < s.health / 3 {
            2
        } else if e.health < s.health * 2 / 3 {
            1
        } else {
            0
        };
        if phase > e.phase {
            e.phase = phase;
            deeds.push(Deed::Summon(e.pos));
        }
    }
    // spitters keep their distance
    if e.kind == Kind::Spitter && in_sight && dist < 4.0 {
        return deeds;
    }
    // move: straight at the player when close and in sight, else downhill on the map
    let here = e.pos.floor_point();
    let target = if in_sight && dist < 6.0 {
        ppos
    } else if let Some(next) = nav.map.downhill(here, |p| passable(deck, d, p)) {
        Vec2::new(next.x as f32 + 0.5, next.y as f32 + 0.5)
    } else {
        ppos
    };
    let way = target - e.pos;
    let len = way.length();
    if len > 1e-3 {
        let stop = (s.reach * 0.8).max(s.radius + 0.3);
        let step = (s.speed * dt).min(if target == ppos {
            (len - stop).max(0.0)
        } else {
            len
        });
        let bumped = world::slide(d, &mut e.pos, e.z, s.radius, way * (step / len));
        for p in bumped {
            deeds.push(Deed::Bump(p, false));
        }
        e.yaw = turn_toward(e.yaw, way.y.atan2(way.x), 8.0 * dt);
        e.anim += dt * s.speed * 2.5;
    }
    e.z = world::floor_under(d, e.pos, e.z, s.radius);
    deeds
}

/// Push overlapping creatures apart (and out of walls again).
pub fn separate(es: &mut [Enemy], d: &WorldData) {
    let n = es.len();
    for i in 0..n {
        for j in i + 1..n {
            if !es[i].alive() || !es[j].alive() {
                continue;
            }
            let (ri, rj) = (es[i].kind.stats().radius, es[j].kind.stats().radius);
            let dv = es[j].pos - es[i].pos;
            let dist = dv.length();
            let min = ri + rj;
            if dist < min {
                let push = if dist > 1e-4 {
                    dv * ((min - dist) / dist * 0.5)
                } else {
                    // exactly on top of each other: split along x, by index (deterministic)
                    Vec2::new(min * 0.5, 0.0)
                };
                es[i].pos -= push;
                es[j].pos += push;
            }
        }
    }
    for e in es.iter_mut().filter(|e| e.alive()) {
        let r = e.kind.stats().radius;
        world::resolve(d, &mut e.pos, e.z, r);
    }
}
