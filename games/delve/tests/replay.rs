//! Scripted replays through the real app on a headless 80x30 backend.
#![allow(missing_docs)]

use delve::components::*;
use delve::map::{player, player_pos};
use delve::spawn::{self, ItemKind, MonsterKind};
use delve::state::GameState;
use delve::{GameMeta, configure};
use termarc::prelude::*;

fn app(seed: u64) -> App {
    let mut a = configure(App::headless(80, 30), seed);
    a.step().unwrap();
    a
}

fn keys(app: &mut App, s: &str) {
    for c in s.chars() {
        app.press(c);
        app.step().unwrap();
    }
}

fn key(app: &mut App, k: impl Into<KeyEvent>) {
    app.press(k);
    app.step().unwrap();
}

fn state(app: &App) -> GameState {
    *app.world().resource::<State<GameState>>().get()
}

#[test]
fn menu_and_new_game() {
    let mut a = app(7);
    assert_eq!(state(&a), GameState::MainMenu);
    insta::assert_snapshot!("menu", a.screen().unwrap());
    keys(&mut a, "n");
    assert_eq!(state(&a), GameState::Playing);
    insta::assert_snapshot!("new_game", a.screen().unwrap());
}

#[test]
fn walking_reveals_map_and_counts_turns() {
    let mut a = app(7);
    keys(&mut a, "n");
    let start = player_pos(a.world());
    let revealed_before = a
        .world()
        .resource::<delve::map::DungeonMap>()
        .revealed
        .count(|v| *v);
    keys(&mut a, "llllllljjjj");
    let w = a.world();
    assert_ne!(player_pos(w), start);
    assert!(w.resource::<GameMeta>().turns > 0);
    assert!(
        w.resource::<delve::map::DungeonMap>()
            .revealed
            .count(|v| *v)
            >= revealed_before
    );
    insta::assert_snapshot!("after_walk", a.screen().unwrap());
}

#[test]
fn help_overlay_and_close() {
    let mut a = app(7);
    keys(&mut a, "n?");
    assert_eq!(state(&a), GameState::Help);
    insta::assert_snapshot!("help", a.screen().unwrap());
    keys(&mut a, "x");
    assert_eq!(state(&a), GameState::Playing);
}

#[test]
fn inventory_use_and_drop_flow() {
    let mut a = app(7);
    keys(&mut a, "n");
    keys(&mut a, "i");
    assert_eq!(
        state(&a),
        GameState::Playing,
        "empty pack: inventory doesn't open"
    );
    let at = player_pos(a.world());
    let w = a.world_mut();
    spawn::item(w, ItemKind::HealthPotion, at);
    spawn::item(w, ItemKind::Dagger, at);
    keys(&mut a, "gg");
    keys(&mut a, "i");
    assert_eq!(state(&a), GameState::Inventory(delve::state::InvMode::Use));
    insta::assert_snapshot!("inventory", a.screen().unwrap());
    keys(&mut a, "b"); // equip dagger
    assert_eq!(state(&a), GameState::Playing);
    assert_eq!(a.world().query::<&Equipped>().count(), 1);
    keys(&mut a, "d");
    key(&mut a, KeyCode::Esc);
    assert_eq!(state(&a), GameState::Playing);
    keys(&mut a, "da");
    assert_eq!(delve::items::backpack(a.world()).len(), 1);
}

#[test]
fn fireball_targeting_flow() {
    let mut a = app(11);
    keys(&mut a, "n");
    let p = player_pos(a.world());
    let w = a.world_mut();
    let ms: Vec<Entity> = w.query::<Entity>().with::<Monster>().iter().collect();
    for m in ms {
        w.resource_mut::<delve::TurnOrder>().0.remove(m);
        w.despawn(m);
    }
    let map = w.resource::<delve::map::DungeonMap>().clone();
    let spot = map
        .visible
        .iter()
        .filter(|(q, v)| **v && map.is_walkable(*q) && q.chebyshev(p) >= 3 && q.chebyshev(p) <= 5)
        .map(|(q, _)| q)
        .next()
        .expect("visible floor 3-5 away");
    let troll = spawn::monster(w, MonsterKind::Troll, spot);
    spawn::item(w, ItemKind::FireballScroll, p);
    keys(&mut a, "gia");
    assert_eq!(state(&a), GameState::Targeting);
    insta::assert_snapshot!("targeting", a.screen().unwrap());
    key(&mut a, KeyCode::Enter);
    assert_eq!(state(&a), GameState::Playing);
    let hp = a.world().get::<Stats>(troll).map(|s| s.hp);
    assert_eq!(hp, Some(24 - 12));
    assert!(delve::items::backpack(a.world()).is_empty());
}

#[test]
fn death_screen_and_back_to_menu() {
    let mut a = app(3);
    keys(&mut a, "n");
    let w = a.world_mut();
    let pl = player(w);
    w.get_mut::<Stats>(pl).unwrap().hp = 1;
    w.get_mut::<Stats>(pl).unwrap().defense = 0;
    let p = player_pos(w);
    let map = w.resource::<delve::map::DungeonMap>().clone();
    let adj = p
        .neighbors8()
        .into_iter()
        .find(|q| map.is_walkable(*q) && delve::map::blocker_at(w, *q).is_none())
        .unwrap();
    let t = spawn::monster(w, MonsterKind::Troll, adj);
    w.get_mut::<Ai>(t).unwrap().awake = true;
    for _ in 0..10 {
        if state(&a) == GameState::Dead {
            break;
        }
        keys(&mut a, ".");
    }
    assert_eq!(state(&a), GameState::Dead);
    assert_eq!(
        a.world().resource::<State<GameState>>().stack(),
        [GameState::Playing, GameState::Dead]
    );
    let screen = a.screen().unwrap();
    assert!(
        screen.contains("You died") && screen.contains("Press Enter"),
        "{screen}"
    );
    keys(&mut a, "l"); // ignored on the death screen
    assert_eq!(state(&a), GameState::Dead);
    key(&mut a, KeyCode::Enter);
    assert_eq!(
        a.world().resource::<State<GameState>>().stack(),
        [GameState::MainMenu]
    );
    assert!(
        a.screen().unwrap().contains("seed 4"),
        "next game uses the next seed"
    );
    keys(&mut a, "n");
    assert_eq!(state(&a), GameState::Playing);
    assert_eq!(a.world().resource::<GameMeta>().seed, 4);
}

#[test]
fn descend_and_win() {
    let mut a = app(5);
    keys(&mut a, "n");
    for depth in 2..=delve::MAX_DEPTH {
        let stairs = {
            let map = a.world().resource::<delve::map::DungeonMap>();
            map.tiles
                .iter()
                .find(|(_, t)| **t == delve::map::Tile::Stairs)
                .map(|(p, _)| p)
                .unwrap()
        };
        let pl = player(a.world());
        a.world_mut().get_mut::<Position>(pl).unwrap().0 = stairs;
        keys(&mut a, ">");
        assert_eq!(a.world().resource::<GameMeta>().depth, depth);
    }
    let amulet_pos = a
        .world()
        .query::<&Position>()
        .with::<Amulet>()
        .single()
        .unwrap()
        .0;
    let pl = player(a.world());
    a.world_mut().get_mut::<Position>(pl).unwrap().0 = amulet_pos;
    keys(&mut a, "g");
    assert_eq!(state(&a), GameState::Victory);
    assert!(a.screen().unwrap().contains("Victory!"));
}

#[test]
fn same_seed_same_inputs_same_screen() {
    let script = "nllllljjjjhhhhkkkkyyuubbnn.....gi";
    let run = || {
        let mut a = app(99);
        keys(&mut a, script);
        a.screen().unwrap()
    };
    assert_eq!(run(), run());
}

#[test]
fn quit_key_exits() {
    let mut a = app(1);
    keys(&mut a, "nQ");
    assert!(a.should_exit());
}
