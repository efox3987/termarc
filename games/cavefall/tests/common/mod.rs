//! Shared harness: Cavefall in a headless app on a hand-built cave.
#![allow(dead_code, missing_docs)]

use cavefall::level::{Level, Pad, PadKind};
use cavefall::ship::Ship;
use cavefall::{GameState, Session, enter_level};
use std::time::Duration;
use termarc::physics::Tile;
use termarc::prelude::*;

pub const STEP: Duration = Duration::from_nanos(16_666_667);

/// Pad indices in [`test_cave`].
pub const START: usize = 0;
pub const FUEL: usize = 1;
pub const TARGET: usize = 2;
pub const RESCUE: usize = 3;

/// A 200×100 room: bedrock frame, rock floor at y=80, a pillar at x=150..158, and pads on the
/// floor: start (x=30), rescue (x=65), fuel (x=100), target/base (x=180). `miners` are placed
/// on the rescue pad.
pub fn test_cave(miners: usize) -> (Terrain, Level) {
    let mut t = Terrain::new(200, 100);
    t.fill(Rect::new(0, 80, 200, 20), true);
    t.fill(Rect::new(150, 30, 8, 50), true);
    for r in [
        Rect::new(0, 0, 200, 2),
        Rect::new(0, 98, 200, 2),
        Rect::new(0, 0, 2, 100),
        Rect::new(198, 0, 2, 100),
    ] {
        t.fill_tile(r, Tile::Bedrock);
    }
    let pads = vec![
        Pad {
            kind: PadKind::Start,
            x: 30,
            top: 80,
        },
        Pad {
            kind: PadKind::Fuel,
            x: 100,
            top: 80,
        },
        Pad {
            kind: PadKind::Target,
            x: 180,
            top: 80,
        },
        Pad {
            kind: PadKind::Rescue,
            x: 65,
            top: 80,
        },
    ];
    for p in &pads {
        t.fill_tile(p.rect(), Tile::Bedrock);
    }
    t.take_dirty();
    (
        t,
        Level {
            number: 1,
            seed: 0,
            pads,
            miners: vec![RESCUE; miners],
            plugs: vec![],
        },
    )
}

pub struct Game {
    pub app: App,
    pub clock: ManualClock,
}

impl Game {
    /// The test cave with no miners.
    pub fn new() -> Game {
        Game::with_miners(0)
    }

    /// The test cave with `miners` stranded on the rescue pad.
    pub fn with_miners(miners: usize) -> Game {
        Game::build(miners, App::headless(80, 24))
    }

    /// The test cave with its sound captured.
    pub fn heard(
        miners: usize,
    ) -> (
        Game,
        std::sync::Arc<std::sync::Mutex<termarc::audio::Captured>>,
    ) {
        let cap = termarc::audio::Capture::new(48_000);
        let handle = cap.handle();
        let g = Game::build(
            miners,
            App::headless(80, 24).with_plugin(termarc::audio::AudioPlugin::new(cap)),
        );
        (g, handle)
    }

    fn build(miners: usize, base: App) -> Game {
        let clock = ManualClock::new();
        let mut app = cavefall::configure(base.clock(clock.clone()), 1);
        app.step().unwrap();
        let mut g = Game { app, clock };
        g.key(KeyCode::Enter);
        assert_eq!(g.state(), GameState::Playing);
        let (t, l) = test_cave(miners);
        enter_level(g.app.world_mut(), t, l);
        g
    }
    /// A real run on generated caves: title screen, Enter, cave 1 of `seed`.
    pub fn generated(seed: u64) -> Game {
        let clock = ManualClock::new();
        let mut app = cavefall::configure(App::headless(80, 24).clock(clock.clone()), seed);
        app.step().unwrap();
        let mut g = Game { app, clock };
        g.key(KeyCode::Enter);
        assert_eq!(g.state(), GameState::Playing);
        g
    }
    pub fn frames(&mut self, n: usize) {
        for _ in 0..n {
            self.clock.advance(STEP);
            self.app.step().unwrap();
        }
    }
    pub fn seconds(&mut self, s: f32) {
        self.frames((s * 60.0) as usize);
    }
    pub fn key(&mut self, k: impl Into<KeyEvent>) {
        self.app.press(k);
        self.frames(1);
    }
    pub fn hold(&mut self, c: char) {
        self.app
            .backend_mut::<HeadlessBackend>()
            .unwrap()
            .push_key(c);
    }
    pub fn release(&mut self, c: char) {
        self.app
            .backend_mut::<HeadlessBackend>()
            .unwrap()
            .push_key_up(c);
    }
    pub fn state(&self) -> GameState {
        *self.app.world().resource::<State<GameState>>().get()
    }
    pub fn session(&self) -> Session {
        *self.app.world().resource::<Session>()
    }
    pub fn ship(&self) -> Option<(RigidBody, Ship)> {
        self.app
            .world()
            .query::<(&RigidBody, &Ship)>()
            .iter()
            .next()
            .map(|(b, s)| (*b, *s))
    }
    /// Place the ship somewhere, moving and tilted as given.
    pub fn place(&mut self, pos: Vec2, vel: Vec2, angle: f32) {
        let w = self.app.world();
        for (b, _) in w.query::<(&mut RigidBody, &Ship)>().iter() {
            b.teleport(pos, angle);
            b.set_velocity(vel);
            b.ang_vel = 0.0;
        }
    }
    /// Set a ship down gently just above pad `i`.
    pub fn land_on(&mut self, i: usize) {
        let spawn = self.app.world().resource::<Level>().pads[i].spawn();
        self.place(spawn - Vec2::new(0.0, 2.0), Vec2::ZERO, 0.0);
        self.seconds(1.0);
    }
    pub fn set_fuel(&mut self, fuel: f32) {
        for s in self.app.world().query::<&mut Ship>().iter() {
            s.fuel = fuel;
        }
    }
    pub fn pad(&self, kind: PadKind) -> Pad {
        *self.app.world().resource::<Level>().pad(kind)
    }
}
