//! The fixed-step combat loop: firing, projectiles, blasts, creatures, pickups and death.

use termarc::prelude::*;
use termarc::render::raycast::{Vec3, WorldData};

use crate::combat::{self, Arsenal, Flash, Projectile, Shot, Shots, Weapon};
use crate::enemies::{self, Deed, Enemies, Enemy, Kind, Mode, Nav};
use crate::items::{self, Pickups};
use crate::player::Player;
use crate::progress::{self, Session};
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
    /// Secrets already scored.
    pub scored_secrets: u32,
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

/// Damage to the player, scaled by difficulty.
fn scaled(w: &World, d: i32) -> i32 {
    w.get_resource::<Session>()
        .map_or(d, |s| s.difficulty.damage(d))
}

/// Count new deaths and finds: kills, score.
fn account(w: &mut World) {
    let mut points = 0;
    let mut kills = 0;
    for e in w.resource_mut::<Enemies>().0.iter_mut() {
        if !e.alive() && !e.counted {
            e.counted = true;
            kills += 1;
            points += progress::kill_points(e.kind);
        }
    }
    let mut t = w.resource_mut::<Tally>();
    t.kills += kills;
    let new_secrets = t.found - t.scored_secrets;
    t.scored_secrets = t.found;
    drop(t);
    points += u64::from(new_secrets) * progress::SECRET_POINTS;
    if points > 0
        && let Some(mut s) = w.get_resource_mut::<Session>()
    {
        s.add(points);
    }
}

/// The arena: when the floor is clear (or the timer runs out), send the next wave, well away
/// from the player, and restock the supplies.
fn arena_waves(w: &mut World, dt: f32, nav: &Nav) {
    let Some(mut s) = w.get_resource::<Session>().map(|s| *s) else {
        return;
    };
    if !s.arena {
        return;
    }
    let alive = w.resource::<Enemies>().0.iter().any(Enemy::alive);
    s.wave_timer -= dt;
    if alive && s.wave_timer > 0.0 {
        *w.resource_mut::<Session>() = s;
        return;
    }
    s.wave += 1;
    s.wave_timer = 45.0;
    let things = {
        let mut rng = w.resource_mut::<GameRng>();
        progress::wave(s.wave, &mut rng.0)
    };
    let spots: Vec<Point> = {
        let deck = w.resource::<Deck>();
        let mut far: Vec<Point> = (0..deck.level.height)
            .flat_map(|y| (0..deck.level.width).map(move |x| Point::new(x, y)))
            .filter(|p| {
                let d = nav.map.get(*p);
                (8..termarc::grid::dijkstra::UNREACHABLE).contains(&d)
            })
            .collect();
        let mut rng = w.resource_mut::<GameRng>();
        rng.0.shuffle(&mut far);
        far.truncate(things.len());
        far
    };
    let difficulty = s.difficulty;
    {
        let mut es = w.resource_mut::<Enemies>();
        es.0.retain(Enemy::alive);
        for (t, p) in things.iter().zip(&spots) {
            if let Some(k) = Kind::of(*t) {
                let mut e = Enemy::new(k, *p, 0.0);
                e.health = difficulty.health(e.health);
                e.mode = Mode::Hunt;
                es.0.push(e);
            }
        }
    }
    w.resource_mut::<Tally>().total += spots.len() as u32;
    for it in w.resource_mut::<Pickups>().0.iter_mut() {
        it.taken = false;
    }
    *w.resource_mut::<Session>() = s;
    w.resource_mut::<Toast>().show(format!("Wave {}!", s.wave));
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
        crate::audio::emit(w, crate::audio::Noise::Empty);
        let next = a.next();
        if next != a.current {
            a.current = next;
            a.cooldown = 0.25;
            *w.resource_mut::<Arsenal>() = a;
        }
        return;
    }
    a.ammo[slot] -= 1;
    crate::audio::emit(w, crate::audio::Noise::Fire(a.current));
    a.cooldown = a.current.interval();
    a.since_shot = 0.0;
    let o = Vec3::at(p.pos, p.eye);
    let f = p.forward();
    let deck_world = w.resource::<Deck>().world.clone();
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
                        combat::hurt(&mut es.0[i], dmg, rng.next_f32());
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
    *w.resource_mut::<Arsenal>() = a;
}

/// A blast at `at`: hurt everything in reach (walls shelter), open cracked rock.
fn blast(w: &mut World, at: Vec3, nav: &Nav) {
    let deck_world = w.resource::<Deck>().world.clone();
    let player = *w.resource::<Player>();
    let mut self_damage = 0;
    deck_world.read(|d| {
        let mut rng = w.resource_mut::<GameRng>();
        let mut es = w.resource_mut::<Enemies>();
        for e in es.0.iter_mut() {
            let dmg = combat::blast_damage(d, at, e.pos, e.eye());
            if dmg > 0 {
                combat::hurt(e, dmg, rng.0.next_f32());
            }
        }
        self_damage = combat::blast_damage(d, at, player.pos, player.eye) / 2;
        noise(&mut es, nav, 10);
    });
    let cracked = {
        let deck = w.resource::<Deck>();
        combat::cracked_near(&deck, at.xy(), combat::BLAST_RADIUS)
    };
    crate::audio::emit(w, crate::audio::Noise::Blast(at.xy()));
    let opened = combat::shatter(&mut w.resource_mut::<Deck>(), &cracked);
    if opened > 0 {
        crate::audio::emit(w, crate::audio::Noise::Shatter(at.xy()));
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
    let mut heard = Vec::new();
    let mut player_hits = 0;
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
                    match s.kind {
                        Shot::Charge => blasts.push(prev),
                        Shot::Acid => heard.push(crate::audio::Noise::Splat(prev.xy())),
                        Shot::Arc => heard.push(crate::audio::Noise::ArcHit(prev.xy())),
                    }
                    return false;
                }
                if s.friendly {
                    if let Some(i) = es.0.iter().position(|e| body_hit(e, s.pos)) {
                        match s.kind {
                            Shot::Charge => blasts.push(s.pos),
                            Shot::Arc => {
                                heard.push(crate::audio::Noise::ArcHit(s.pos.xy()));
                                let chain = combat::arc_targets(d, &es, i, 3.0, 2);
                                combat::hurt(&mut es.0[i], s.damage, rng.0.next_f32());
                                for j in chain {
                                    combat::hurt(&mut es.0[j], 8, rng.0.next_f32());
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
    for n in heard {
        crate::audio::emit(w, n);
    }
    if player_hits > 0 {
        let d = scaled(w, player_hits);
        w.resource_mut::<Player>().vitals.take(d);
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
                let d = scaled(w, damage);
                w.resource_mut::<Player>().vitals.take(d);
            }
            Deed::Spit { from: at, damage } => {
                crate::audio::emit(w, crate::audio::Noise::Spit(at.xy()));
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
                        crate::audio::emit(
                            w,
                            crate::audio::Noise::Shatter(Vec2::new(
                                cell.x as f32 + 0.5,
                                cell.y as f32 + 0.5,
                            )),
                        );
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
            Deed::Summon(at) => {
                crate::audio::emit(w, crate::audio::Noise::Summon(at));
                summon(w, at);
            }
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
    account(w);
    arena_waves(w, dt, &nav);
    w.insert_resource(nav);
    if w.resource::<Player>().exited {
        let (time, health) = (
            w.resource::<Tally>().time,
            w.resource::<Player>().vitals.health,
        );
        if let Some(mut s) = w.get_resource_mut::<Session>() {
            s.add(progress::clear_bonus(time, health));
        }
        w.resource_mut::<NextState<GameState>>()
            .set(GameState::DeckClear);
    }
    if w.resource::<Player>().vitals.health <= 0 {
        w.resource_mut::<NextState<GameState>>()
            .set(GameState::Dead);
    }
}
