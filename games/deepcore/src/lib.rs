//! Deepcore: a first-person shooter set in a mining station sunk deep in the crust, overrun
//! by things that came out of the rock. Fight down through its decks and shut off the core.
//!
//! Everything is original: names, setting, creatures, weapons, procedurally generated
//! textures and hand-built decks. The 3D view is a termarc grid-world caster
//! (`DrawCmd::GridView`): half-blocks in a terminal, per-pixel with ray-traced lights on the
//! GPU. Gameplay runs at a fixed 60 Hz with seeded randomness, so `--record`/`--replay`
//! reproduce a run exactly on either renderer.

pub mod level;
pub mod player;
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
    /// Playing a deck.
    Playing,
    /// Paused.
    Paused,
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
    let textures = TextureSet::new(textures::surfaces());
    let doors = Doors::of(&level);
    // keycards belong to a deck: the player starts each one without
    w.insert_resource(Player::at(&level));
    w.insert_resource(doors);
    w.insert_resource(Deck {
        n,
        level,
        world,
        textures,
    });
}

/// Build the app.
pub fn configure(app: App, seed: u64) -> App {
    app.loop_mode(LoopMode::Continuous { fps: 60 })
        .checksum(checksum)
        .with_plugin(DefaultPlugins)
        .with_actions(actions())
        .with_resource(GameConfig { seed })
        .with_resource(Controls::default())
        .with_resource(Toast::default())
        .with_state(GameState::Playing)
        .with_system(Stage::Startup, |w: &mut World| load_deck(w, 1))
        .with_system(Stage::First, read_controls)
        .with_system(
            Stage::FixedUpdate,
            player::step.run_if(in_state(GameState::Playing)),
        )
        .with_system(Stage::Update, pause_input)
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
        };
        w.resource_mut::<NextState<GameState>>().set(next);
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
    if let Some(d) = w.get_resource::<Doors>() {
        for door in &d.0 {
            h = h.f32(door.open);
        }
    }
    h.finish()
}
