//! Picking up, using, equipping, dropping and targeting items.

use crate::combat::apply_damage;
use crate::components::*;
use crate::log::msg;
use crate::map::{DungeonMap, player, player_pos};
use crate::state::GameState;
use crate::{GameMeta, Targeting};
use termarc::prelude::*;

/// Max items carried (inventory letters a–z).
pub const PACK_SIZE: usize = 26;

/// Outcome of trying to use an item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UseResult {
    /// The action happened and took a turn.
    Spent,
    /// Nothing happened.
    NotSpent,
    /// The player must pick a target first (state switched to targeting).
    NeedsTarget,
}

fn name_of(world: &World, e: Entity) -> String {
    world
        .get::<Name>(e)
        .map_or_else(|| "thing".into(), |n| n.0.clone())
}

/// Items in the pack, in pickup order.
pub fn backpack(world: &World) -> Vec<Entity> {
    let mut v: Vec<(u64, Entity)> = world
        .query::<(Entity, &InBackpack)>()
        .iter()
        .map(|(e, b)| (b.order, e))
        .collect();
    v.sort();
    v.into_iter().map(|(_, e)| e).collect()
}

/// Pick up an item under the player. Returns whether a turn was spent.
pub fn pick_up(world: &mut World) -> bool {
    let at = player_pos(world);
    let item = world
        .query::<(Entity, &Position)>()
        .with::<Item>()
        .iter()
        .find(|(_, p)| p.0 == at)
        .map(|(e, _)| e);
    let Some(item) = item else {
        msg(world, "There is nothing here to pick up.", Color::GREY);
        return false;
    };
    if backpack(world).len() >= PACK_SIZE {
        msg(world, "Your pack is full.", Color::GREY);
        return false;
    }
    let order = {
        let mut meta = world.resource_mut::<GameMeta>();
        meta.pickups += 1;
        meta.pickups
    };
    world.remove::<Position>(item);
    world.insert_one(item, InBackpack { order });
    let name = name_of(world, item);
    crate::audio::emit(world, crate::audio::Noise::Pickup);
    msg(
        world,
        format!("You pick up the {name}."),
        Color::rgb(160, 220, 160),
    );
    if world.has::<Amulet>(item) {
        msg(
            world,
            "The amulet pulses with ancient power. You have won!",
            Color::rgb(255, 215, 0),
        );
        let mut next = world.resource_mut::<NextState<GameState>>();
        next.pop_to_bottom();
        next.push(GameState::Victory);
    }
    true
}

/// Drop a carried item at the player's feet (unequipping it). Takes a turn.
pub fn drop_item(world: &mut World, item: Entity) -> bool {
    if !world.has::<InBackpack>(item) {
        return false;
    }
    let at = player_pos(world);
    world.remove::<Equipped>(item);
    world.remove::<InBackpack>(item);
    world.insert_one(item, Position(at));
    let name = name_of(world, item);
    msg(world, format!("You drop the {name}."), Color::GREY);
    true
}

/// Use (or equip/unequip) a carried item.
pub fn use_item(world: &mut World, item: Entity) -> UseResult {
    if let Some(eq) = world.get::<Equippable>(item).map(|e| *e) {
        return toggle_equip(world, item, eq.slot);
    }
    let Some(effect) = world.get::<Consumable>(item).map(|c| *c) else {
        msg(world, "You can't use that.", Color::GREY);
        return UseResult::NotSpent;
    };
    let pl = player(world);
    match effect {
        Consumable::Heal(amount) => {
            let mut s = world.get_mut::<Stats>(pl).expect("player stats");
            if s.hp >= s.max_hp {
                drop(s);
                msg(world, "You are already at full health.", Color::GREY);
                return UseResult::NotSpent;
            }
            s.hp = (s.hp + amount).min(s.max_hp);
            drop(s);
            crate::audio::emit(world, crate::audio::Noise::Potion);
            msg(
                world,
                "You drink the potion and feel better.",
                Color::rgb(230, 70, 120),
            );
        }
        Consumable::Lightning { damage, range } => {
            let from = player_pos(world);
            let map = world.resource::<DungeonMap>().clone();
            let target = world
                .query::<(Entity, &Position)>()
                .with::<Monster>()
                .iter()
                .filter(|(_, p)| {
                    map.is_visible(p.0) && p.0.distance_sq(from) <= i64::from(range * range)
                })
                .min_by_key(|(e, p)| (p.0.distance_sq(from), e.index()))
                .map(|(e, _)| e);
            let Some(t) = target else {
                msg(world, "No enemy is close enough to strike.", Color::GREY);
                return UseResult::NotSpent;
            };
            let name = name_of(world, t);
            if let Some(p) = world.get::<Position>(t).map(|p| p.0) {
                crate::audio::emit(world, crate::audio::Noise::Lightning(p));
            }
            msg(
                world,
                format!("A lightning bolt strikes the {name} for {damage}!"),
                Color::rgb(120, 200, 255),
            );
            apply_damage(world, t, damage, Some(pl));
        }
        Consumable::Fireball { range, radius, .. }
        | Consumable::Confusion {
            range,
            turns: radius,
        } => {
            let radius = if matches!(effect, Consumable::Confusion { .. }) {
                0
            } else {
                radius
            };
            let cursor = nearest_visible_monster(world, range).unwrap_or_else(|| player_pos(world));
            world.insert_resource(Targeting {
                item,
                range,
                radius,
                cursor,
            });
            world
                .resource_mut::<NextState<GameState>>()
                .push(GameState::Targeting);
            msg(
                world,
                "Select a target (move cursor, Enter to fire, Esc to cancel).",
                Color::CYAN,
            );
            return UseResult::NeedsTarget;
        }
    }
    world.despawn(item);
    UseResult::Spent
}

fn nearest_visible_monster(world: &World, range: i32) -> Option<Point> {
    let from = player_pos(world);
    let map = world.resource::<DungeonMap>();
    world
        .query::<&Position>()
        .with::<Monster>()
        .iter()
        .map(|p| p.0)
        .filter(|p| map.is_visible(*p) && p.distance_sq(from) <= i64::from(range * range))
        .min_by_key(|p| (p.distance_sq(from), p.y, p.x))
}

/// Whether a target cell is acceptable: visible and within range.
pub fn valid_target(world: &World, t: &Targeting) -> bool {
    let from = player_pos(world);
    world.resource::<DungeonMap>().is_visible(t.cursor)
        && t.cursor.distance_sq(from) <= i64::from(t.range * t.range)
}

/// Apply a targeted scroll at `t.cursor`. Returns whether the item was consumed.
pub fn apply_targeted(world: &mut World, t: Targeting) -> bool {
    let Some(effect) = world.get::<Consumable>(t.item).map(|c| *c) else {
        return false;
    };
    let pl = player(world);
    let consumed = match effect {
        Consumable::Fireball { damage, radius, .. } => {
            msg(world, "The fireball explodes!", Color::rgb(240, 120, 40));
            crate::audio::emit(world, crate::audio::Noise::Fireball(t.cursor));
            crate::lighting::flash(world, t.cursor);
            let hit: Vec<(Entity, String)> = world
                .query::<(Entity, &Position, &Name)>()
                .with::<Stats>()
                .iter()
                .filter(|(_, p, _)| p.0.distance_sq(t.cursor) <= i64::from(radius * radius))
                .map(|(e, _, n)| (e, n.0.clone()))
                .collect();
            for (e, name) in hit {
                if !world.is_alive(e) {
                    continue;
                }
                let who = if e == pl {
                    "You are".to_string()
                } else {
                    format!("The {name} is")
                };
                msg(
                    world,
                    format!("{who} burned for {damage}."),
                    Color::rgb(240, 160, 80),
                );
                apply_damage(world, e, damage, Some(pl));
            }
            true
        }
        Consumable::Confusion { turns, .. } => {
            let target = world
                .query::<(Entity, &Position)>()
                .with::<Monster>()
                .iter()
                .find(|(_, p)| p.0 == t.cursor)
                .map(|(e, _)| e);
            match target {
                Some(m) => {
                    world.insert_one(m, Confused { turns });
                    crate::audio::emit(world, crate::audio::Noise::Confuse(t.cursor));
                    let name = name_of(world, m);
                    msg(
                        world,
                        format!("The {name} looks dazed and confused."),
                        Color::rgb(170, 130, 240),
                    );
                    true
                }
                None => {
                    msg(world, "There is no one there.", Color::GREY);
                    false
                }
            }
        }
        _ => false,
    };
    if consumed {
        world.despawn(t.item);
    }
    consumed
}

fn toggle_equip(world: &mut World, item: Entity, slot: Slot) -> UseResult {
    let name = name_of(world, item);
    crate::audio::emit(world, crate::audio::Noise::Equip);
    if world.has::<Equipped>(item) {
        world.remove::<Equipped>(item);
        msg(world, format!("You remove the {name}."), Color::GREY);
        return UseResult::Spent;
    }
    let current: Vec<Entity> = world
        .query::<(Entity, &Equippable)>()
        .with::<Equipped>()
        .iter()
        .filter(|(_, eq)| eq.slot == slot)
        .map(|(e, _)| e)
        .collect();
    for e in current {
        world.remove::<Equipped>(e);
        let old = name_of(world, e);
        msg(world, format!("You remove the {old}."), Color::GREY);
    }
    world.insert_one(item, Equipped);
    msg(
        world,
        format!("You equip the {name}."),
        Color::rgb(160, 220, 160),
    );
    UseResult::Spent
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::combat::effective_stats;
    use crate::new_game_world;
    use crate::spawn::{self, ItemKind, MonsterKind};

    fn give(w: &mut World, kind: ItemKind) -> Entity {
        let at = player_pos(w);
        let e = spawn::item(w, kind, at);
        assert!(pick_up(w));
        e
    }

    #[test]
    fn pickup_and_drop() {
        let mut w = new_game_world(2);
        assert!(!pick_up(&mut w), "nothing here");
        let potion = give(&mut w, ItemKind::HealthPotion);
        assert!(w.has::<InBackpack>(potion) && !w.has::<Position>(potion));
        assert_eq!(backpack(&w), [potion]);
        assert!(drop_item(&mut w, potion));
        assert!(!w.has::<InBackpack>(potion) && w.has::<Position>(potion));
        assert!(!drop_item(&mut w, potion));
    }

    #[test]
    fn pack_limit() {
        let mut w = new_game_world(2);
        for _ in 0..PACK_SIZE {
            give(&mut w, ItemKind::HealthPotion);
        }
        let at = player_pos(&w);
        spawn::item(&mut w, ItemKind::HealthPotion, at);
        assert!(!pick_up(&mut w));
        assert_eq!(backpack(&w).len(), PACK_SIZE);
    }

    #[test]
    fn potion_heals_but_not_past_max() {
        let mut w = new_game_world(2);
        let pl = player(&w);
        let p = give(&mut w, ItemKind::HealthPotion);
        assert_eq!(use_item(&mut w, p), UseResult::NotSpent, "full health");
        w.get_mut::<Stats>(pl).unwrap().hp = 25;
        assert_eq!(use_item(&mut w, p), UseResult::Spent);
        assert_eq!(w.get::<Stats>(pl).unwrap().hp, 30);
        assert!(!w.is_alive(p));
    }

    #[test]
    fn equip_swaps_within_slot_and_toggles() {
        let mut w = new_game_world(2);
        let pl = player(&w);
        let base = effective_stats(&w, pl).unwrap();
        let dagger = give(&mut w, ItemKind::Dagger);
        let sword = give(&mut w, ItemKind::Sword);
        assert_eq!(use_item(&mut w, dagger), UseResult::Spent);
        assert_eq!(effective_stats(&w, pl).unwrap().0, base.0 + 2);
        use_item(&mut w, sword);
        assert!(!w.has::<Equipped>(dagger) && w.has::<Equipped>(sword));
        assert_eq!(effective_stats(&w, pl).unwrap().0, base.0 + 4);
        use_item(&mut w, sword);
        assert_eq!(effective_stats(&w, pl).unwrap(), base);
        use_item(&mut w, sword);
        drop_item(&mut w, sword);
        assert!(!w.has::<Equipped>(sword), "dropping unequips");
    }

    #[test]
    fn lightning_hits_nearest_visible() {
        let mut w = new_game_world(2);
        let p = player_pos(&w);
        let near = spawn::monster(&mut w, MonsterKind::Troll, p + Point::new(1, 0));
        crate::map::update_visibility(&mut w);
        let scroll = give(&mut w, ItemKind::LightningScroll);
        assert_eq!(use_item(&mut w, scroll), UseResult::Spent);
        assert_eq!(w.get::<Stats>(near).unwrap().hp, 24 - 18);
    }

    #[test]
    fn fireball_targets_and_damages_area() {
        let mut w = new_game_world(2);
        let p = player_pos(&w);
        let a = spawn::monster(&mut w, MonsterKind::Troll, p + Point::new(1, 0));
        crate::map::update_visibility(&mut w);
        let scroll = give(&mut w, ItemKind::FireballScroll);
        assert_eq!(use_item(&mut w, scroll), UseResult::NeedsTarget);
        let t = *w.resource::<Targeting>();
        assert_eq!(
            t.cursor,
            p + Point::new(1, 0),
            "cursor starts on nearest monster"
        );
        assert!(valid_target(&w, &t));
        assert!(apply_targeted(&mut w, t));
        assert_eq!(w.get::<Stats>(a).unwrap().hp, 24 - 12);
        let pl = player(&w);
        assert_eq!(
            w.get::<Stats>(pl).unwrap().hp,
            30 - 12,
            "player was inside the blast"
        );
        assert!(!w.is_alive(scroll));
    }

    #[test]
    fn confusion_requires_a_monster() {
        let mut w = new_game_world(2);
        let p = player_pos(&w);
        let scroll = give(&mut w, ItemKind::ConfusionScroll);
        let t = Targeting {
            item: scroll,
            range: 7,
            radius: 0,
            cursor: p + Point::new(1, 0),
        };
        assert!(!apply_targeted(&mut w, t));
        let g = spawn::monster(&mut w, MonsterKind::Goblin, p + Point::new(1, 0));
        assert!(apply_targeted(&mut w, t));
        assert_eq!(w.get::<Confused>(g).unwrap().turns, 8);
    }

    #[test]
    fn amulet_wins() {
        let mut w = new_game_world(2);
        let at = player_pos(&w);
        spawn::amulet(&mut w, at);
        assert!(pick_up(&mut w));
        assert!(w.resource::<NextState<GameState>>().is_pending());
    }
}
