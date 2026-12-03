//! Randomized soak test: many seeds × many random-but-plausible key presses through the
//! real app, checking game invariants after every single frame.
#![allow(missing_docs)]

use delve::components::*;
use delve::map::DungeonMap;
use delve::state::GameState;
use delve::{TurnOrder, configure};
use std::collections::HashSet;
use termarc::prelude::*;

const KEYS: &[(&str, u32)] = &[
    ("hjklyubn", 60),
    (".", 6),
    ("g", 6),
    ("i", 4),
    ("d", 2),
    ("abc", 6),
    (">", 3),
    ("?", 1),
    ("f", 2),
    ("n", 2),
];

fn random_key(rng: &mut Rng) -> KeyEvent {
    if rng.chance(0.05) {
        return KeyEvent::new(if rng.chance(0.5) {
            KeyCode::Esc
        } else {
            KeyCode::Enter
        });
    }
    let weights: Vec<u32> = KEYS.iter().map(|(_, w)| *w).collect();
    let group: Vec<char> = KEYS[rng.weighted_index(&weights).unwrap()]
        .0
        .chars()
        .collect();
    KeyEvent::char(*rng.choose(&group).unwrap())
}

fn dir_key(d: Dir) -> KeyEvent {
    KeyEvent::char(match d {
        Dir::N => 'k',
        Dir::S => 'j',
        Dir::W => 'h',
        Dir::E => 'l',
        Dir::NW => 'y',
        Dir::NE => 'u',
        Dir::SW => 'b',
        Dir::SE => 'n',
    })
}

/// A goal-seeking random agent: explores, fights, loots, uses items and descends, with a
/// dose of pure randomness. Its keys still go through the real input pipeline.
fn agent_key(app: &App, rng: &mut Rng) -> KeyEvent {
    let w = app.world();
    let st = *w.resource::<State<GameState>>().get();
    match st {
        GameState::MainMenu => return KeyEvent::char('n'),
        GameState::Dead | GameState::Victory => return KeyEvent::new(KeyCode::Enter),
        GameState::Help => return KeyEvent::char('x'),
        GameState::Targeting => {
            return if rng.chance(0.8) {
                KeyEvent::new(KeyCode::Enter)
            } else {
                random_key(rng)
            };
        }
        GameState::Inventory(_) => {
            let n = delve::items::backpack(w).len().max(1);
            return if rng.chance(0.85) {
                KeyEvent::char((b'a' + rng.index(n) as u8) as char)
            } else {
                KeyEvent::new(KeyCode::Esc)
            };
        }
        GameState::Playing => {}
    }
    if rng.chance(0.15) {
        return random_key(rng);
    }
    let me = delve::map::player_pos(w);
    let map = w.resource::<DungeonMap>();
    if map.tiles[me] == delve::map::Tile::Stairs && rng.chance(0.8) {
        return KeyEvent::char('>');
    }
    if w.query::<&Position>()
        .with::<Item>()
        .iter()
        .any(|p| p.0 == me)
    {
        return KeyEvent::char('g');
    }
    let pack = delve::items::backpack(w).len();
    let hurt = w
        .query::<&Stats>()
        .with::<Player>()
        .single()
        .is_some_and(|s| s.hp * 2 < s.max_hp);
    if pack > 0 && (rng.chance(0.08) || (hurt && rng.chance(0.4))) {
        return KeyEvent::char(if rng.chance(0.9) { 'i' } else { 'd' });
    }
    // goals: visible monsters, then visible items, then stairs, then the unexplored frontier
    let visible = |p: &Point| map.is_visible(*p);
    let mut goals: Vec<Point> = w
        .query::<&Position>()
        .with::<Monster>()
        .iter()
        .map(|p| p.0)
        .filter(visible)
        .collect();
    if goals.is_empty() {
        goals = w
            .query::<&Position>()
            .with::<Item>()
            .iter()
            .map(|p| p.0)
            .filter(visible)
            .collect();
    }
    if goals.is_empty() {
        goals = map
            .tiles
            .iter()
            .filter(|(p, t)| **t == delve::map::Tile::Stairs && map.revealed[*p])
            .map(|(p, _)| p)
            .collect();
    }
    if goals.is_empty() {
        goals = map
            .tiles
            .iter()
            .filter(|(p, _)| {
                map.revealed[*p]
                    && map.is_walkable(*p)
                    && p.neighbors8()
                        .iter()
                        .any(|n| map.revealed.get(*n) == Some(&false))
            })
            .map(|(p, _)| p)
            .collect();
    }
    let dm = DijkstraMap::new(
        map.tiles.width(),
        map.tiles.height(),
        &goals,
        |p| map.is_walkable(p),
        true,
    );
    match dm
        .downhill(me, |_| true)
        .and_then(|n| Dir::from_offset(n - me))
    {
        Some(d) => dir_key(d),
        None => random_key(rng),
    }
}

fn check_invariants(app: &App, ctx: &str) {
    let w = app.world();
    let st = w.resource::<State<GameState>>().clone();
    if !st.contains(&GameState::Playing) {
        return;
    }
    let map = w.resource::<DungeonMap>();
    let players: Vec<Entity> = w.query::<Entity>().with::<Player>().iter().collect();
    assert_eq!(players.len(), 1, "{ctx}: exactly one player");
    let pl = players[0];

    let mut blocked = HashSet::new();
    for (e, pos, blocks) in w.query::<(Entity, &Position, Option<&BlocksTile>)>().iter() {
        assert!(
            map.is_walkable(pos.0),
            "{ctx}: {e:?} inside a wall at {:?}",
            pos.0
        );
        if blocks.is_some() {
            assert!(blocked.insert(pos.0), "{ctx}: two blockers on {:?}", pos.0);
        }
    }
    for (e, s) in w.query::<(Entity, &Stats)>().iter() {
        assert!(
            s.hp <= s.max_hp,
            "{ctx}: {e:?} hp {} > max {}",
            s.hp,
            s.max_hp
        );
        assert!(s.hp >= 0, "{ctx}: negative hp");
        if e != pl {
            assert!(s.hp > 0, "{ctx}: dead monster {e:?} still around");
        }
    }
    let dead = w.get::<Stats>(pl).unwrap().hp == 0;
    assert_eq!(
        dead,
        st.contains(&GameState::Dead),
        "{ctx}: death state matches hp"
    );
    for (e, _) in w.query::<(Entity, &InBackpack)>().iter() {
        assert!(
            !w.has::<Position>(e),
            "{ctx}: packed item {e:?} also on the floor"
        );
    }
    for e in w.query::<Entity>().with::<Equipped>().iter() {
        assert!(
            w.has::<InBackpack>(e),
            "{ctx}: equipped item {e:?} not in pack"
        );
    }
    let mut slots = HashSet::new();
    for eq in w.query::<&Equippable>().with::<Equipped>().iter() {
        assert!(
            slots.insert(eq.slot),
            "{ctx}: two items equipped in {:?}",
            eq.slot
        );
    }
    let order = w.resource::<TurnOrder>();
    assert!(order.0.contains(pl), "{ctx}: player not scheduled");
    for m in w.query::<Entity>().with::<Monster>().iter() {
        assert!(order.0.contains(m), "{ctx}: monster {m:?} not scheduled");
    }
    assert_eq!(
        order.0.len(),
        1 + w.query::<&Monster>().count(),
        "{ctx}: stale actors in scheduler"
    );
    assert!(map.is_visible(w.query::<&Position>().with::<Player>().single().unwrap().0));
}

#[derive(Default, Debug)]
struct Coverage {
    frames: usize,
    deaths: usize,
    victories: usize,
    max_depth: i32,
    inventory_opened: usize,
    targeting: usize,
    items_used_or_dropped: usize,
    kills: usize,
}

fn soak(seeds: std::ops::Range<u64>, steps: usize) -> Coverage {
    let mut cov = Coverage::default();
    for seed in seeds {
        let mut app = configure(App::headless(80, 30), seed);
        let mut rng = Rng::seed_from_u64(seed ^ 0xDEAD_BEEF);
        app.step().unwrap();
        app.press('n');
        app.step().unwrap();
        let (mut prev_end, mut prev_msg) = (false, String::new());
        for i in 0..steps {
            let k = agent_key(&app, &mut rng);
            app.press(k);
            app.step()
                .unwrap_or_else(|e| panic!("seed {seed} step {i}: {e}"));
            check_invariants(&app, &format!("seed {seed} step {i} key {k}"));
            cov.frames += 1;
            let w = app.world();
            match *w.resource::<State<GameState>>().get() {
                GameState::Dead if !prev_end => cov.deaths += 1,
                GameState::Victory if !prev_end => cov.victories += 1,
                GameState::Inventory(_) => cov.inventory_opened += 1,
                GameState::Targeting => cov.targeting += 1,
                _ => {}
            }
            prev_end = matches!(
                *w.resource::<State<GameState>>().get(),
                GameState::Dead | GameState::Victory
            );
            if let Some(meta) = w.get_resource::<delve::GameMeta>() {
                cov.max_depth = cov.max_depth.max(meta.depth);
            }
            if let Some(log) = w.get_resource::<delve::log::GameLog>() {
                let last = log.last().unwrap_or_default();
                if last != prev_msg {
                    if last.contains("dies.") {
                        cov.kills += 1;
                    }
                    if last.contains("You drop")
                        || last.contains("You drink")
                        || last.contains("You equip")
                        || last.contains("lightning")
                        || last.contains("explodes")
                    {
                        cov.items_used_or_dropped += 1;
                    }
                    prev_msg = last;
                }
            }
            if app.should_exit() {
                break;
            }
        }
    }
    eprintln!("soak coverage: {cov:?}");
    cov
}

#[test]
fn soak_quick() {
    let cov = soak(0..8, 400);
    // make sure the random walk actually exercises the game
    assert!(cov.kills > 0, "{cov:?}");
    assert!(cov.inventory_opened > 0, "{cov:?}");
    assert!(cov.items_used_or_dropped > 0, "{cov:?}");
    assert!(cov.max_depth >= 2, "{cov:?}");
}

/// The full soak from the plan (50 seeds × 2000 inputs). Run with
/// `cargo test --release -p delve --test soak -- --ignored`.
#[test]
#[ignore]
fn soak_full() {
    let cov = soak(0..50, 2000);
    assert!(cov.deaths > 0, "{cov:?}");
    assert!(cov.max_depth >= 4, "{cov:?}");
    assert!(cov.targeting > 0, "{cov:?}");
}
