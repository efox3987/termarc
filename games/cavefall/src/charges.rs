//! Mining charges: fired from the nose, they detonate on rock (or when the fuse runs out),
//! carving the terrain and bringing down whatever loses its support. Blasts are dangerous:
//! miners nearby are killed, and a ship too close is destroyed.

use termarc::physics::layers;
use termarc::prelude::*;

use crate::rescue::{Miner, Rescue, Toast};
use crate::ship::{CrashCause, Ship};
use crate::{Effects, destroy_ship};

/// Charges in a full rack (re-armed on any pad).
pub const MAX_CHARGES: u32 = 6;
/// Launch speed relative to the ship (dots/s).
pub const LAUNCH_SPEED: f32 = 70.0;
/// Seconds before a charge goes off in mid-air.
pub const FUSE: f32 = 2.0;
/// Radius of rock removed by a blast (dots).
pub const BLAST_RADIUS: f32 = 5.0;
/// Push given to bodies near a blast (dots/s at the centre).
pub const BLAST_PUSH: f32 = 40.0;
/// A ship whose centre is within this distance of a blast is destroyed.
pub const SHIP_DANGER: f32 = BLAST_RADIUS + 3.0;
/// Miners within this distance of a blast are killed.
pub const MINER_DANGER: f32 = BLAST_RADIUS * 2.0;
/// Collision layer of charges: they hit terrain only (not the ship, not rubble).
pub const CHARGE_LAYER: u32 = 1 << 4;

/// A live charge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Charge {
    /// Seconds until it goes off by itself.
    pub fuse: f32,
}

/// Collision events not yet checked for charge impacts (a resource).
#[derive(Default)]
pub struct ChargeReader(EventReader<CollisionEvent>);

/// Launch a charge from the ship's nose, if it has one left. Returns the charge.
pub fn fire(w: &mut World) -> Option<Entity> {
    let (ship_e, body) = w
        .query::<(Entity, &RigidBody, &Ship)>()
        .iter()
        .next()
        .map(|(e, b, _)| (e, *b))?;
    {
        let mut ship = w.get_mut::<Ship>(ship_e)?;
        if ship.charges == 0 {
            return None;
        }
        ship.charges -= 1;
    }
    let dir = body.dir_to_world(Vec2::new(0.0, -1.0));
    Some(spawn_charge(
        w,
        body.to_world(Vec2::new(0.0, -6.5)),
        body.vel + dir * LAUNCH_SPEED,
    ))
}

/// Put a charge in the world (also used by tests).
pub fn spawn_charge(w: &mut World, pos: Vec2, vel: Vec2) -> Entity {
    let trail = {
        let fx = w.resource::<Effects>();
        fx.trail.clone()
    };
    let mut emitter = Emitter::new(trail, 40.0);
    emitter.pos = pos;
    emitter.vel = vel;
    w.spawn((
        Charge { fuse: FUSE },
        RigidBody::dynamic(0.2, inertia::disc(0.2, 0.6))
            .at(pos)
            .with_velocity(vel)
            .with_gravity_scale(0.5),
        Collider::circle(0.6).with_layers(CHARGE_LAYER, layers::TERRAIN),
        emitter,
    ))
}

/// `FixedUpdate`, after physics: charges that hit rock or ran out of fuse go off.
pub fn update(w: &mut World) {
    let dt = w.resource::<Time>().fixed_delta.as_secs_f32();
    let hits: Vec<Entity> = {
        let mut r = w.resource_mut::<ChargeReader>();
        r.0.read(&w.resource::<Events<CollisionEvent>>())
            .flat_map(|e| [Some(e.a), e.b])
            .flatten()
            .collect()
    };
    let mut boom = Vec::new();
    for (e, c, b, em) in w
        .query::<(Entity, &mut Charge, &RigidBody, &mut Emitter)>()
        .iter()
    {
        c.fuse -= dt;
        em.pos = b.pos;
        em.vel = b.vel;
        if c.fuse <= 0.0 || hits.contains(&e) {
            boom.push((e, b.pos));
        }
    }
    for (e, at) in boom {
        w.despawn(e);
        detonate(w, at);
    }
}

/// A blast at `at`: carve rock, drop what's unsupported, push bodies, and hurt anything close.
/// A blast that reaches a plug of cracked rock shatters the whole plug to dust.
pub fn detonate(w: &mut World, at: Vec2) {
    crate::lighting::flash(w, at);
    let carved = blast(w, at, BLAST_RADIUS, BLAST_PUSH).carved;
    let fx = w.resource::<Effects>().clone();
    {
        let mut p = w.resource_mut::<Particles>();
        p.burst(&fx.fire, 50, at, Vec2::ZERO);
        for tile in &carved {
            p.burst(
                &fx.debris,
                2,
                Vec2::from(*tile) + Vec2::new(0.5, 0.5),
                Vec2::ZERO,
            );
        }
    }
    shatter_plugs(w, at);
    // miners caught in the blast
    let level = w.resource::<crate::level::Level>().clone();
    let doomed: Vec<Entity> = w
        .query::<(Entity, &Miner)>()
        .iter()
        .filter(|(_, m)| miner_pos(&level, m).distance(at) < MINER_DANGER)
        .map(|(e, _)| e)
        .collect();
    lose_miners(w, &doomed, "killed in the blast");
    // the ship, if it fired too close
    let ship = w
        .query::<(Entity, &RigidBody, &Ship)>()
        .iter()
        .next()
        .map(|(e, b, _)| (e, b.pos));
    if let Some((e, pos)) = ship
        && pos.distance(at) < SHIP_DANGER
    {
        destroy_ship(w, e, CrashCause::OwnBlast, 0.0);
    }
}

/// Shatter every plug the blast at `at` reached: all its rock turns to dust at once (no rubble
/// from the plug itself, so it can't fall and seal another tunnel), and it stops being a plug.
fn shatter_plugs(w: &mut World, at: Vec2) {
    let hit: Vec<crate::level::Plug> = {
        let mut level = w.resource_mut::<crate::level::Level>();
        let (hit, kept) = level
            .plugs
            .iter()
            .partition(|p| p.center.distance(at) <= p.radius + BLAST_RADIUS);
        level.plugs = kept;
        hit
    };
    if hit.is_empty() {
        return;
    }
    let fx = w.resource::<Effects>().clone();
    for plug in hit {
        // no push: the charge's own blast already shoved things; this is the rock crumbling
        let carved = blast(w, plug.center, plug.radius, 0.0).carved;
        let mut p = w.resource_mut::<Particles>();
        for tile in carved.iter().step_by(3) {
            p.burst(
                &fx.debris,
                1,
                Vec2::from(*tile) + Vec2::new(0.5, 0.5),
                Vec2::ZERO,
            );
        }
    }
    w.resource_mut::<Toast>().show("the cracked rock shatters!");
}

/// Where a miner's body is (dots).
pub fn miner_pos(level: &crate::level::Level, m: &Miner) -> Vec2 {
    Vec2::new(m.x, level.pads[m.pad].top as f32 - 2.0)
}

fn lose_miners(w: &mut World, miners: &[Entity], how: &str) {
    if miners.is_empty() {
        return;
    }
    for e in miners {
        w.despawn(*e);
    }
    w.resource_mut::<Rescue>().lost += miners.len() as u32;
    let text = if miners.len() == 1 {
        format!("a miner was {how}!")
    } else {
        format!("{} miners were {how}!", miners.len())
    };
    w.resource_mut::<Toast>().show(text);
}

/// `FixedUpdate`, after the rubble settles: miners hit by falling rock, or buried by it, die.
pub fn crush_miners(w: &mut World) {
    let level = w.resource::<crate::level::Level>().clone();
    let rubble: Vec<(Vec2, f32, f32)> = w
        .query::<(&RigidBody, &Collider, &Rubble)>()
        .iter()
        .filter_map(|(b, c, _)| Some((b.pos, c.circles.first()?.radius, b.vel.length())))
        .collect();
    let doomed: Vec<Entity> = {
        let t = w.resource::<Terrain>();
        w.query::<(Entity, &Miner)>()
            .iter()
            .filter(|(_, m)| {
                let p = miner_pos(&level, m);
                let hit = rubble
                    .iter()
                    .any(|(c, r, speed)| *speed > 3.0 && c.distance(p) < r + 1.5);
                hit || t.is_solid_at(p)
            })
            .map(|(e, _)| e)
            .collect()
    };
    lose_miners(w, &doomed, "crushed by falling rock");
}
