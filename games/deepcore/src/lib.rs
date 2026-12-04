//! Deepcore: a first-person shooter set in a mining station sunk deep in the crust, overrun
//! by things that came out of the rock. Fight down through its decks and shut off the core.
//!
//! Everything is original: names, setting, creatures, weapons, procedurally generated
//! textures and hand-built decks. The 3D view is a termarc grid-world caster
//! (`DrawCmd::GridView`): half-blocks in a terminal, per-pixel with ray-traced lights on the
//! GPU. Gameplay runs at a fixed 60 Hz with seeded randomness, so `--record`/`--replay`
//! reproduce a run exactly on either renderer.

pub mod audio;
pub mod combat;
pub mod enemies;
pub mod game;
pub mod items;
pub mod level;
pub mod player;
pub mod progress;
pub mod sprites;
pub mod textures;
pub mod view;
pub mod world;

use termarc::prelude::*;
use termarc::render::raycast::TextureSet;

use crate::player::Player;
use crate::world::{Deck, Doors};

/// Game states.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GameState {
    /// The title screen.
    Title,
    /// Playing a deck.
    Playing,
    /// Paused.
    Paused,
    /// The player died.
    Dead,
    /// The deck is clear: its tally, then the next deck.
    DeckClear,
    /// Every deck is clear.
    Victory,
}

/// Actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Act {
    /// Move forward.
    Forward,
    /// Move back.
    Back,
    /// Step left.
    StrafeLeft,
    /// Step right.
    StrafeRight,
    /// Turn left.
    TurnLeft,
    /// Turn right.
    TurnRight,
    /// Look up.
    LookUp,
    /// Look down.
    LookDown,
    /// Fire.
    Fire,
    /// Pause / resume.
    Pause,
    /// Confirm.
    Confirm,
    /// Quit.
    Quit,
    /// Select a weapon slot (0-based).
    Weapon(u8),
    /// The next weapon.
    NextWeapon,
    /// Music on/off.
    Music,
}

/// Key bindings. In a window, the mouse also turns and looks, and the left button fires.
pub fn actions() -> ActionMap<Act> {
    ActionMap::new()
        .with('w', Act::Forward)
        .with(KeyCode::Up, Act::Forward)
        .with('s', Act::Back)
        .with(KeyCode::Down, Act::Back)
        .with('a', Act::StrafeLeft)
        .with(',', Act::StrafeLeft)
        .with('d', Act::StrafeRight)
        .with('.', Act::StrafeRight)
        .with(KeyCode::Left, Act::TurnLeft)
        .with('q', Act::TurnLeft)
        .with(KeyCode::Right, Act::TurnRight)
        .with('e', Act::TurnRight)
        .with('r', Act::LookUp)
        .with('v', Act::LookDown)
        .with(' ', Act::Fire)
        .with('f', Act::Fire)
        .with('p', Act::Pause)
        .with(KeyCode::Esc, Act::Pause)
        .with(KeyCode::Enter, Act::Confirm)
        .with('x', Act::Quit)
        .with('1', Act::Weapon(0))
        .with('2', Act::Weapon(1))
        .with('3', Act::Weapon(2))
        .with('4', Act::Weapon(3))
        .with(KeyCode::Tab, Act::NextWeapon)
        .with('z', Act::NextWeapon)
        .with('m', Act::Music)
}

/// What the player asked for this frame (a resource), read by the fixed-step systems.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Controls {
    /// Forward (+1) / back (-1).
    pub forward: f32,
    /// Right (+1) / left (-1).
    pub strafe: f32,
    /// Turn right (+1) / left (-1).
    pub turn: f32,
    /// Look up (+1) / down (-1).
    pub look: f32,
    /// Mouse motion not yet applied (pixels).
    pub mouse: (i32, i32),
    /// Fire held.
    pub fire: bool,
    /// The left mouse button is down.
    pub mouse_fire: bool,
}

/// Run settings (a resource).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GameConfig {
    /// Seed for everything random.
    pub seed: u64,
}

/// A message shown at the top of the screen (a resource).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Toast {
    /// The text.
    pub text: String,
    /// Seconds left.
    pub time: f32,
}

impl Toast {
    /// Show `text` for a few seconds.
    pub fn show(&mut self, text: impl Into<String>) {
        self.text = text.into();
        self.time = 2.5;
    }
}

/// Load deck `n` (1-based): world, doors, the player at the start.
pub fn load_deck(w: &mut World, n: usize) {
    load_level(w, level::deck(n), n);
}

/// Load a parsed level as deck `n` (tests use their own maps).
pub fn load_level(w: &mut World, level: level::Level, n: usize) {
    let world = world::build(&level);
    let mut tex = textures::surfaces();
    tex.extend(sprites::all());
    let textures = TextureSet::new(tex);
    let doors = Doors::of(&level);
    let difficulty = w
        .get_resource::<progress::Session>()
        .map_or(progress::Difficulty::Normal, |s| s.difficulty);
    let mut enemies = enemies::Enemies::of(&level);
    let mut i = 0;
    enemies.0.retain(|_| {
        i += 1;
        difficulty.spawns(i - 1)
    });
    for e in enemies.0.iter_mut() {
        e.health = difficulty.health(e.health);
    }
    let seed = w.get_resource::<GameConfig>().map_or(1, |c| c.seed);
    // keycards belong to a deck: the player starts each one without; health, armour and
    // weapons carry over
    let mut player = Player::at(&level);
    if let Some(old) = w.get_resource::<Player>()
        && old.vitals.health > 0
    {
        player.vitals.health = old.vitals.health;
        player.vitals.armour = old.vitals.armour;
    }
    if w.get_resource::<combat::Arsenal>().is_none() {
        w.insert_resource(combat::Arsenal::default());
    }
    let secrets = level.secrets();
    w.insert_resource(game::Tally {
        total: enemies.0.len() as u32,
        secrets: secrets.len() as u32,
        ..Default::default()
    });
    w.insert_resource(game::Secrets {
        found: vec![false; secrets.len()],
        groups: secrets,
    });
    w.insert_resource(game::GameRng(Rng::with_stream(seed, n as u64)));
    w.insert_resource(items::Pickups::of(&level));
    w.insert_resource(combat::Shots::default());
    w.insert_resource(enemies);
    w.insert_resource(player);
    w.insert_resource(doors);
    w.insert_resource(Deck {
        n,
        level,
        world,
        textures,
    });
}

/// Build the app, starting at the title screen.
pub fn configure(app: App, seed: u64) -> App {
    configure_at(app, seed, GameState::Title)
}

/// Build the app straight into deck 1 (tests, demos).
pub fn configure_playing(app: App, seed: u64) -> App {
    configure_at(app, seed, GameState::Playing)
}

/// Start the campaign: deck 1, a fresh kit, at `difficulty`.
pub fn start_campaign(w: &mut World, difficulty: progress::Difficulty) {
    *w.resource_mut::<progress::Session>() = progress::Session {
        difficulty,
        ..Default::default()
    };
    w.remove_resource::<Player>();
    w.insert_resource(combat::Arsenal::default());
    load_deck(w, 1);
}

/// Start the arena: a generated map from the run's seed and endless waves.
pub fn start_arena(w: &mut World, difficulty: progress::Difficulty) {
    *w.resource_mut::<progress::Session>() = progress::Session {
        difficulty,
        arena: true,
        ..Default::default()
    };
    w.remove_resource::<Player>();
    // the arena hands out everything but the launcher
    w.insert_resource(combat::Arsenal {
        owned: [true, true, true, false],
        ammo: [80, 16, 80, 0],
        ..Default::default()
    });
    let seed = w.resource::<GameConfig>().seed;
    load_level(w, progress::arena(seed), 0);
}

/// Put the run in the high-score table (once).
pub fn record_run(w: &mut World) {
    let s = *w.resource::<progress::Session>();
    if s.recorded {
        return;
    }
    let entry = progress::Entry {
        score: s.score,
        deck: if s.arena {
            0
        } else {
            w.resource::<Deck>().n as u32
        },
        wave: s.wave,
        difficulty: s.difficulty,
        seed: w.resource::<GameConfig>().seed,
    };
    w.resource_mut::<progress::HighScores>().record(entry);
    w.resource_mut::<progress::Session>().recorded = true;
}

fn configure_at(app: App, seed: u64, start: GameState) -> App {
    audio::install(app)
        .loop_mode(LoopMode::Continuous { fps: 60 })
        .checksum(checksum)
        .with_plugin(DefaultPlugins)
        .with_actions(actions())
        .with_resource(GameConfig { seed })
        .with_resource(Controls::default())
        .with_resource(Toast::default())
        .with_resource(progress::Session::default())
        .with_resource(progress::HighScores::default())
        .with_state(start)
        .with_system(Stage::Startup, |w: &mut World| load_deck(w, 1))
        .with_system(Stage::First, read_controls)
        .with_system(
            Stage::FixedUpdate,
            player::step.run_if(in_state(GameState::Playing)),
        )
        .with_system(
            Stage::FixedUpdate,
            game::step.run_if(in_state(GameState::Playing)),
        )
        .with_system(
            Stage::Update,
            title_input.run_if(in_state(GameState::Title)),
        )
        .with_system(Stage::Update, pause_input)
        .with_system(Stage::Update, weapon_input)
        .with_system(Stage::Update, dead_input.run_if(in_state(GameState::Dead)))
        .with_system(
            Stage::Update,
            clear_input.run_if(in_state(GameState::DeckClear)),
        )
        .with_system(Stage::Update, grab_cursor)
        .with_system(Stage::Render, view::draw)
}

fn read_controls(w: &mut World) {
    let (motion, events) = {
        let input = w.resource::<Input>();
        (input.mouse_motion(), input.mouse_events().to_vec())
    };
    let acts = w.resource::<ActionState<Act>>();
    let axis = |pos: Act, neg: Act| {
        f32::from(u8::from(acts.held(pos))) - f32::from(u8::from(acts.held(neg)))
    };
    let forward = axis(Act::Forward, Act::Back);
    let strafe = axis(Act::StrafeRight, Act::StrafeLeft);
    let turn = axis(Act::TurnRight, Act::TurnLeft);
    let look = axis(Act::LookUp, Act::LookDown);
    let fire = acts.held(Act::Fire) || acts.just_triggered(Act::Fire);
    drop(acts);
    let mut c = w.resource_mut::<Controls>();
    c.forward = forward;
    c.strafe = strafe;
    c.turn = turn;
    c.look = look;
    c.mouse.0 += motion.0;
    c.mouse.1 += motion.1;
    for e in events {
        match e.kind {
            MouseKind::Down(MouseButton::Left) => c.mouse_fire = true,
            MouseKind::Up(MouseButton::Left) => c.mouse_fire = false,
            _ => {}
        }
    }
    c.fire = fire || c.mouse_fire;
}

fn pause_input(w: &mut World) {
    let state = *w.resource::<State<GameState>>().get();
    let acts = w.resource::<ActionState<Act>>();
    let (pause, quit) = (
        acts.just_triggered(Act::Pause),
        acts.just_triggered(Act::Quit),
    );
    drop(acts);
    if quit {
        w.send_event(AppExit);
    }
    if pause {
        let next = match state {
            GameState::Playing => GameState::Paused,
            GameState::Paused => GameState::Playing,
            GameState::Title | GameState::Dead | GameState::DeckClear | GameState::Victory => {
                return;
            }
        };
        w.resource_mut::<NextState<GameState>>().set(next);
    }
}

fn weapon_input(w: &mut World) {
    let acts = w.resource::<ActionState<Act>>();
    let mut pick = None;
    for a in acts.triggered() {
        match a {
            Act::Weapon(i) => pick = Some(usize::from(*i)),
            Act::NextWeapon => pick = Some(usize::MAX),
            _ => {}
        }
    }
    drop(acts);
    let Some(i) = pick else { return };
    let mut a = w.resource_mut::<combat::Arsenal>();
    let i = if i == usize::MAX {
        a.next() as usize
    } else {
        i
    };
    a.select(i);
}

/// After a deck: Enter goes on to the next (or to the victory screen after the last).
fn clear_input(w: &mut World) {
    if !w
        .resource::<ActionState<Act>>()
        .just_triggered(Act::Confirm)
    {
        return;
    }
    let n = w.resource::<Deck>().n;
    if n >= level::DECKS.len() {
        record_run(w);
        w.resource_mut::<NextState<GameState>>()
            .set(GameState::Victory);
    } else {
        load_deck(w, n + 1);
        let score = w.resource::<progress::Session>().score;
        w.resource_mut::<progress::Session>().deck_start = score;
        w.resource_mut::<NextState<GameState>>()
            .set(GameState::Playing);
    }
}

/// After dying: Enter restarts the deck (with full health and the starting kit).
fn dead_input(w: &mut World) {
    let acts = w.resource::<ActionState<Act>>();
    let (retry, leave) = (
        acts.just_triggered(Act::Confirm),
        acts.just_triggered(Act::Pause),
    );
    drop(acts);
    let arena = w.resource::<progress::Session>().arena;
    if leave || (retry && arena) {
        // the run ends: into the table, back to the title
        record_run(w);
        w.resource_mut::<NextState<GameState>>()
            .set(GameState::Title);
    } else if retry {
        // try the deck again from its start, with the starting kit and the score it began with
        let n = w.resource::<Deck>().n;
        let start = w.resource::<progress::Session>().deck_start;
        w.resource_mut::<progress::Session>().score = start;
        w.remove_resource::<Player>();
        w.insert_resource(combat::Arsenal::default());
        load_deck(w, n);
        w.resource_mut::<NextState<GameState>>()
            .set(GameState::Playing);
    }
}

/// The title: Enter starts the decks, `a` the arena, `d` changes difficulty, `x` quits.
fn title_input(w: &mut World) {
    let input = w.resource::<Input>();
    let (start, arena, diff) = (
        input.just_pressed(KeyCode::Enter),
        input.just_pressed('a'),
        input.just_pressed('d'),
    );
    drop(input);
    let d = w.resource::<progress::Session>().difficulty;
    if diff {
        w.resource_mut::<progress::Session>().difficulty = d.next();
    } else if start {
        start_campaign(w, d);
        w.resource_mut::<NextState<GameState>>()
            .set(GameState::Playing);
    } else if arena {
        start_arena(w, d);
        w.resource_mut::<NextState<GameState>>()
            .set(GameState::Playing);
    }
}

/// Hold the mouse while playing (in a window); let it go when paused.
fn grab_cursor(w: &mut World) {
    let playing = *w.resource::<State<GameState>>().get() == GameState::Playing;
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct Grabbed(bool);
    if w.get_resource::<Grabbed>().map(|g| g.0) == Some(playing) {
        return;
    }
    w.insert_resource(Grabbed(playing));
    if let Some(mut r) = w.get_resource_mut::<BackendRequests>() {
        r.push(BackendRequest::CursorGrab(playing));
        r.push(BackendRequest::CursorVisible(!playing));
    }
}

/// The replay checksum: everything gameplay depends on.
pub fn checksum(w: &World) -> u64 {
    let mut h = StateHash::new();
    if let Some(d) = w.get_resource::<Deck>() {
        h = h.u64(d.n as u64);
    }
    if let Some(p) = w.get_resource::<Player>() {
        h = h
            .f32(p.pos.x)
            .f32(p.pos.y)
            .f32(p.z)
            .f32(p.yaw)
            .f32(p.pitch)
            .u64(u64::from(p.keys[0]) | u64::from(p.keys[1]) << 1 | u64::from(p.keys[2]) << 2);
    }
    if let Some(p) = w.get_resource::<Player>() {
        h = h.u64(p.vitals.health as u64).u64(p.vitals.armour as u64);
    }
    if let Some(d) = w.get_resource::<Doors>() {
        for door in &d.0 {
            h = h.f32(door.open);
        }
    }
    if let Some(a) = w.get_resource::<combat::Arsenal>() {
        for n in a.ammo {
            h = h.u64(n as u64);
        }
        h = h.u64(a.current as u64);
    }
    if let Some(es) = w.get_resource::<enemies::Enemies>() {
        for e in &es.0 {
            h = h.f32(e.pos.x).f32(e.pos.y).u64(e.health as u64);
        }
    }
    if let Some(s) = w.get_resource::<combat::Shots>() {
        for p in &s.flying {
            h = h.f32(p.pos.x).f32(p.pos.y).f32(p.pos.z);
        }
    }
    if let Some(s) = w.get_resource::<game::Secrets>() {
        for f in &s.found {
            h = h.u64(u64::from(*f));
        }
    }
    if let Some(items) = w.get_resource::<items::Pickups>() {
        for it in &items.0 {
            h = h.u64(u64::from(it.taken));
        }
    }
    h.finish()
}
