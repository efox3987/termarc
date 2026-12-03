//! Stranded miners: they wait on rescue pads, walk to a ship that lands there, ride along,
//! and are dropped off at the base (the target pad).

use termarc::prelude::*;

use crate::level::Level;
use crate::ship::Ship;

/// Seats in the ship.
pub const CAPACITY: u32 = 3;
/// Walking speed (dots/s).
pub const WALK_SPEED: f32 = 8.0;
/// Each passenger makes the engine and rotation this much weaker (the ship is heavier).
pub const PASSENGER_MASS: f32 = 0.2;
/// Points per miner delivered.
pub const RESCUE_POINTS: u64 = 500;
/// How close (dots) a miner must get to the ship's centre to climb aboard.
pub const BOARD_DISTANCE: f32 = 1.5;

/// A stranded miner standing on a pad.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Miner {
    /// Pad they're stranded on.
    pub pad: usize,
    /// Where they wait (dots).
    pub home: f32,
    /// Where they are now (dots); they stand on the pad surface.
    pub x: f32,
    /// Walking toward the ship (for the animation).
    pub walking: bool,
}

/// Counters for the current cave (a resource).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rescue {
    /// Miners in this cave.
    pub total: u32,
    /// Delivered to base.
    pub rescued: u32,
    /// Died in a crash.
    pub lost: u32,
}

impl Rescue {
    /// Miners still to be dealt with (waiting on pads or aboard).
    pub fn outstanding(&self) -> u32 {
        self.total - self.rescued - self.lost
    }
}

/// Engine and rotation strength left with `passengers` aboard.
pub fn load_factor(passengers: u32) -> f32 {
    1.0 / (1.0 + PASSENGER_MASS * passengers as f32)
}

/// Spawn the level's miners, spread across their pads.
pub fn spawn_miners(w: &mut World) {
    let level = w.resource::<Level>().clone();
    let mut per_pad = std::collections::HashMap::<usize, i32>::new();
    for &pad in &level.miners {
        let n = per_pad.entry(pad).or_default();
        // stand towards the pad's edges, leaving the middle for the ship
        let side = if *n % 2 == 0 { 1.0 } else { -1.0 };
        let home = level.pads[pad].x as f32 + 0.5 + side * (6.0 - f32::from(*n as u8 / 2) * 2.0);
        *n += 1;
        w.spawn((Miner {
            pad,
            home,
            x: home,
            walking: false,
        },));
    }
    *w.resource_mut::<Rescue>() = Rescue {
        total: level.miners.len() as u32,
        rescued: 0,
        lost: 0,
    };
}

/// A message shown under the HUD for a moment (a resource).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Toast {
    /// Text.
    pub text: String,
    /// Seconds left on screen.
    pub timer: f32,
}

impl Toast {
    /// Show `text` for two seconds.
    pub fn show(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.timer = 2.0;
    }
}

/// `FixedUpdate` (while playing): miners walk to a ship landed on their pad and climb aboard,
/// or walk back home when it leaves.
pub fn walk(w: &mut World) {
    let dt = w.resource::<Time>().fixed_delta.as_secs_f32();
    let ship = w
        .query::<(Entity, &RigidBody, &Ship)>()
        .iter()
        .next()
        .map(|(e, b, s)| (e, b.pos.x, *s));
    let mut boarded = Vec::new();
    let mut seats = ship.map_or(0, |(_, _, s)| CAPACITY.saturating_sub(s.passengers));
    for (e, m) in w.query::<(Entity, &mut Miner)>().iter() {
        let target = match ship {
            Some((_, x, s)) if s.landed_on == Some(m.pad) && seats > 0 => x,
            _ => m.home,
        };
        let d = target - m.x;
        m.walking = d.abs() > 0.05;
        m.x += d.clamp(-WALK_SPEED * dt, WALK_SPEED * dt);
        if let Some((_, x, s)) = ship
            && s.landed_on == Some(m.pad)
            && seats > 0
            && (m.x - x).abs() < BOARD_DISTANCE
        {
            boarded.push(e);
            seats -= 1;
        }
    }
    if boarded.is_empty() {
        return;
    }
    let ship_e = ship.expect("boarding needs a ship").0;
    for e in &boarded {
        w.despawn(*e);
    }
    let aboard = {
        let mut s = w.get_mut::<Ship>(ship_e).expect("ship");
        s.passengers += boarded.len() as u32;
        s.passengers
    };
    let waiting = w.query::<&Miner>().iter().count();
    let mut toast = w.resource_mut::<Toast>();
    toast.show(if waiting == 0 {
        format!("{aboard} aboard: head for base")
    } else {
        format!("miner aboard ({aboard}/{CAPACITY})")
    });
}

/// Count down the toast.
pub fn tick_toast(w: &mut World) {
    let dt = w.resource::<Time>().delta.as_secs_f32();
    let mut t = w.resource_mut::<Toast>();
    t.timer = (t.timer - dt).max(0.0);
}
