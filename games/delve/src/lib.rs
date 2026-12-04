//! # Delve
//!
//! A small roguelike built on the termarc engine: procedurally generated levels, field of
//! view with memory, energy-based turns, melee and spell combat, items and equipment,
//! experience levels, and five depths ending with the Amulet of the Deep.
//!
//! All game logic lives in this library so it can be tested headlessly; `main.rs` only picks
//! the terminal backend.

pub mod audio;
pub mod combat;
pub mod components;
pub mod items;
pub mod lighting;
pub mod log;
pub mod map;
pub mod spawn;
pub mod state;
pub mod turn;
pub mod ui;

use crate::log::GameLog;
use crate::state::{Act, GameState};
use termarc::prelude::*;

/// The deepest level (holds the amulet).
pub const MAX_DEPTH: i32 = 5;

/// Whose turn it is.
#[derive(Default, Clone, Debug)]
pub struct TurnOrder(pub EnergyScheduler<Entity>);

/// An in-progress scroll targeting.
#[derive(Clone, Copy, Debug)]
pub struct Targeting {
    /// The scroll being read.
    pub item: Entity,
    /// Max distance from the player.
    pub range: i32,
    /// Blast radius (0 = single cell).
    pub radius: i32,
    /// Currently selected cell.
    pub cursor: Point,
}

/// Facts about the current run.
#[derive(Clone, Copy, Debug, Default)]
pub struct GameMeta {
    /// Seed of this run.
    pub seed: u64,
    /// Current depth.
    pub depth: i32,
    /// Player turns taken.
    pub turns: u64,
    /// Items picked up (orders the backpack).
    pub pickups: u64,
}

/// Seed for the next game; each new game from the menu uses the next seed.
#[derive(Clone, Copy, Debug)]
pub struct GameConfig {
    /// Base seed.
    pub seed: u64,
    /// Games started so far.
    pub games: u64,
}

/// Start a fresh run with `seed`: clears the world and generates depth 1.
pub fn start_game(world: &mut World, seed: u64) {
    world.clear_entities();
    world.remove_resource::<Targeting>();
    world.insert_resource(Rng::seed_from_u64(seed));
    world.insert_resource(GameLog::default());
    world.insert_resource(GameMeta {
        seed,
        depth: 1,
        turns: 0,
        pickups: 0,
    });
    world.insert_resource(TurnOrder::default());
    world.insert_resource(map::DungeonMap::new(1));
    spawn::player(world, Point::ZERO);
    map::generate_level(world, 1);
    crate::log::msg(
        world,
        "Welcome to Delve! Find the Amulet of the Deep on depth 5. Press ? for help.",
        Color::rgb(255, 200, 90),
    );
}

fn new_game(world: &mut World) {
    let seed = {
        let mut cfg = world.resource_mut::<GameConfig>();
        let s = cfg.seed.wrapping_add(cfg.games);
        cfg.games += 1;
        s
    };
    start_game(world, seed);
}

/// A bare world with a game in progress (no `App`) — for unit tests.
#[doc(hidden)]
pub fn new_game_world(seed: u64) -> World {
    let mut w = World::new();
    w.insert_resource(NextState::<GameState>::default());
    w.insert_resource(ActionState::<Act>::default());
    w.add_event::<AppExit>();
    start_game(&mut w, seed);
    w
}

fn in_inventory(w: &World) -> bool {
    matches!(
        w.resource::<State<GameState>>().get(),
        GameState::Inventory(_)
    )
}

fn at_end_screen(w: &World) -> bool {
    matches!(
        w.resource::<State<GameState>>().get(),
        GameState::Dead | GameState::Victory
    )
}

/// A checksum of the gameplay state (for verifying replays): the run's progress plus every
/// creature's position and stats. Creatures are combined order-independently.
pub fn checksum(world: &World) -> u64 {
    use components::{Position, Stats};
    let meta = world
        .get_resource::<GameMeta>()
        .map(|m| *m)
        .unwrap_or_default();
    let mut creatures = 0u64;
    for (pos, stats) in world.query::<(&Position, &Stats)>().iter() {
        creatures = creatures.wrapping_add(
            StateHash::new()
                .i64(pos.0.x.into())
                .i64(pos.0.y.into())
                .i64(stats.hp.into())
                .i64(stats.max_hp.into())
                .i64(stats.power.into())
                .finish(),
        );
    }
    StateHash::new()
        .u64(meta.seed)
        .i64(meta.depth.into())
        .u64(meta.turns)
        .u64(meta.pickups)
        .u64(creatures)
        .finish()
}

/// Add Delve to an app (which must already have a backend).
pub fn configure(app: App, seed: u64) -> App {
    audio::install(app)
        .loop_mode(LoopMode::Reactive { max_wait: None })
        .checksum(checksum)
        .with_plugin(DefaultPlugins)
        .with_actions(state::actions())
        .with_resource(GameConfig { seed, games: 0 })
        .with_state(GameState::MainMenu)
        .with_system(OnEnter(GameState::Playing), new_game)
        // input, one handler per screen
        .with_system(
            Stage::Update,
            turn::menu_input.run_if(in_state(GameState::MainMenu)),
        )
        .with_system(
            Stage::Update,
            turn::player_input.run_if(in_state(GameState::Playing)),
        )
        .with_system(Stage::Update, turn::inventory_input.run_if(in_inventory))
        .with_system(
            Stage::Update,
            turn::targeting_input.run_if(in_state(GameState::Targeting)),
        )
        .with_system(
            Stage::Update,
            turn::help_input.run_if(in_state(GameState::Help)),
        )
        .with_system(Stage::Update, turn::end_screen_input.run_if(at_end_screen))
        // drawing: the dungeon stays visible under every overlay
        .with_system(
            Stage::Render,
            ui::draw_menu.run_if(in_state(GameState::MainMenu)),
        )
        .with_system(
            Stage::Render,
            ui::draw_game.run_if(state_in_stack(GameState::Playing)),
        )
        .with_system(Stage::Render, ui::draw_inventory.run_if(in_inventory))
        .with_system(
            Stage::Render,
            ui::draw_targeting.run_if(in_state(GameState::Targeting)),
        )
        .with_system(
            Stage::Render,
            ui::draw_help.run_if(in_state(GameState::Help)),
        )
        .with_system(Stage::Render, ui::draw_end.run_if(at_end_screen))
}
