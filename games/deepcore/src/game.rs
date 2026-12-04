//! The fixed-step combat loop: firing, projectiles, blasts, creatures, pickups and death.

use termarc::prelude::*;
use termarc::render::raycast::{Vec3, WorldData};

use crate::combat::{self, Arsenal, Flash, Projectile, Shot, Shots, Weapon};
use crate::enemies::{self, Deed, Enemies, Enemy, Kind, Mode, Nav};
use crate::items::{self, Pickups};
use crate::player::Player;
use crate::world::{self, Deck, Doors};
use crate::{Controls, GameState, Toast};

/// Seeded randomness for gameplay (a resource).
pub struct GameRng(pub Rng);

/// Running totals for the deck (a resource).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tally {
    /// Creatures killed.
    pub kills: u32,
    /// Creatures placed (including summoned ones).
    pub total: u32,
    /// Cracked walls opened.
    pub breaches: u32,
    /// Secrets on the deck.
    pub secrets: u32,
    /// Secrets found.
    pub found: u32,
    /// Seconds spent on the deck.
    pub time: f32,
}

/// The deck's secrets: groups of cracked rock, and whether each is found (a resource).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Secrets {
    /// Groups of cells.
    pub groups: Vec<Vec<Point>>,
    /// Found yet.
    pub found: Vec<bool>,
}

impl Secrets {
    /// Mark groups touched by `opened` as found; returns how many are new.
    pub fn open(&mut self, opened: &[Point]) -> u32 {
        let mut n = 0;
        for (g, f) in self.groups.iter().zip(self.found.iter_mut()) {
            if !*f && g.iter().any(|c| opened.contains(c)) {
                *f = true;
                n += 1;
            }
        }
        n
    }
}

/// Gravity on charges.
const GRAVITY: f32 = 9.8;
/// Projectile radius for collisions.
const SHOT_R: f32 = 0.12;

fn solid_at(d: &WorldData, p: Vec3) -> bool {
    match d.get(p.x.floor() as i32, p.y.floor() as i32) {
        None => true,
        Some(c) => p.z < c.floor || p.z > c.top(),
    }
}

fn body_hit(e: &Enemy, p: Vec3) -> bool {
    let s = e.kind.stats();
    e.alive()
        && (e.pos - p.xy()).length() < s.radius + SHOT_R
        && p.z >= e.z - SHOT_R
        && p.z <= e.z + s.height + SHOT_R
}

/// Wake idle creatures within `range` cells (along open paths) of the player.
fn noise(es: &mut Enemies, nav: &Nav, range: i32) {
    for e in es.0.iter_mut() {
        if e.mode == Mode::Idle && nav.map.get(e.pos.floor_point()) <= range {
            e.mode = Mode::Hunt;
        }
    }
}

/// Fire the weapon in hand, if it's ready and loaded.
fn fire(w: &mut World, nav: &Nav) {
    let p = *w.resource::<Player>();
    let mut a = *w.resource::<Arsenal>();
    let slot = a.current as usize;
    if a.cooldown > 0.0 {
        return;
    }
    if a.ammo[slot] <= 0 {
        let next = a.next();
        if next != a.current {
            a.current = next;
            a.cooldown = 0.25;
            *w.resource_mut::<Arsenal>() = a;
        }
        return;
    }
    a.ammo[slot] -= 1;
    a.cooldown = a.current.interval();
    a.since_shot = 0.0;
    let o = Vec3::at(p.pos, p.eye);
    let f = p.forward();
    let deck_world = w.resource::<Deck>().world.clone();
    let mut kills = 0;
    {
        let mut rng = w.resource_mut::<GameRng>();
        let mut es = w.resource_mut::<Enemies>();
        let mut shots = w.resource_mut::<Shots>();
        let rng = &mut rng.0;
        deck_world.read(|d| match a.current {
            Weapon::Pistol | Weapon::Scattergun => {
                let (pellets, spread, damage) = if a.current == Weapon::Pistol {
                    (1, 0.0, 12)
                } else {
                    (7, 0.035, 7)
                };
                for k in 0..pellets {
                    let jitter = (rng.next_f32() - 0.5) * 0.02;
                    let ang = p.yaw + (k as f32 - (pellets - 1) as f32 / 2.0) * spread + jitter;
                    let dir = Vec2::new(ang.cos(), ang.sin());
                    if let (Some(i), _) = combat::hitscan(d, &es.0, o, dir, 40.0) {
                        let dmg = damage + rng.range(0, 4);
                        if combat::hurt(&mut es.0[i], dmg, rng.next_f32()) {
                            kills += 1;
                        }
                    }
                }
            }
            Weapon::ArcCutter => shots.flying.push(Projectile {
                kind: Shot::Arc,
                pos: o + Vec3::new(f.x, f.y, -0.08) * 0.3,
                vel: Vec3::new(f.x, f.y, 0.0) * 16.0,
                damage: 14,
                life: 2.0,
                friendly: true,
            }),
            Weapon::Launcher => shots.flying.push(Projectile {
                kind: Shot::Charge,
                pos: o + Vec3::new(f.x, f.y, -0.1) * 0.3,
                vel: Vec3::new(f.x * 9.0, f.y * 9.0, 2.4),
                damage: 30,
                life: 1.6,
                friendly: true,
            }),
        });
        noise(&mut es, nav, a.current.noise());
    }
    w.resource_mut::<crate::game::Tally>().kills += kills;
    *w.resource_mut::<Arsenal>() = a;
}

/// A blast at `at`: hurt everything in reach (walls shelter), open cracked rock.
fn blast(w: &mut World, at: Vec3, nav: &Nav) {
    let deck_world = w.resource::<Deck>().world.clone();
    let player = *w.resource::<Player>();
    let mut kills = 0;
    let mut self_damage = 0;
    deck_world.read(|d| {
        let mut rng = w.resource_mut::<GameRng>();
        let mut es = w.resource_mut::<Enemies>();
        for e in es.0.iter_mut() {
            let dmg = combat::blast_damage(d, at, e.pos, e.eye());
            if dmg > 0 && combat::hurt(e, dmg, rng.0.next_f32()) {
                kills += 1;
            }
        }
        self_damage = combat::blast_damage(d, at, player.pos, player.eye) / 2;
        noise(&mut es, nav, 10);
    });
    let cracked = {
        let deck = w.resource::<Deck>();
        combat::cracked_near(&deck, at.xy(), combat::BLAST_RADIUS)
    };
    let opened = combat::shatter(&mut w.resource_mut::<Deck>(), &cracked);
    if opened > 0 {
        let new = w.resource_mut::<Secrets>().open(&cracked);
        let mut t = w.resource_mut::<Tally>();
        t.breaches += 1;
        t.found += new;
        drop(t);
        w.resource_mut::<Toast>().show(if new > 0 {
            "A secret! The cracked rock gives way."
        } else {
            "The cracked rock gives way!"
        });
    }
    w.resource_mut::<Tally>().kills += kills;
    if self_damage > 0 {
        w.resource_mut::<Player>().vitals.take(self_damage);
    }
    w.resource_mut::<Shots>().flashes.push(Flash {
        pos: at,
        age: 0.0,
        radius: combat::BLAST_RADIUS,
    });
}

/// Move projectiles; resolve hits.
fn fly(w: &mut World, dt: f32, nav: &Nav) {
    let deck_world = w.resource::<Deck>().world.clone();
    let mut flying = std::mem::take(&mut w.resource_mut::<Shots>().flying);
    let mut blasts = Vec::new();
    let mut player_hits = 0;
    let mut kills = 0;
    let player = *w.resource::<Player>();
    deck_world.read(|d| {
        let mut rng = w.resource_mut::<GameRng>();
        let mut es = w.resource_mut::<Enemies>();
        flying.retain_mut(|s| {
            s.life -= dt;
            let speed = s.vel.length();
            let n = ((speed * dt) / 0.1).ceil().max(1.0) as i32;
            let h = dt / n as f32;
            for _ in 0..n {
                let prev = s.pos;
                if s.kind == Shot::Charge {
                    s.vel.z -= GRAVITY * h;
                }
                s.pos = s.pos + s.vel * h;
                if solid_at(d, s.pos) {
                    if s.kind == Shot::Charge {
                        blasts.push(prev);
                    }
                    return false;
                }
                if s.friendly {
                    if let Some(i) = es.0.iter().position(|e| body_hit(e, s.pos)) {
                        match s.kind {
                            Shot::Charge => blasts.push(s.pos),
                            Shot::Arc => {
                                let chain = combat::arc_targets(d, &es, i, 3.0, 2);
                                if combat::hurt(&mut es.0[i], s.damage, rng.0.next_f32()) {
                                    kills += 1;
                                }
                                for j in chain {
                                    if combat::hurt(&mut es.0[j], 8, rng.0.next_f32()) {
                                        kills += 1;
                                    }
                                }
                            }
                            Shot::Acid => {}
                        }
                        return false;
                    }
                } else if (player.pos - s.pos.xy()).length() < world::RADIUS + SHOT_R
                    && s.pos.z >= player.z - SHOT_R
                    && s.pos.z <= player.z + world::HEIGHT + SHOT_R
                {
                    player_hits += s.damage;
                    return false;
                }
            }
            if s.life <= 0.0 {
                if s.kind == Shot::Charge {
                    blasts.push(s.pos);
                }
                return false;
            }
            true
        });
    });
    w.resource_mut::<Shots>().flying = flying;
    w.resource_mut::<Tally>().kills += kills;
    if player_hits > 0 {
        w.resource_mut::<Player>().vitals.take(player_hits);
    }
    for at in blasts {
        blast(w, at, nav);
    }
}

/// Let every creature act, then apply what they did.
fn creatures(w: &mut World, dt: f32, nav: &Nav) {
    let player = *w.resource::<Player>();
    let mut es = std::mem::take(&mut w.resource_mut::<Enemies>().0);
    let mut deeds = Vec::new();
    {
        let deck = w.resource::<Deck>();
        deck.world.read(|d| {
            for e in es.iter_mut() {
                for deed in enemies::think(e, &deck, d, nav, (player.pos, player.eye), dt) {
                    deeds.push(deed);
                }
            }
            enemies::separate(&mut es, d);
        });
    }
    w.resource_mut::<Enemies>().0 = es;
    for deed in deeds {
        match deed {
            Deed::Strike(damage) => {
                w.resource_mut::<Player>().vitals.take(damage);
            }
            Deed::Spit { from: at, damage } => {
                let target = Vec3::at(player.pos, player.eye - 0.15);
                let dir = (target - at).normalize();
                w.resource_mut::<Shots>().flying.push(Projectile {
                    kind: Shot::Acid,
                    pos: at,
                    vel: dir * 7.0,
                    damage,
                    life: 4.0,
                    friendly: false,
                });
            }
            Deed::Bump(cell, smash) => {
                if smash {
                    let opened = combat::shatter(&mut w.resource_mut::<Deck>(), &[cell]);
                    if opened > 0 {
                        let new = w.resource_mut::<Secrets>().open(&[cell]);
                        w.resource_mut::<Tally>().found += new;
                        w.resource_mut::<Toast>()
                            .show("Something smashed through the rock!");
                    }
                }
                let mut doors = w.resource_mut::<Doors>();
                if let Some(d) = doors
                    .0
                    .iter_mut()
                    .find(|d| d.cell == cell && d.key.is_none())
                {
                    d.opening = true;
                    d.hold = world::DOOR_HOLD;
                }
            }
            Deed::Summon(at) => summon(w, at),
        }
    }
}

/// The Warden calls three crawlers from the rock around it.
fn summon(w: &mut World, at: Vec2) {
    let spots: Vec<Point> = {
        let deck = w.resource::<Deck>();
        deck.world.read(|d| {
            let c = at.floor_point();
            let mut v = Vec::new();
            for r in 1..4 {
                for (dx, dy) in [
                    (r, 0),
                    (-r, 0),
                    (0, r),
                    (0, -r),
                    (r, r),
                    (-r, -r),
                    (r, -r),
                    (-r, r),
                ] {
                    let p = Point::new(c.x + dx, c.y + dy);
                    if v.len() < 3
                        && enemies::passable(&deck, d, p)
                        && deck.level.door_at(p).is_none()
                    {
                        v.push(p);
                    }
                }
            }
            v
        })
    };
    let n = spots.len() as u32;
    let mut es = w.resource_mut::<Enemies>();
    for p in spots {
        let mut e = Enemy::new(Kind::Crawler, p, 0.0);
        e.mode = Mode::Hunt;
        es.0.push(e);
    }
    drop(es);
    w.resource_mut::<Tally>().total += n;
    w.resource_mut::<Toast>()
        .show("The Warden calls its brood!");
}

/// Take pickups the player stands on.
fn pick_up(w: &mut World) {
    let mut p = *w.resource::<Player>();
    let mut a = *w.resource::<Arsenal>();
    let mut msgs = Vec::new();
    {
        let mut items = w.resource_mut::<Pickups>();
        for it in items.0.iter_mut().filter(|i| !i.taken) {
            if (it.pos - p.pos).length() < items::REACH
                && let Some(m) = items::apply(it.thing, &mut p.vitals, &mut a, &mut p.keys)
            {
                it.taken = true;
                msgs.push(m);
            }
        }
    }
    *w.resource_mut::<Player>() = p;
    *w.resource_mut::<Arsenal>() = a;
    if let Some(m) = msgs.pop() {
        w.resource_mut::<Toast>().show(m);
    }
}

/// `FixedUpdate` system (after the player moves).
pub fn step(w: &mut World) {
    let dt = w.resource::<Time>().fixed_delta.as_secs_f32();
    let old = w.remove_resource::<Nav>();
    let nav = {
        let deck = w.resource::<Deck>();
        let cell = w.resource::<Player>().pos.floor_point();
        Nav::update(old, &deck, cell)
    };
    {
        let mut a = w.resource_mut::<Arsenal>();
        a.cooldown = (a.cooldown - dt).max(0.0);
        a.since_shot += dt;
    }
    if w.resource::<Controls>().fire {
        fire(w, &nav);
    }
    fly(w, dt, &nav);
    creatures(w, dt, &nav);
    pick_up(w);
    {
        let mut shots = w.resource_mut::<Shots>();
        for f in shots.flashes.iter_mut() {
            f.age += dt;
        }
        shots.flashes.retain(|f| f.age < 0.5);
    }
    w.resource_mut::<Player>().vitals.tick(dt);
    w.resource_mut::<Tally>().time += dt;
    w.insert_resource(nav);
    if w.resource::<Player>().exited {
        w.resource_mut::<NextState<GameState>>()
            .set(GameState::DeckClear);
    }
    if w.resource::<Player>().vitals.health <= 0 {
        w.resource_mut::<NextState<GameState>>()
            .set(GameState::Dead);
    }
}
