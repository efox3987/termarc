//! Turn handling: player commands, monster AI, and the input systems for each screen.

use crate::combat::{attack, player_dead};
use crate::components::*;
use crate::items::{self, UseResult};
use crate::log::msg;
use crate::map::{
    DungeonMap, Tile, blocker_at, generate_level, player, player_pos, update_visibility,
};
use crate::state::{Act, GameState, InvMode};
use crate::{GameMeta, Targeting, TurnOrder};
use termarc::grid::energy::THRESHOLD;
use termarc::prelude::*;

/// Cost of a normal action.
pub const ACTION_COST: i32 = THRESHOLD;

fn take_action(world: &World) -> Option<Act> {
    world.resource_mut::<ActionState<Act>>().take_first()
}

/// The player's turn is over: let every monster act until the player is ready again.
pub fn end_player_turn(world: &mut World) {
    let pl = player(world);
    world.resource_mut::<TurnOrder>().0.spend(pl, ACTION_COST);
    world.resource_mut::<GameMeta>().turns += 1;
    run_monsters(world);
    if !player_dead(world) {
        update_visibility(world);
    }
}

fn run_monsters(world: &mut World) {
    let pl = player(world);
    let target = player_pos(world);
    let chase = {
        let map = world.resource::<DungeonMap>();
        DijkstraMap::new(
            map.tiles.width(),
            map.tiles.height(),
            &[target],
            |p| map.is_walkable(p),
            true,
        )
    };
    for _ in 0..10_000 {
        if player_dead(world) {
            return;
        }
        let next = world.resource_mut::<TurnOrder>().0.next_actor();
        match next {
            None => return,
            Some(e) if e == pl => return,
            Some(m) => {
                if world.is_alive(m) {
                    monster_act(world, m, target, &chase);
                    world.resource_mut::<TurnOrder>().0.spend(m, ACTION_COST);
                } else {
                    world.resource_mut::<TurnOrder>().0.remove(m);
                }
            }
        }
    }
}

fn try_move(world: &World, e: Entity, to: Point) -> bool {
    let ok = world.resource::<DungeonMap>().is_walkable(to) && blocker_at(world, to).is_none();
    if ok {
        world.get_mut::<Position>(e).expect("position").0 = to;
    }
    ok
}

fn random_step(world: &World, e: Entity, from: Point) {
    let d = Dir::ALL[world.resource_mut::<Rng>().index(8)];
    try_move(world, e, from + d.offset());
}

fn monster_act(world: &mut World, m: Entity, target: Point, chase: &DijkstraMap) {
    let Some(pos) = world.get::<Position>(m).map(|p| p.0) else {
        return;
    };
    let confused = world.get::<Confused>(m).map(|c| c.turns);
    if let Some(turns) = confused {
        if turns <= 1 {
            world.remove::<Confused>(m);
            let name = world
                .get::<Name>(m)
                .map(|n| n.0.clone())
                .unwrap_or_default();
            msg(
                world,
                format!("The {name} is no longer confused."),
                Color::GREY,
            );
        } else {
            world.get_mut::<Confused>(m).expect("confused").turns -= 1;
        }
        random_step(world, m, pos);
        return;
    }
    let Some(ai) = world.get::<Ai>(m).map(|a| *a) else {
        return;
    };
    if !ai.awake {
        let sees = world.resource::<DungeonMap>().is_visible(pos) && pos.distance_sq(target) <= 64;
        if !sees {
            return;
        }
        world.get_mut::<Ai>(m).expect("ai").awake = true;
    }
    if ai.erratic && world.resource_mut::<Rng>().chance(0.5) {
        random_step(world, m, pos);
        return;
    }
    if pos.chebyshev(target) == 1 {
        let pl = player(world);
        attack(world, m, pl);
        return;
    }
    let step = chase.downhill(pos, |p| blocker_at(world, p).is_none());
    if let Some(next) = step {
        try_move(world, m, next);
    }
}

/// `Update` system while `Playing` is the top state.
pub fn player_input(world: &mut World) {
    let Some(act) = take_action(world) else {
        return;
    };
    let pl = player(world);
    let spent = match act {
        Act::Move(d) => {
            let to = player_pos(world) + d.offset();
            match blocker_at(world, to) {
                Some(target) if world.has::<Monster>(target) => {
                    attack(world, pl, target);
                    true
                }
                Some(_) => false,
                None => {
                    let moved = try_move(world, pl, to);
                    if moved {
                        crate::audio::emit(world, crate::audio::Noise::Step);
                    }
                    moved
                }
            }
        }
        Act::Wait => true,
        Act::PickUp => items::pick_up(world),
        Act::Inventory | Act::Drop => {
            let mode = if act == Act::Inventory {
                InvMode::Use
            } else {
                InvMode::Drop
            };
            if items::backpack(world).is_empty() {
                msg(world, "You are not carrying anything.", Color::GREY);
            } else {
                world
                    .resource_mut::<NextState<GameState>>()
                    .push(GameState::Inventory(mode));
            }
            false
        }
        Act::Descend => {
            let here = player_pos(world);
            if world.resource::<DungeonMap>().tiles[here] == Tile::Stairs {
                let depth = world.resource::<GameMeta>().depth + 1;
                crate::audio::emit(world, crate::audio::Noise::Stairs);
                generate_level(world, depth);
                msg(
                    world,
                    format!("You descend to depth {depth}."),
                    Color::rgb(200, 180, 255),
                );
            } else {
                msg(world, "There are no stairs here.", Color::GREY);
            }
            false
        }
        Act::Help => {
            world
                .resource_mut::<NextState<GameState>>()
                .push(GameState::Help);
            false
        }
        Act::Quit => {
            world.send_event(AppExit);
            false
        }
        Act::Confirm | Act::Cancel => false,
    };
    if spent {
        end_player_turn(world);
    }
}

/// `Update` system for the inventory overlay: a letter selects, Esc closes.
pub fn inventory_input(world: &mut World) {
    let GameState::Inventory(mode) = *world.resource::<State<GameState>>().get() else {
        return;
    };
    let (chars, esc) = {
        let input = world.resource::<Input>();
        (
            input.typed_chars().collect::<Vec<char>>(),
            input.just_pressed(KeyCode::Esc),
        )
    };
    world.resource_mut::<ActionState<Act>>().take_first();
    if esc {
        world.resource_mut::<NextState<GameState>>().pop();
        return;
    }
    let Some(&c) = chars.first() else { return };
    let pack = items::backpack(world);
    let idx = (c as u32).wrapping_sub('a' as u32) as usize;
    let Some(&item) = pack.get(idx) else { return };
    world.resource_mut::<NextState<GameState>>().pop();
    let spent = match mode {
        InvMode::Drop => items::drop_item(world, item),
        InvMode::Use => items::use_item(world, item) == UseResult::Spent,
    };
    if spent {
        end_player_turn(world);
    }
}

/// `Update` system for scroll targeting.
pub fn targeting_input(world: &mut World) {
    let Some(act) = take_action(world) else {
        return;
    };
    let Some(mut t) = world.get_resource::<Targeting>().map(|t| *t) else {
        world.resource_mut::<NextState<GameState>>().pop();
        return;
    };
    match act {
        Act::Move(d) => {
            let next = t.cursor + d.offset();
            if world.resource::<DungeonMap>().rect().contains(next) {
                t.cursor = next;
                world.insert_resource(t);
            }
        }
        Act::Confirm => {
            if !items::valid_target(world, &t) {
                msg(world, "You can't target that.", Color::GREY);
                return;
            }
            world.resource_mut::<NextState<GameState>>().pop();
            world.remove_resource::<Targeting>();
            if items::apply_targeted(world, t) {
                end_player_turn(world);
            }
        }
        Act::Cancel => {
            world.remove_resource::<Targeting>();
            world.resource_mut::<NextState<GameState>>().pop();
        }
        _ => {}
    }
}

/// `Update` system for the help overlay: any key closes it.
pub fn help_input(world: &mut World) {
    world.resource_mut::<ActionState<Act>>().take_first();
    if world.resource::<Input>().any_key() {
        world.resource_mut::<NextState<GameState>>().pop();
    }
}

/// `Update` system for the main menu.
pub fn menu_input(world: &mut World) {
    let chars: Vec<char> = world.resource::<Input>().typed_chars().collect();
    match chars.first() {
        Some('n') => world
            .resource_mut::<NextState<GameState>>()
            .set(GameState::Playing),
        Some('q') => world.send_event(AppExit),
        _ => {}
    }
}

/// `Update` system for the death/victory screens: Enter returns to the menu.
pub fn end_screen_input(world: &mut World) {
    if world.resource::<Input>().just_pressed(KeyCode::Enter) {
        world
            .resource_mut::<NextState<GameState>>()
            .reset(GameState::MainMenu);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::new_game_world;
    use crate::spawn::{self, MonsterKind};

    fn clear_monsters(w: &mut World) {
        let ms: Vec<Entity> = w.query::<Entity>().with::<Monster>().iter().collect();
        for m in ms {
            w.resource_mut::<TurnOrder>().0.remove(m);
            w.despawn(m);
        }
    }

    #[test]
    fn awake_monster_approaches_and_attacks() {
        let mut w = new_game_world(5);
        clear_monsters(&mut w);
        let p = player_pos(&w);
        // find a floor tile 3 steps away that the player can see
        let map = w.resource::<DungeonMap>().clone();
        let spot = map
            .visible
            .iter()
            .filter(|(q, v)| **v && map.is_walkable(*q) && q.chebyshev(p) == 3)
            .map(|(q, _)| q)
            .next()
            .expect("a visible floor tile 3 away");
        let g = spawn::monster(&mut w, MonsterKind::Goblin, spot);
        let start = w.get::<Position>(g).unwrap().0.chebyshev(p);
        // A monster spawned mid-turn ties with the player on energy; ties go to the
        // earlier-registered actor (the player), so it first acts on the following turn.
        end_player_turn(&mut w);
        assert_eq!(w.get::<Position>(g).unwrap().0.chebyshev(p), start);
        end_player_turn(&mut w); // wakes, then moves
        let d1 = w.get::<Position>(g).unwrap().0.chebyshev(p);
        assert!(w.get::<Ai>(g).unwrap().awake);
        assert!(d1 < start, "goblin should close in ({start} -> {d1})");
        for _ in 0..5 {
            end_player_turn(&mut w);
        }
        assert_eq!(w.get::<Position>(g).unwrap().0.chebyshev(p), 1);
        let s = *w.get::<Stats>(player(&w)).unwrap();
        assert!(
            s.hp < s.max_hp
                || w.resource::<crate::log::GameLog>()
                    .last()
                    .unwrap()
                    .contains("no damage")
        );
    }

    #[test]
    fn sleeping_monster_out_of_view_stays_put() {
        let mut w = new_game_world(5);
        clear_monsters(&mut w);
        let map = w.resource::<DungeonMap>().clone();
        let far = map
            .tiles
            .iter()
            .find(|(q, _)| map.is_walkable(*q) && !map.is_visible(*q))
            .map(|(q, _)| q)
            .unwrap();
        let g = spawn::monster(&mut w, MonsterKind::Goblin, far);
        end_player_turn(&mut w);
        assert_eq!(w.get::<Position>(g).unwrap().0, far);
        assert!(!w.get::<Ai>(g).unwrap().awake);
    }

    #[test]
    fn confused_monster_wanders_then_recovers() {
        let mut w = new_game_world(5);
        clear_monsters(&mut w);
        let p = player_pos(&w);
        let spot = p + Dir::ALL
            .iter()
            .map(|d| d.offset())
            .find(|o| {
                let q = p + *o;
                w.resource::<DungeonMap>().is_walkable(q)
            })
            .unwrap();
        let g = spawn::monster(&mut w, MonsterKind::Goblin, spot);
        w.insert_one(g, Confused { turns: 2 });
        let hp = w.get::<Stats>(player(&w)).unwrap().hp;
        end_player_turn(&mut w); // the goblin's first action comes next turn (energy tie)
        end_player_turn(&mut w);
        assert!(w.has::<Confused>(g), "one confused turn left");
        end_player_turn(&mut w);
        assert!(!w.has::<Confused>(g));
        assert_eq!(
            w.get::<Stats>(player(&w)).unwrap().hp,
            hp,
            "confused monsters don't attack"
        );
    }

    #[test]
    fn fast_monsters_act_twice() {
        let mut w = new_game_world(5);
        clear_monsters(&mut w);
        let map = w.resource::<DungeonMap>().clone();
        let far = map
            .tiles
            .iter()
            .find(|(q, _)| map.is_walkable(*q) && !map.is_visible(*q))
            .map(|(q, _)| q)
            .unwrap();
        let bat = spawn::monster(&mut w, MonsterKind::Bat, far);
        let before = w.resource::<TurnOrder>().0.ticks();
        end_player_turn(&mut w);
        // one player action = 10 ticks; the bat (speed 20) gets two actions in that time
        assert_eq!(w.resource::<TurnOrder>().0.ticks() - before, 10);
        assert!(w.resource::<TurnOrder>().0.energy(bat).unwrap() >= 0);
    }
}
