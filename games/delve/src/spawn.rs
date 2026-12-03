//! Entity templates and depth-scaled spawn tables.

use crate::TurnOrder;
use crate::components::*;
use crate::map::DungeonMap;
use std::collections::HashSet;
use termarc::grid::mapgen::Map as GenMap;
use termarc::prelude::*;

/// Monster types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MonsterKind {
    /// Fast, weak, erratic.
    Bat,
    /// The basic foe.
    Goblin,
    /// Tougher.
    Orc,
    /// Slow and very strong.
    Troll,
}

/// Item types.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemKind {
    /// Heals.
    HealthPotion,
    /// Hits the nearest monster.
    LightningScroll,
    /// Area damage at a target.
    FireballScroll,
    /// Confuses a target.
    ConfusionScroll,
    /// +2 power.
    Dagger,
    /// +4 power.
    Sword,
    /// +1 defense.
    LeatherArmor,
    /// +2 defense.
    Shield,
}

/// Spawn weights for monsters at a depth.
pub fn monster_table(depth: i32) -> Vec<(MonsterKind, u32)> {
    vec![
        (MonsterKind::Bat, 30),
        (MonsterKind::Goblin, 60),
        (
            MonsterKind::Orc,
            if depth >= 2 {
                20 + 10 * depth as u32
            } else {
                0
            },
        ),
        (
            MonsterKind::Troll,
            if depth >= 3 { 10 + 8 * depth as u32 } else { 0 },
        ),
    ]
}

/// Spawn weights for items at a depth.
pub fn item_table(depth: i32) -> Vec<(ItemKind, u32)> {
    vec![
        (ItemKind::HealthPotion, 40),
        (ItemKind::LightningScroll, 15),
        (ItemKind::FireballScroll, if depth >= 2 { 15 } else { 0 }),
        (ItemKind::ConfusionScroll, 12),
        (ItemKind::Dagger, if depth <= 2 { 10 } else { 0 }),
        (ItemKind::Sword, if depth >= 3 { 8 } else { 0 }),
        (ItemKind::LeatherArmor, if depth <= 3 { 10 } else { 0 }),
        (ItemKind::Shield, if depth >= 2 { 8 } else { 0 }),
    ]
}

fn pick<T: Copy>(table: &[(T, u32)], rng: &mut Rng) -> T {
    let weights: Vec<u32> = table.iter().map(|(_, w)| *w).collect();
    table[rng.weighted_index(&weights).expect("non-empty table")].0
}

/// Spawn a monster and register it with the turn scheduler.
pub fn monster(world: &mut World, kind: MonsterKind, pos: Point) -> Entity {
    let (ch, color, name, hp, power, defense, speed, xp, erratic) = match kind {
        MonsterKind::Bat => ('b', Color::rgb(170, 120, 200), "bat", 4, 2, 0, 20, 5, true),
        MonsterKind::Goblin => (
            'g',
            Color::rgb(90, 200, 90),
            "goblin",
            8,
            3,
            0,
            10,
            10,
            false,
        ),
        MonsterKind::Orc => (
            'o',
            Color::rgb(200, 140, 60),
            "orc",
            14,
            4,
            1,
            10,
            25,
            false,
        ),
        MonsterKind::Troll => (
            'T',
            Color::rgb(80, 170, 160),
            "troll",
            24,
            7,
            2,
            8,
            60,
            false,
        ),
    };
    let e = world.spawn((
        Position(pos),
        Renderable {
            glyph: Glyph::new(ch).fg(color).bold(),
            order: 2,
        },
        Name(name.into()),
        Monster,
        BlocksTile,
        Stats {
            max_hp: hp,
            hp,
            power,
            defense,
        },
        Speed(speed),
        Ai {
            awake: false,
            erratic,
        },
        XpValue(xp),
    ));
    world.resource_mut::<TurnOrder>().0.add(e, speed);
    e
}

/// Spawn an item lying on the floor.
pub fn item(world: &mut World, kind: ItemKind, pos: Point) -> Entity {
    let scroll = Color::rgb(230, 200, 120);
    let (ch, color, name) = match kind {
        ItemKind::HealthPotion => ('!', Color::rgb(230, 70, 120), "health potion"),
        ItemKind::LightningScroll => ('?', scroll, "scroll of lightning"),
        ItemKind::FireballScroll => ('?', Color::rgb(240, 120, 40), "scroll of fireball"),
        ItemKind::ConfusionScroll => ('?', Color::rgb(170, 130, 240), "scroll of confusion"),
        ItemKind::Dagger => ('/', Color::rgb(180, 200, 220), "dagger"),
        ItemKind::Sword => ('/', Color::rgb(120, 200, 255), "sword"),
        ItemKind::LeatherArmor => ('[', Color::rgb(170, 120, 70), "leather armor"),
        ItemKind::Shield => ('[', Color::rgb(180, 190, 200), "shield"),
    };
    let e = world.spawn((
        Position(pos),
        Renderable {
            glyph: Glyph::new(ch).fg(color),
            order: 1,
        },
        Name(name.into()),
        Item,
    ));
    match kind {
        ItemKind::HealthPotion => world.insert_one(e, Consumable::Heal(12)),
        ItemKind::LightningScroll => world.insert_one(
            e,
            Consumable::Lightning {
                damage: 18,
                range: 6,
            },
        ),
        ItemKind::FireballScroll => world.insert_one(
            e,
            Consumable::Fireball {
                damage: 12,
                radius: 2,
                range: 7,
            },
        ),
        ItemKind::ConfusionScroll => {
            world.insert_one(e, Consumable::Confusion { turns: 8, range: 7 })
        }
        _ => None,
    };
    let equip = match kind {
        ItemKind::Dagger => Some(Equippable {
            slot: Slot::Weapon,
            power: 2,
            defense: 0,
        }),
        ItemKind::Sword => Some(Equippable {
            slot: Slot::Weapon,
            power: 4,
            defense: 0,
        }),
        ItemKind::LeatherArmor => Some(Equippable {
            slot: Slot::Armor,
            power: 0,
            defense: 1,
        }),
        ItemKind::Shield => Some(Equippable {
            slot: Slot::Armor,
            power: 0,
            defense: 2,
        }),
        _ => None,
    };
    if let Some(eq) = equip {
        world.insert_one(e, eq);
    }
    e
}

/// The amulet that wins the game.
pub fn amulet(world: &mut World, pos: Point) -> Entity {
    world.spawn((
        Position(pos),
        Renderable {
            glyph: Glyph::new('"').fg(Color::rgb(255, 215, 0)).bold(),
            order: 1,
        },
        Name("Amulet of the Deep".into()),
        Item,
        Amulet,
    ))
}

/// The player character.
pub fn player(world: &mut World, pos: Point) -> Entity {
    world.spawn((
        Position(pos),
        Renderable {
            glyph: Glyph::new('@').fg(Color::rgb(255, 230, 90)).bold(),
            order: 3,
        },
        Name("you".into()),
        Player,
        BlocksTile,
        Stats {
            max_hp: 30,
            hp: 30,
            power: 5,
            defense: 1,
        },
        Speed(10),
        Experience { level: 1, xp: 0 },
    ))
}

/// A corpse decoration where a monster died.
pub fn corpse(world: &mut World, pos: Point, name: &str) -> Entity {
    world.spawn((
        Position(pos),
        Renderable {
            glyph: Glyph::new('%').fg(Color::rgb(140, 40, 40)),
            order: 0,
        },
        Name(format!("{name} corpse")),
    ))
}

/// Fill a freshly generated level with monsters and items.
pub fn populate(world: &mut World, generated: &GenMap, depth: i32, exit: Point, rng: &mut Rng) {
    let map = world.resource::<DungeonMap>().clone();
    let start = generated.start;
    let mut taken: HashSet<Point> = HashSet::from([start, exit]);
    let free_spot = |area: &[Point], rng: &mut Rng, taken: &mut HashSet<Point>| -> Option<Point> {
        for _ in 0..20 {
            let p = *rng.choose(area)?;
            if map.is_walkable(p) && !taken.contains(&p) && p.chebyshev(start) > 4 {
                taken.insert(p);
                return Some(p);
            }
        }
        None
    };

    let areas: Vec<Vec<Point>> = if generated.rooms.len() > 1 {
        generated.rooms[1..]
            .iter()
            .map(|r| r.points().collect())
            .collect()
    } else {
        // caves: split the floor into chunks so spawns spread out
        let floors = generated.floor_points();
        let chunks = 10usize;
        let size = floors.len().div_ceil(chunks).max(1);
        floors.chunks(size).map(<[Point]>::to_vec).collect()
    };

    let max_monsters = 1 + depth / 2;
    for area in &areas {
        for _ in 0..rng.range_inclusive(0, max_monsters) {
            if let Some(p) = free_spot(area, rng, &mut taken) {
                let kind = pick(&monster_table(depth), rng);
                monster(world, kind, p);
            }
        }
        for _ in 0..rng.range_inclusive(0, 1) {
            if let Some(p) = free_spot(area, rng, &mut taken) {
                let kind = pick(&item_table(depth), rng);
                item(world, kind, p);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tables_respect_depth() {
        for d in 1..=5 {
            let m = monster_table(d);
            let i = item_table(d);
            assert!(m.iter().any(|(_, w)| *w > 0));
            assert!(i.iter().any(|(_, w)| *w > 0));
        }
        assert_eq!(
            monster_table(1)
                .iter()
                .find(|(k, _)| *k == MonsterKind::Troll)
                .unwrap()
                .1,
            0
        );
        assert!(
            monster_table(4)
                .iter()
                .find(|(k, _)| *k == MonsterKind::Troll)
                .unwrap()
                .1
                > 0
        );
        assert_eq!(
            item_table(1)
                .iter()
                .find(|(k, _)| *k == ItemKind::Sword)
                .unwrap()
                .1,
            0
        );
    }
}
