//! Pickups: health, armour, ammo, weapons and keycards, taken by walking over them.

use termarc::prelude::*;

use crate::combat::{Arsenal, Vitals, Weapon};
use crate::level::{Level, Thing};
use crate::sprites::id;

/// Most health and armour.
pub const MAX_HEALTH: i32 = 100;
/// Most armour.
pub const MAX_ARMOUR: i32 = 100;
/// How close you must be to take a pickup.
pub const REACH: f32 = 0.6;

/// A pickup on the floor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pickup {
    /// What it is.
    pub thing: Thing,
    /// Where.
    pub pos: Vec2,
    /// Already taken.
    pub taken: bool,
}

/// The deck's pickups (a resource).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pickups(pub Vec<Pickup>);

impl Pickups {
    /// The pickups a level places.
    pub fn of(level: &Level) -> Pickups {
        Pickups(
            level
                .things
                .iter()
                .filter(|(t, _)| !t.is_enemy())
                .map(|&(thing, p)| Pickup {
                    thing,
                    pos: Vec2::new(p.x as f32 + 0.5, p.y as f32 + 0.5),
                    taken: false,
                })
                .collect(),
        )
    }
}

/// The sprite of a pickup.
pub fn sprite(t: Thing) -> u8 {
    match t {
        Thing::Health => id::HEALTH,
        Thing::Armour => id::ARMOUR,
        Thing::Rivets => id::RIVETS,
        Thing::Shells => id::SHELLS,
        Thing::Cells => id::CELLS,
        Thing::Charges => id::CHARGES,
        Thing::Scattergun => id::SCATTERGUN,
        Thing::ArcCutter => id::ARC_CUTTER,
        Thing::Launcher => id::LAUNCHER,
        Thing::Keycard(k) => id::KEYCARD[k as usize],
        _ => id::HEALTH,
    }
}

/// Apply a pickup if it's any use. Returns the message to show, or `None` to leave it.
pub fn apply(t: Thing, v: &mut Vitals, a: &mut Arsenal, keys: &mut [bool; 3]) -> Option<String> {
    let ammo = |a: &mut Arsenal, w: Weapon, n: i32| a.give_ammo(w as usize, n);
    Some(match t {
        Thing::Health => {
            if v.health >= MAX_HEALTH {
                return None;
            }
            v.health = (v.health + 25).min(MAX_HEALTH);
            "Medkit: +25 health.".into()
        }
        Thing::Armour => {
            if v.armour >= MAX_ARMOUR {
                return None;
            }
            v.armour = (v.armour + 50).min(MAX_ARMOUR);
            "Plating: +50 armour.".into()
        }
        Thing::Rivets | Thing::Shells | Thing::Cells | Thing::Charges => {
            let (w, n) = match t {
                Thing::Rivets => (Weapon::Pistol, 20),
                Thing::Shells => (Weapon::Scattergun, 8),
                Thing::Cells => (Weapon::ArcCutter, 40),
                _ => (Weapon::Launcher, 3),
            };
            let took = ammo(a, w, n);
            if took == 0 {
                return None;
            }
            format!("+{took} {}.", w.ammo_name().to_lowercase())
        }
        Thing::Scattergun | Thing::ArcCutter | Thing::Launcher => {
            let (w, n) = match t {
                Thing::Scattergun => (Weapon::Scattergun, 8),
                Thing::ArcCutter => (Weapon::ArcCutter, 40),
                _ => (Weapon::Launcher, 4),
            };
            let new = !a.owned[w as usize];
            a.owned[w as usize] = true;
            ammo(a, w, n);
            if new {
                a.current = w;
                format!(
                    "The {}! Press {} to select it.",
                    w.name().to_lowercase(),
                    w as usize + 1
                )
            } else {
                format!("+{n} {}.", w.ammo_name().to_lowercase())
            }
        }
        Thing::Keycard(k) => {
            if keys[k as usize] {
                return None;
            }
            keys[k as usize] = true;
            format!("Picked up the {} keycard.", k.name())
        }
        _ => return None,
    })
}
