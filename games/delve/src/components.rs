//! Components: plain data attached to entities.

use termarc::prelude::*;

/// Where an entity is on the map. Items in a backpack have no position.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Position(pub Point);

/// How to draw an entity. Higher `order` is drawn on top.
#[derive(Clone, Copy, Debug)]
pub struct Renderable {
    /// Glyph.
    pub glyph: Glyph,
    /// Draw order (corpses 0, items 1, monsters 2, player 3).
    pub order: u8,
}

/// Display name, e.g. "goblin".
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Name(pub String);

/// The player (exactly one).
#[derive(Clone, Copy, Debug)]
pub struct Player;

/// A hostile creature.
#[derive(Clone, Copy, Debug)]
pub struct Monster;

/// Nothing else may stand on this entity's tile.
#[derive(Clone, Copy, Debug)]
pub struct BlocksTile;

/// Combat statistics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Stats {
    /// Maximum hit points.
    pub max_hp: i32,
    /// Current hit points.
    pub hp: i32,
    /// Base attack power.
    pub power: i32,
    /// Base damage reduction.
    pub defense: i32,
}

/// Energy gained per tick (10 = normal).
#[derive(Clone, Copy, Debug)]
pub struct Speed(pub i32);

/// Monster brain.
#[derive(Clone, Copy, Debug)]
pub struct Ai {
    /// Has noticed the player.
    pub awake: bool,
    /// Moves randomly half the time (bats).
    pub erratic: bool,
}

/// Stumbles around randomly for a number of turns.
#[derive(Clone, Copy, Debug)]
pub struct Confused {
    /// Turns remaining.
    pub turns: i32,
}

/// Experience awarded for killing this monster.
#[derive(Clone, Copy, Debug)]
pub struct XpValue(pub i32);

/// The player's level progress.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Experience {
    /// Character level.
    pub level: i32,
    /// Experience toward the next level.
    pub xp: i32,
}

impl Experience {
    /// XP needed to go from `level` to `level + 1`.
    pub fn to_next(&self) -> i32 {
        40 * self.level
    }
}

/// Marks an item (can be picked up).
#[derive(Clone, Copy, Debug)]
pub struct Item;

/// The Amulet of Yendor-alike: picking it up wins the game.
#[derive(Clone, Copy, Debug)]
pub struct Amulet;

/// A single-use item effect.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Consumable {
    /// Restore hit points.
    Heal(i32),
    /// Strike the nearest visible monster.
    Lightning {
        /// Damage dealt.
        damage: i32,
        /// Max distance.
        range: i32,
    },
    /// Explode at a chosen cell.
    Fireball {
        /// Damage dealt.
        damage: i32,
        /// Blast radius.
        radius: i32,
        /// Max target distance.
        range: i32,
    },
    /// Confuse the monster at a chosen cell.
    Confusion {
        /// Turns of confusion.
        turns: i32,
        /// Max target distance.
        range: i32,
    },
}

/// Equipment slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Slot {
    /// Weapon hand.
    Weapon,
    /// Body / shield.
    Armor,
}

/// Can be equipped for stat bonuses.
#[derive(Clone, Copy, Debug)]
pub struct Equippable {
    /// Slot it occupies.
    pub slot: Slot,
    /// Power bonus.
    pub power: i32,
    /// Defense bonus.
    pub defense: i32,
}

/// Item is in the player's pack; `order` keeps the inventory letters stable.
#[derive(Clone, Copy, Debug)]
pub struct InBackpack {
    /// Pickup sequence number.
    pub order: u64,
}

/// Item is equipped (only items in the backpack can be).
#[derive(Clone, Copy, Debug)]
pub struct Equipped;
