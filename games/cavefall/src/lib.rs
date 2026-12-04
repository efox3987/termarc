//! Cavefall: fly a lander through destructible caves, refuel on pads, land on the target.
//!
//! Built on termarc's physics (rigid bodies, terrain collisions), destruction (blasts, falling
//! rubble), particles (exhaust, explosions) and record/replay. All gameplay runs in
//! `FixedUpdate`, so sessions are deterministic and replayable.

pub mod audio;
pub mod camera;
pub mod charges;
pub mod level;
pub mod lighting;
pub mod pixels;
pub mod progress;
pub mod rescue;
pub mod ship;
pub mod ui;

use termarc::prelude::*;

use camera::Camera;
use level::{Level, PadKind};
use rescue::{Rescue, Toast};
use ship::{Controls, CrashCause, Outcome, Ship, tuning};

/// Lives at the start of a run.
pub const START_LIVES: u32 = 3;
/// Seconds between a crash and the respawn.
pub const RESPAWN_DELAY: f32 = 2.5;

/// Which screen is active (`Paused` is pushed over `Playing`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GameState {
    /// Title screen over a preview of the first cave.
    Title,
    /// Flying.
    Playing,
    /// Pause overlay.
    Paused,
    /// The ship was destroyed; respawn pending.
    Crashed,
    /// Landed on the target pad.
    LevelComplete,
    /// Out of lives.
    GameOver,
}

/// Player commands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Act {
    /// Main engine (held).
    Thrust,
    /// Rotate anticlockwise (held).
    Left,
    /// Rotate clockwise (held).
    Right,
    /// Latch the engine on/off (for terminals without key releases).
    ToggleThrust,
    /// Fire a mining charge.
    Fire,
    /// Pause / resume.
    Pause,
    /// Start / continue.
    Confirm,
    /// Quit (title and pause screens).
    Quit,
}

/// Default key bindings.
pub fn actions() -> ActionMap<Act> {
    ActionMap::new()
        .with('w', Act::Thrust)
        .with(KeyCode::Up, Act::Thrust)
        .with('a', Act::Left)
        .with(KeyCode::Left, Act::Left)
        .with('d', Act::Right)
        .with(KeyCode::Right, Act::Right)
        .with(' ', Act::ToggleThrust)
        .with('f', Act::Fire)
        .with('p', Act::Pause)
        .with(KeyCode::Esc, Act::Pause)
        .with(KeyCode::Enter, Act::Confirm)
        .with('n', Act::Confirm)
        .with('q', Act::Quit)
}

/// Run settings (a resource).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GameConfig {
    /// Base seed: level `n` is generated from `seed + n`.
    pub seed: u64,
}

/// The current run (a resource).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Session {
    /// Lives left (including the current ship).
    pub lives: u32,
    /// Score.
    pub score: u64,
    /// Pad to respawn on.
    pub checkpoint: usize,
    /// Seconds until respawn (while crashed).
    pub timer: f32,
    /// Why and how fast the last crash happened.
    pub last_crash: Option<(CrashCause, f32)>,
    /// Bonuses for the last cleared cave.
    pub tally: progress::Tally,
    /// Seconds spent flying in this cave (for the time bonus).
    pub cave_time: f32,
}

impl Default for Session {
    fn default() -> Self {
        Session {
            lives: START_LIVES,
            score: 0,
            checkpoint: 0,
            timer: 0.0,
            last_crash: None,
            tally: progress::Tally::default(),
            cave_time: 0.0,
        }
    }
}

/// Collision events not yet judged.
#[derive(Default)]
struct Referee(EventReader<CollisionEvent>);

/// Particle specs used by the game.
#[derive(Clone, Debug)]
pub struct Effects {
    /// Engine exhaust.
    pub exhaust: ParticleSpec,
    /// Explosion fireball.
    pub fire: ParticleSpec,
    /// Rock and hull fragments.
    pub debris: ParticleSpec,
    /// Sparks trailing a mining charge.
    pub trail: ParticleSpec,
}

/// Add Cavefall to an app (which must already have a backend).
pub fn configure(app: App, seed: u64) -> App {
    let mut app = audio::install(app)
        .loop_mode(LoopMode::Continuous { fps: 60 })
        .checksum(checksum)
        .with_plugin(DefaultPlugins)
        .with_plugin(PhysicsPlugin {
            settings: PhysicsSettings {
                gravity: Vec2::new(0.0, tuning::GRAVITY),
                ..Default::default()
            },
        })
        .with_plugin(DestructionPlugin::default())
        .with_plugin(
            ParticlePlugin::new(4_000)
                .with_seed(seed)
                .with_gravity(Vec2::new(0.0, tuning::GRAVITY))
                .with_solid(|t: &Terrain, p| t.is_solid(p)),
        )
        .with_actions(actions())
        .with_resource(GameConfig { seed })
        .with_resource(Session::default())
        .with_resource(Controls::default())
        .with_resource(Camera::default())
        .with_resource(Referee::default())
        .with_resource(Rescue::default())
        .with_resource(Toast::default())
        .with_resource(progress::HighScores::default())
        .with_resource(charges::ChargeReader::default())
        .with_state(GameState::Title)
        .with_system(Stage::Startup, |w: &mut World| {
            install_effects(w);
            load_level(w, 1);
        })
        .with_system(Stage::PreUpdate, read_controls)
        .with_system(Stage::Update, rescue::tick_toast)
        .with_system(
            Stage::Update,
            title_input.run_if(in_state(GameState::Title)),
        )
        .with_system(
            Stage::Update,
            playing_input.run_if(in_state(GameState::Playing)),
        )
        .with_system(
            Stage::Update,
            paused_input.run_if(in_state(GameState::Paused)),
        )
        .with_system(
            Stage::Update,
            complete_input.run_if(in_state(GameState::LevelComplete)),
        )
        .with_system(
            Stage::Update,
            game_over_input.run_if(in_state(GameState::GameOver)),
        )
        .with_system(OnEnter(GameState::Paused), |w: &mut World| {
            set_frozen(w, true)
        })
        .with_system(OnExit(GameState::Paused), |w: &mut World| {
            set_frozen(w, false)
        })
        .with_system(Stage::Render, ui::draw);
    app.add_system(
        Stage::FixedUpdate,
        ship::fly
            .run_if(in_state(GameState::Playing))
            .before(PHYSICS),
    );
    app.add_system(Stage::FixedUpdate, referee.after(PHYSICS).before(PARTICLES));
    app.add_system(
        Stage::FixedUpdate,
        respawn_timer.run_if(in_state(GameState::Crashed)),
    );
    app.add_system(
        Stage::FixedUpdate,
        rescue::walk
            .run_if(in_state(GameState::Playing))
            .after(referee),
    );
    app.add_system(
        Stage::FixedUpdate,
        progress::tick_cave_time.run_if(in_state(GameState::Playing)),
    );
    let running = |w: &World| *w.resource::<State<GameState>>().get() != GameState::Paused;
    app.add_system(
        Stage::FixedUpdate,
        charges::update.run_if(running).after(referee),
    );
    app.add_system(
        Stage::FixedUpdate,
        charges::crush_miners
            .run_if(running)
            .after(termarc::physics::SETTLE),
    );
    app
}

fn install_effects(w: &mut World) {
    let mut p = w.resource_mut::<Particles>();
    let fire = p.add_ramp(ColorRamp::fire());
    let dust = p.add_ramp(ColorRamp::dust());
    let sparks = p.add_ramp(ColorRamp::sparks());
    let effects = Effects {
        exhaust: ParticleSpec::new(fire)
            .speed(30.0..55.0)
            .life(0.25..0.6)
            .inherit(1.0)
            .drag(1.0)
            .jitter(0.8)
            .on_hit(OnHit::Bounce(0.3)),
        fire: ParticleSpec::new(fire)
            .speed(10.0..70.0)
            .life(0.4..1.4)
            .drag(1.5)
            .gravity(-0.2)
            .jitter(2.0)
            .on_hit(OnHit::Bounce(0.2)),
        debris: ParticleSpec::new(dust)
            .speed(15.0..60.0)
            .life(0.8..1.8)
            .gravity(1.0)
            .drag(0.5)
            .on_hit(OnHit::Bounce(0.35)),
        trail: ParticleSpec::new(sparks)
            .speed(2.0..8.0)
            .life(0.15..0.35)
            .on_hit(OnHit::Die),
    };
    drop(p);
    w.insert_resource(effects);
}

/// Generate and enter level `number`: fresh terrain, no bodies or particles, the ship on the
/// start pad.
pub fn load_level(w: &mut World, number: u32) {
    let seed = w
        .resource::<GameConfig>()
        .seed
        .wrapping_add(u64::from(number));
    let (terrain, level) = level::generate(seed, number);
    enter_level(w, terrain, level);
}

/// Enter a given cave (generated, or hand-built for tests and custom levels).
pub fn enter_level(w: &mut World, terrain: Terrain, level: Level) {
    w.clear_entities();
    w.resource_mut::<Particles>().clear();
    w.insert_resource(terrain);
    let start = level.pad_index(PadKind::Start);
    w.insert_resource(level);
    {
        let mut s = w.resource_mut::<Session>();
        s.checkpoint = start;
        s.cave_time = 0.0;
    }
    spawn_ship(w);
    rescue::spawn_miners(w);
    *w.resource_mut::<Toast>() = Toast::default();
    w.resource_mut::<Camera>().reset();
}

/// Put a fresh ship on the checkpoint pad.
pub fn spawn_ship(w: &mut World) {
    let pos = {
        let level = w.resource::<Level>();
        level.pads[w.resource::<Session>().checkpoint].spawn()
    };
    let exhaust = w.resource::<Effects>().exhaust.clone();
    let (body, collider) = ship::body_at(pos);
    let mut emitter = Emitter::new(exhaust, 150.0);
    emitter.active = false;
    w.spawn((Ship::default(), body, collider, emitter));
    *w.resource_mut::<Controls>() = Controls::default();
}

fn read_controls(w: &mut World) {
    let acts = w.resource::<ActionState<Act>>();
    let mut c = w.resource_mut::<Controls>();
    if acts.just_triggered(Act::ToggleThrust) {
        c.latched = !c.latched;
    }
    c.thrust = acts.held(Act::Thrust);
    c.left = acts.held(Act::Left);
    c.right = acts.held(Act::Right);
}

fn title_input(w: &mut World) {
    let acts = w.resource::<ActionState<Act>>();
    if acts.just_triggered(Act::Quit) {
        w.send_event(AppExit);
    } else if acts.just_triggered(Act::Confirm) {
        drop(acts);
        *w.resource_mut::<Session>() = Session::default();
        load_level(w, 1);
        w.resource_mut::<NextState<GameState>>()
            .set(GameState::Playing);
    }
}

fn playing_input(w: &mut World) {
    if w.resource::<ActionState<Act>>().just_triggered(Act::Fire) {
        charges::fire(w);
    }
    if w.resource::<ActionState<Act>>().just_triggered(Act::Pause) {
        w.resource_mut::<NextState<GameState>>()
            .push(GameState::Paused);
    }
}

fn paused_input(w: &mut World) {
    let acts = w.resource::<ActionState<Act>>();
    if acts.just_triggered(Act::Pause) || acts.just_triggered(Act::Confirm) {
        w.resource_mut::<NextState<GameState>>().pop();
    } else if acts.just_triggered(Act::Quit) {
        drop(acts);
        progress::record_run(w);
        w.resource_mut::<NextState<GameState>>()
            .reset(GameState::Title);
    }
}

fn complete_input(w: &mut World) {
    if w.resource::<ActionState<Act>>()
        .just_triggered(Act::Confirm)
    {
        let next = w.resource::<Level>().number + 1;
        load_level(w, next);
        w.resource_mut::<NextState<GameState>>()
            .set(GameState::Playing);
    }
}

fn game_over_input(w: &mut World) {
    if w.resource::<ActionState<Act>>()
        .just_triggered(Act::Confirm)
    {
        load_level(w, 1);
        w.resource_mut::<NextState<GameState>>()
            .set(GameState::Title);
    }
}

fn set_frozen(w: &mut World, frozen: bool) {
    w.resource_mut::<PhysicsSettings>().running = !frozen;
    w.resource_mut::<Particles>().running = !frozen;
}

fn playing(w: &World) -> bool {
    *w.resource::<State<GameState>>().get() == GameState::Playing
}

/// `FixedUpdate`, after physics: keep the exhaust on the ship, then judge the step.
fn referee(w: &mut World) {
    let hits: Vec<CollisionEvent> = {
        let mut r = w.resource_mut::<Referee>();
        r.0.read(&w.resource::<Events<CollisionEvent>>())
            .copied()
            .collect()
    };
    let Some(ship_e) = w.query::<Entity>().with::<Ship>().single() else {
        return;
    };
    let body = *w.get::<RigidBody>(ship_e).expect("ship body");
    let mut ship = *w.get::<Ship>(ship_e).expect("ship");
    if let Some(mut e) = w.get_mut::<Emitter>(ship_e) {
        e.active = ship.thrusting && playing(w);
        e.pos = body.to_world(Vec2::new(0.0, 4.0));
        e.vel = body.vel;
        e.spec.angle = body.dir_to_world(Vec2::new(0.0, 1.0)).angle();
        e.spec.spread = 0.25;
    }
    if !playing(w) {
        return;
    }
    let dt = w.resource::<Time>().fixed_delta.as_secs_f32();
    let mine: Vec<CollisionEvent> = hits
        .into_iter()
        .filter(|h| h.a == ship_e || h.b == Some(ship_e))
        .collect();
    let outcome = {
        let t = w.resource::<Terrain>();
        let level = w.resource::<Level>();
        ship::judge(&body, &mut ship, &mine, &t, &level, dt)
    };
    match outcome {
        Outcome::Flying => {}
        Outcome::Landed(None) => {}
        Outcome::Landed(Some(i)) => {
            ship.landed_on = Some(i);
            let fuel_left = ship.fuel;
            ship.fuel = tuning::MAX_FUEL;
            ship.charges = charges::MAX_CHARGES;
            let kind = w.resource::<Level>().pads[i].kind;
            w.resource_mut::<Session>().checkpoint = i;
            if kind == PadKind::Target {
                // drop off passengers; the cave is done once nobody is left waiting or aboard
                let delivered = std::mem::take(&mut ship.passengers);
                let r = {
                    let mut r = w.resource_mut::<Rescue>();
                    r.rescued += delivered;
                    *r
                };
                let outstanding = r.outstanding();
                progress::add_score(w, u64::from(delivered) * rescue::RESCUE_POINTS);
                if outstanding == 0 {
                    let seconds = w.resource::<Session>().cave_time;
                    let tally = progress::Tally::new(seconds, fuel_left, r.total, r.lost);
                    w.resource_mut::<Session>().tally = tally;
                    progress::add_score(w, tally.total());
                    w.resource_mut::<NextState<GameState>>()
                        .set(GameState::LevelComplete);
                } else {
                    let msg = if delivered > 0 {
                        format!(
                            "{delivered} rescued (+{}), {outstanding} still waiting",
                            u64::from(delivered) * rescue::RESCUE_POINTS
                        )
                    } else {
                        format!("{outstanding} miner(s) still waiting")
                    };
                    w.resource_mut::<Toast>().show(msg);
                }
            }
        }
        Outcome::Crashed(cause, speed) => {
            *w.get_mut::<Ship>(ship_e).expect("ship") = ship;
            destroy_ship(w, ship_e, cause, speed);
            return;
        }
    }
    *w.get_mut::<Ship>(ship_e).expect("ship") = ship;
}

/// Blow up the ship: passengers are lost, the respawn countdown starts. Only while flying: once
/// the cave is cleared (a charge can still go off after touchdown), the ship is safe.
pub fn destroy_ship(w: &mut World, ship_e: Entity, cause: CrashCause, speed: f32) {
    if *w.resource::<State<GameState>>().get() != GameState::Playing {
        return;
    }
    let Some(body) = w.get::<RigidBody>(ship_e).map(|b| *b) else {
        return;
    };
    let passengers = w.get::<Ship>(ship_e).map_or(0, |s| s.passengers);
    if passengers > 0 {
        w.resource_mut::<Rescue>().lost += passengers;
    }
    w.despawn(ship_e);
    explode(w, body.pos, body.vel);
    let mut s = w.resource_mut::<Session>();
    s.last_crash = Some((cause, speed));
    s.timer = RESPAWN_DELAY;
    drop(s);
    w.resource_mut::<NextState<GameState>>()
        .set(GameState::Crashed);
}

/// Fireball, fragments and a small crater.
pub fn explode(w: &mut World, at: Vec2, vel: Vec2) {
    let fx = w.resource::<Effects>().clone();
    {
        let mut p = w.resource_mut::<Particles>();
        p.burst(&fx.fire, 160, at, vel * 0.3);
        p.burst(&fx.debris, 60, at, vel * 0.3);
    }
    let crater = blast(w, at, 3.5, 30.0);
    let mut p = w.resource_mut::<Particles>();
    for tile in crater.carved {
        p.burst(
            &fx.debris,
            2,
            Vec2::from(tile) + Vec2::new(0.5, 0.5),
            Vec2::ZERO,
        );
    }
}

fn respawn_timer(w: &mut World) {
    let dt = w.resource::<Time>().fixed_delta.as_secs_f32();
    let mut s = w.resource_mut::<Session>();
    s.timer -= dt;
    if s.timer > 0.0 {
        return;
    }
    s.lives = s.lives.saturating_sub(1);
    let lives = s.lives;
    drop(s);
    if lives == 0 {
        progress::record_run(w);
        w.resource_mut::<NextState<GameState>>()
            .set(GameState::GameOver);
    } else {
        spawn_ship(w);
        w.resource_mut::<NextState<GameState>>()
            .set(GameState::Playing);
    }
}

/// Gameplay state checksum (for replays).
pub fn checksum(w: &World) -> u64 {
    let mut h = StateHash::new();
    if let Some(s) = w.get_resource::<Session>() {
        h = h
            .u64(u64::from(s.lives))
            .u64(s.score)
            .u64(s.checkpoint as u64);
    }
    if let Some(l) = w.get_resource::<Level>() {
        h = h.u64(u64::from(l.number));
    }
    if let Some(t) = w.get_resource::<Terrain>() {
        h = h.u64(t.solid_count() as u64);
    }
    for (b, s) in w.query::<(&RigidBody, &Ship)>().iter() {
        h = h
            .f32(b.pos.x)
            .f32(b.pos.y)
            .f32(b.angle)
            .f32(s.fuel)
            .u64(u64::from(s.passengers))
            .u64(u64::from(s.charges));
    }
    if let Some(r) = w.get_resource::<Rescue>() {
        h = h.u64(u64::from(r.rescued)).u64(u64::from(r.lost));
    }
    let mut miners = 0u64;
    for m in w.query::<&rescue::Miner>().iter() {
        miners = miners.wrapping_add(StateHash::new().f32(m.x).u64(m.pad as u64).finish());
    }
    h = h.u64(miners);
    for (b, _) in w.query::<(&RigidBody, &charges::Charge)>().iter() {
        h = h.f32(b.pos.x).f32(b.pos.y);
    }
    h.finish()
}
