//! Delve's sound: every action is heard once, placed beside the player, over an ambience
//! that deepens with depth.
#![allow(missing_docs)]

use std::sync::{Arc, Mutex};

use delve::audio::{SoundBank, ambience};
use delve::components::*;
use delve::map::{DungeonMap, player_pos};
use delve::spawn::{self, ItemKind, MonsterKind};
use delve::state::GameState;
use termarc::audio::{AudioPlugin, Capture, Captured, Command, Params, analysis};
use termarc::prelude::*;

fn game() -> (App, Arc<Mutex<Captured>>) {
    let cap = Capture::new(48_000);
    let heard = cap.handle();
    let mut app = delve::configure(App::headless(80, 30).with_plugin(AudioPlugin::new(cap)), 7);
    app.step().unwrap();
    key(&mut app, 'n');
    (app, heard)
}

fn key(app: &mut App, k: impl Into<KeyEvent>) {
    app.press(k);
    app.step().unwrap();
}

fn count(h: &Arc<Mutex<Captured>>, name: &str) -> usize {
    h.lock()
        .unwrap()
        .played()
        .iter()
        .filter(|n| **n == name)
        .count()
}

fn plays_of(h: &Arc<Mutex<Captured>>, name: &str) -> Vec<Params> {
    h.lock()
        .unwrap()
        .log
        .iter()
        .filter_map(|l| match &l.command {
            Command::Play { sound, params, .. } if sound.name() == name => Some(*params),
            _ => None,
        })
        .collect()
}

/// An open floor cell beside the player, and the key that moves there.
fn open_side(app: &App) -> (Point, char) {
    let w = app.world();
    let me = player_pos(w);
    let map = w.resource::<DungeonMap>();
    for (d, k) in [
        (Point::new(1, 0), 'l'),
        (Point::new(-1, 0), 'h'),
        (Point::new(0, 1), 'j'),
        (Point::new(0, -1), 'k'),
    ] {
        let p = me + d;
        let free = !w.query::<&Position>().iter().any(|q| q.0 == p);
        if map.is_walkable(p) && free {
            return (p, k);
        }
    }
    panic!("the player is boxed in");
}

#[test]
fn every_sound_renders_cleanly() {
    let bank = SoundBank::new(48_000);
    for name in bank.names() {
        for k in 0..4 {
            let s = bank.get(name, k);
            assert!(analysis::peak(s.samples()) <= 1.0, "{name} clips");
            assert!(analysis::rms(s.samples()) > 0.01, "{name} is silent");
        }
    }
}

#[test]
fn the_ambience_deepens_with_depth() {
    let mut last = ambience(1);
    for d in 2..=10 {
        let a = ambience(d);
        assert!(a.0 < last.0 && a.1 > last.1, "depth {d}: {a:?}");
        last = a;
    }
    let (app, heard) = game();
    assert_eq!(count(&heard, "start"), 1);
    assert_eq!(count(&heard, "drone"), 1);
    drop(app);
}

#[test]
fn a_step_is_one_footstep() {
    let (mut app, heard) = game();
    let (_, k) = open_side(&app);
    key(&mut app, k);
    assert_eq!(count(&heard, "step"), 1);
    // walking into a wall is no step
    let me = player_pos(app.world());
    let map = app.world().resource::<DungeonMap>().clone();
    let blocked = [('l', 1, 0), ('h', -1, 0), ('j', 0, 1), ('k', 0, -1)]
        .into_iter()
        .find(|(_, x, y)| !map.is_walkable(me + Point::new(*x, *y)));
    if let Some((k, _, _)) = blocked {
        key(&mut app, k);
        assert_eq!(count(&heard, "step"), 1);
    }
}

#[test]
fn fighting_is_heard_where_it_happens() {
    let (mut app, heard) = game();
    let (at, k) = open_side(&app);
    let goblin = spawn::monster(app.world_mut(), MonsterKind::Goblin, at);
    let mut blows = 0;
    while app.world().is_alive(goblin) && blows < 40 {
        key(&mut app, k);
        blows += 1;
    }
    assert!(!app.world().is_alive(goblin), "the goblin died");
    let hits = plays_of(&heard, "hit").len() + plays_of(&heard, "clink").len();
    assert!(
        hits >= blows,
        "a blow sound for each of the player's {blows} blows: {hits}"
    );
    let death = plays_of(&heard, "death");
    assert_eq!(death.len(), 1);
    let sp = death[0].spatial.unwrap();
    assert_eq!(sp.pos, Vec2::new(at.x as f32 + 0.5, at.y as f32 + 0.5));
    // placed beside the player: a blow to the right pans right
    if k == 'l' {
        let me = player_pos(app.world());
        let l = termarc::audio::Listener::screen(
            Vec2::new(me.x as f32 + 0.5, me.y as f32 + 0.5),
            -std::f32::consts::FRAC_PI_2,
        );
        assert!(termarc::audio::spatial::gain_and_pan(&l, &sp).1 > 0.3);
    }
}

#[test]
fn items_are_heard_once() {
    let (mut app, heard) = game();
    let me = player_pos(app.world());
    spawn::item(app.world_mut(), ItemKind::HealthPotion, me);
    key(&mut app, 'g');
    assert_eq!(count(&heard, "pickup"), 1);
    // hurt, then drink it
    for s in app.world().query::<&mut Stats>().with::<Player>().iter() {
        s.hp = 1;
    }
    key(&mut app, 'i');
    assert!(matches!(
        app.world().resource::<State<GameState>>().get(),
        GameState::Inventory(_)
    ));
    key(&mut app, 'a');
    assert_eq!(count(&heard, "potion"), 1);
}

#[test]
fn death_plays_its_sting() {
    let (mut app, heard) = game();
    let pl = delve::map::player(app.world());
    delve::combat::kill(app.world_mut(), pl, None);
    app.step().unwrap();
    assert_eq!(
        *app.world().resource::<State<GameState>>().get(),
        GameState::Dead
    );
    assert_eq!(count(&heard, "dead"), 1);
}

#[test]
fn sound_never_changes_the_game() {
    let run = |sound: bool| {
        let base = App::headless(80, 30);
        let base = if sound {
            base.with_plugin(AudioPlugin::new(Capture::new(48_000)))
        } else {
            base
        };
        let mut app = delve::configure(base, 11);
        app.step().unwrap();
        key(&mut app, 'n');
        let mut rng = Rng::seed_from_u64(5);
        let keys = ['h', 'j', 'k', 'l', 'y', 'u', 'b', 'n', 'g', '.', '>'];
        let mut sums = Vec::new();
        for _ in 0..400 {
            if *app.world().resource::<State<GameState>>().get() != GameState::Playing {
                key(&mut app, KeyCode::Esc);
            }
            key(&mut app, *rng.choose(&keys).unwrap());
            sums.push(delve::checksum(app.world()));
        }
        sums
    };
    assert_eq!(run(true), run(false));
}
