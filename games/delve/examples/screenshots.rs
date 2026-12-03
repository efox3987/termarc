//! Render the README screenshots of Delve as SVG into `docs/screenshots/`.
//!
//! Run with `cargo run -p delve --example screenshots` (or `scripts/screenshots.sh` for every
//! game). Each scene is played through the real app on the headless backend: an explorer bot
//! walks the dungeon, fights and loots until the frame is worth a picture.

use delve::components::{Item, Monster, Player, Position, Stats};
use delve::map::{DungeonMap, player_pos};
use delve::spawn::{self, ItemKind, MonsterKind};
use delve::state::GameState;
use std::path::PathBuf;
use termarc::prelude::*;
use termarc::render::svg::SvgOptions;

fn out_dir() -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/screenshots");
    std::fs::create_dir_all(&dir).expect("create docs/screenshots");
    dir
}

fn save(app: &App, name: &str) {
    let frame = app
        .backend::<HeadlessBackend>()
        .expect("headless")
        .last_frame()
        .clone();
    let path = out_dir().join(format!("{name}.svg"));
    std::fs::write(&path, frame.to_svg(&SvgOptions::default())).expect("write screenshot");
    println!("{}\n{}", path.display(), app.screen().unwrap_or_default());
}

fn new_game(seed: u64) -> App {
    let mut app = delve::configure(App::headless(80, 30), seed);
    app.step().expect("step");
    press(&mut app, KeyEvent::char('n'));
    app
}

fn press(app: &mut App, key: KeyEvent) {
    app.press(key);
    app.step().expect("step");
}

fn state(app: &App) -> GameState {
    *app.world().resource::<State<GameState>>().get()
}

/// The explorer's next key: fight what it sees, pick up what it stands on, else head for the
/// nearest unexplored edge of the map.
fn explore_key(app: &App) -> Option<KeyEvent> {
    let w = app.world();
    let me = player_pos(w);
    let map = w.resource::<DungeonMap>();
    if w.query::<&Position>()
        .with::<Item>()
        .iter()
        .any(|p| p.0 == me)
    {
        return Some(KeyEvent::char('g'));
    }
    let visible = |p: &Point| map.is_visible(*p);
    let mut goals: Vec<Point> = w
        .query::<&Position>()
        .with::<Monster>()
        .iter()
        .map(|p| p.0)
        .filter(visible)
        .collect();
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
    let step = dm.downhill(me, |_| true)?;
    let dir = Dir::from_offset(step - me)?;
    Some(KeyEvent::char(match dir {
        Dir::N => 'k',
        Dir::S => 'j',
        Dir::W => 'h',
        Dir::E => 'l',
        Dir::NW => 'y',
        Dir::NE => 'u',
        Dir::SW => 'b',
        Dir::SE => 'n',
    }))
}

/// Mid-fight in a well-explored level: monsters in view, the player hurt, the log busy.
fn dungeon() {
    for seed in 1..200u64 {
        let mut app = new_game(seed);
        for turn in 0..400 {
            if state(&app) != GameState::Playing {
                break;
            }
            let Some(key) = explore_key(&app) else { break };
            press(&mut app, key);
            let w = app.world();
            let map = w.resource::<DungeonMap>();
            let explored = map.revealed.count(|v| *v);
            let in_view = w
                .query::<&Position>()
                .with::<Monster>()
                .iter()
                .filter(|p| map.is_visible(p.0))
                .count();
            let hurt = w
                .query::<&Stats>()
                .with::<Player>()
                .single()
                .is_some_and(|s| s.hp < s.max_hp && s.hp * 2 > s.max_hp);
            if turn > 60 && explored > 700 && in_view >= 2 && hurt {
                save(&app, "delve-dungeon");
                return;
            }
        }
    }
    panic!("no seed gave a good dungeon scene");
}

/// Aiming a fireball at a troll: the targeting cursor and the blast radius drawn over the map.
fn targeting() {
    let mut app = new_game(11);
    let p = player_pos(app.world());
    let w = app.world_mut();
    let monsters: Vec<Entity> = w.query::<Entity>().with::<Monster>().iter().collect();
    for m in monsters {
        w.resource_mut::<delve::TurnOrder>().0.remove(m);
        w.despawn(m);
    }
    let map = w.resource::<DungeonMap>().clone();
    let spot = map
        .visible
        .iter()
        .filter(|(q, v)| **v && map.is_walkable(*q) && q.chebyshev(p) >= 3 && q.chebyshev(p) <= 5)
        .map(|(q, _)| q)
        .next()
        .expect("visible floor 3-5 away");
    spawn::monster(w, MonsterKind::Troll, spot);
    spawn::item(w, ItemKind::FireballScroll, p);
    for c in "gia".chars() {
        press(&mut app, KeyEvent::char(c));
    }
    assert_eq!(state(&app), GameState::Targeting);
    save(&app, "delve-targeting");
}

fn main() {
    dungeon();
    targeting();
}
