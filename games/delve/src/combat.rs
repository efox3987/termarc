//! Attacks, damage, death and experience.

use crate::TurnOrder;
use crate::components::*;
use crate::log::msg;
use crate::map::player;
use crate::spawn;
use crate::state::GameState;
use termarc::prelude::*;

/// Base stats plus equipment bonuses (equipment only exists for the player).
pub fn effective_stats(world: &World, e: Entity) -> Option<(i32, i32)> {
    let base = *world.get::<Stats>(e)?;
    let (mut power, mut defense) = (base.power, base.defense);
    if world.has::<Player>(e) {
        for eq in world.query::<&Equippable>().with::<Equipped>().iter() {
            power += eq.power;
            defense += eq.defense;
        }
    }
    Some((power, defense))
}

fn name_of(world: &World, e: Entity) -> String {
    world
        .get::<Name>(e)
        .map_or_else(|| "something".into(), |n| n.0.clone())
}

/// `attacker` melees `target`: damage is a roll in `[ceil(power/2), power]` minus defense.
pub fn attack(world: &mut World, attacker: Entity, target: Entity) {
    let (Some((power, _)), Some((_, defense))) = (
        effective_stats(world, attacker),
        effective_stats(world, target),
    ) else {
        return;
    };
    let roll = world
        .resource_mut::<Rng>()
        .range_inclusive((power + 1) / 2, power.max(1));
    let dmg = (roll - defense).max(0);
    let attacker_is_player = world.has::<Player>(attacker);
    let (a, t) = (name_of(world, attacker), name_of(world, target));
    let text = match (attacker_is_player, dmg) {
        (true, 0) => format!("You hit the {t} but do no damage."),
        (true, d) => format!("You hit the {t} for {d}."),
        (false, 0) => format!("The {a} hits you but does no damage."),
        (false, d) => format!("The {a} hits you for {d}."),
    };
    let color = if attacker_is_player {
        Color::rgb(220, 220, 220)
    } else {
        Color::rgb(255, 120, 100)
    };
    msg(world, text, color);
    if let Some(at) = world.get::<Position>(target).map(|p| p.0) {
        crate::audio::emit(
            world,
            crate::audio::Noise::Hit {
                at,
                by_player: attacker_is_player,
                hurt: dmg > 0,
            },
        );
    }
    apply_damage(world, target, dmg, Some(attacker));
}

/// Reduce `target`'s HP; handles death. `source` gets the XP if it is the player.
pub fn apply_damage(world: &mut World, target: Entity, dmg: i32, source: Option<Entity>) {
    let dead = match world.get_mut::<Stats>(target) {
        Some(mut s) => {
            s.hp = (s.hp - dmg.max(0)).max(0);
            s.hp == 0
        }
        None => return,
    };
    if dead {
        kill(world, target, source);
    }
}

/// Handle a death. Monsters leave a corpse and award XP; the player's death ends the game.
pub fn kill(world: &mut World, e: Entity, source: Option<Entity>) {
    if world.has::<Player>(e) {
        msg(world, "You die...", Color::RED);
        let mut next = world.resource_mut::<NextState<GameState>>();
        next.pop_to_bottom();
        next.push(GameState::Dead);
        return;
    }
    let name = name_of(world, e);
    let pos = world.get::<Position>(e).map(|p| p.0);
    let xp = world.get::<XpValue>(e).map_or(0, |x| x.0);
    msg(world, format!("The {name} dies."), Color::rgb(255, 170, 60));
    if let Some(p) = pos {
        crate::audio::emit(world, crate::audio::Noise::Death(p));
    }
    world.resource_mut::<TurnOrder>().0.remove(e);
    world.despawn(e);
    if let Some(p) = pos {
        spawn::corpse(world, p, &name);
    }
    if source.is_some_and(|s| world.has::<Player>(s)) {
        gain_xp(world, xp);
    }
}

/// Add XP to the player, levelling up as many times as earned.
pub fn gain_xp(world: &mut World, amount: i32) {
    let p = player(world);
    let mut levels = 0;
    {
        let mut xp = world.get_mut::<Experience>(p).expect("player xp");
        xp.xp += amount;
        while xp.xp >= xp.to_next() {
            xp.xp -= xp.to_next();
            xp.level += 1;
            levels += 1;
        }
    }
    let final_level = world.get::<Experience>(p).expect("xp").level;
    if levels > 0 {
        crate::audio::emit(world, crate::audio::Noise::LevelUp);
    }
    for i in 0..levels {
        let level = final_level - levels + 1 + i;
        {
            let mut s = world.get_mut::<Stats>(p).expect("stats");
            s.max_hp += 8;
            s.hp = s.max_hp;
            if level % 2 == 0 {
                s.power += 1;
            } else {
                s.defense += 1;
            }
        }
        msg(
            world,
            format!("You feel stronger! Welcome to level {level}."),
            Color::rgb(120, 220, 255),
        );
    }
}

/// Whether the player is dead.
pub fn player_dead(world: &World) -> bool {
    world
        .query::<&Stats>()
        .with::<Player>()
        .single()
        .is_none_or(|s| s.hp <= 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::player_pos;
    use crate::new_game_world;
    use crate::spawn::{ItemKind, MonsterKind};

    fn goblin_next_to_player(w: &mut World) -> Entity {
        let p = player_pos(w) + Dir::E.offset();
        spawn::monster(w, MonsterKind::Goblin, p)
    }

    #[test]
    fn attacks_damage_and_kill_award_xp() {
        let mut w = new_game_world(1);
        let g = goblin_next_to_player(&mut w);
        let pl = player(&w);
        let before = w.get::<Stats>(g).unwrap().hp;
        attack(&mut w, pl, g);
        let after = w.get::<Stats>(g).map_or(0, |s| s.hp);
        // player power 5 vs goblin defense 0: damage in 3..=5
        assert!((3..=5).contains(&(before - after)), "{before} -> {after}");
        apply_damage(&mut w, g, 100, Some(pl));
        assert!(!w.is_alive(g));
        assert_eq!(w.get::<Experience>(pl).unwrap().xp, 10);
        assert!(w.query::<&Name>().iter().any(|n| n.0 == "goblin corpse"));
        assert!(!w.resource::<TurnOrder>().0.contains(g));
    }

    #[test]
    fn defense_can_block_all_damage() {
        let mut w = new_game_world(1);
        let g = goblin_next_to_player(&mut w);
        let pl = player(&w);
        w.get_mut::<Stats>(pl).unwrap().defense = 50;
        let hp = w.get::<Stats>(pl).unwrap().hp;
        attack(&mut w, g, pl);
        assert_eq!(w.get::<Stats>(pl).unwrap().hp, hp);
        assert!(
            w.resource::<crate::log::GameLog>()
                .last()
                .unwrap()
                .contains("no damage")
        );
    }

    #[test]
    fn equipment_adds_bonuses() {
        let mut w = new_game_world(1);
        let pl = player(&w);
        let base = effective_stats(&w, pl).unwrap();
        let sword = spawn::item(&mut w, ItemKind::Sword, Point::ZERO);
        w.remove::<Position>(sword);
        w.insert(sword, (InBackpack { order: 0 }, Equipped));
        let shield = spawn::item(&mut w, ItemKind::Shield, Point::ZERO);
        w.remove::<Position>(shield);
        w.insert(shield, (InBackpack { order: 1 }, Equipped));
        assert_eq!(effective_stats(&w, pl).unwrap(), (base.0 + 4, base.1 + 2));
    }

    #[test]
    fn levelling_up() {
        let mut w = new_game_world(1);
        let pl = player(&w);
        w.get_mut::<Stats>(pl).unwrap().hp = 1;
        gain_xp(&mut w, 40 + 80 + 5); // level 1->2 (40), 2->3 (80), 5 left over
        let xp = *w.get::<Experience>(pl).unwrap();
        assert_eq!((xp.level, xp.xp), (3, 5));
        let s = *w.get::<Stats>(pl).unwrap();
        assert_eq!(s.max_hp, 46);
        assert_eq!(s.hp, 46);
        assert_eq!((s.power, s.defense), (6, 2));
    }

    #[test]
    fn player_death_queues_dead_state() {
        let mut w = new_game_world(1);
        let pl = player(&w);
        apply_damage(&mut w, pl, 1000, None);
        assert!(player_dead(&w));
        assert!(w.is_alive(pl), "player entity stays for the death screen");
        assert!(w.resource::<NextState<GameState>>().is_pending());
    }
}
