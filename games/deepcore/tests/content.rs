//! Decks, textures, sprites, secrets, the Warden's seal and the run from deck to deck.
#![allow(missing_docs)]

use std::time::Duration;

use deepcore::enemies::{Enemies, Kind, Mode};
use deepcore::game::{Secrets, Tally};
use deepcore::level::{self, DECKS, parse};
use deepcore::player::Player;
use deepcore::world::Deck;
use deepcore::{GameState, Toast};
use termarc::prelude::*;
use termarc::render::raycast::TEX;

fn step(app: &mut App, clock: &ManualClock, n: usize) {
    for _ in 0..n {
        clock.advance(Duration::from_nanos(16_666_667));
        app.step().unwrap();
    }
}

#[test]
fn textures_and_sprites_are_deterministic_and_sized() {
    let a = deepcore::textures::surfaces();
    assert_eq!(a, deepcore::textures::surfaces());
    assert_eq!(a.len(), deepcore::textures::FIRST_SPRITE as usize);
    let s = deepcore::sprites::all();
    assert_eq!(s, deepcore::sprites::all());
    for t in a.iter().chain(&s) {
        assert_eq!(t.0.len(), (TEX * TEX) as usize);
    }
    // sprites cut out: every one has transparent and opaque texels
    for (i, t) in s.iter().enumerate() {
        let opaque = t.0.iter().filter(|p| p[3] >= 128).count();
        assert!(
            opaque > 40 && opaque < t.0.len(),
            "sprite {i}: {opaque} opaque texels"
        );
    }
    // ids line up
    assert_eq!(
        deepcore::sprites::id::KEYCARD[2] as usize,
        a.len() + s.len() - 1
    );
}

#[test]
fn a_deck_clears_to_a_tally_then_the_next_deck() {
    let clock = ManualClock::new();
    let mut app = deepcore::configure_playing(App::headless(80, 24).clock(clock.clone()), 1);
    step(&mut app, &clock, 1);
    // stand on the exit
    let exit = app.world().resource::<Deck>().level.exits[0];
    app.world_mut().resource_mut::<Player>().pos =
        Vec2::new(exit.x as f32 + 0.5, exit.y as f32 + 0.5);
    step(&mut app, &clock, 3);
    assert_eq!(
        *app.world().resource::<State<GameState>>().get(),
        GameState::DeckClear
    );
    assert!(app.screen().unwrap().contains("DECK 1 CLEAR"));
    app.press(KeyCode::Enter);
    step(&mut app, &clock, 2);
    assert_eq!(
        *app.world().resource::<State<GameState>>().get(),
        GameState::Playing
    );
    assert_eq!(app.world().resource::<Deck>().n, 2);
    assert_eq!(app.world().resource::<Deck>().level.name, "Pumpworks");
    // health and weapons carry over; keycards don't
    assert!(!app.world().resource::<Player>().keys.iter().any(|k| *k));
}

#[test]
fn the_last_deck_ends_the_run() {
    let clock = ManualClock::new();
    let mut app = deepcore::configure_playing(App::headless(80, 24).clock(clock.clone()), 1);
    let n = DECKS.len();
    app.add_system(Stage::Startup, move |w: &mut World| {
        deepcore::load_deck(w, n)
    });
    step(&mut app, &clock, 1);
    // the Warden dies; then the exit
    for e in app.world_mut().resource_mut::<Enemies>().0.iter_mut() {
        e.mode = Mode::Dead;
    }
    let exit = app.world().resource::<Deck>().level.exits[0];
    app.world_mut().resource_mut::<Player>().pos =
        Vec2::new(exit.x as f32 + 0.5, exit.y as f32 + 0.5);
    step(&mut app, &clock, 2);
    app.press(KeyCode::Enter);
    step(&mut app, &clock, 2);
    assert_eq!(
        *app.world().resource::<State<GameState>>().get(),
        GameState::Victory
    );
    assert!(app.screen().unwrap().contains("THE CORE IS SILENT"));
}

#[test]
fn the_warden_seals_the_shaft_door() {
    let map = "map:\n#####X####\n#####D####\n#........#\n#...@..w.#\n##########\n";
    let clock = ManualClock::new();
    let mut app = deepcore::configure_playing(App::headless(60, 20).clock(clock.clone()), 1);
    let level = parse(map).unwrap();
    app.add_system(Stage::Startup, move |w: &mut World| {
        deepcore::load_level(w, level.clone(), 1)
    });
    step(&mut app, &clock, 1);
    // keep the Warden harmless: far away and asleep
    {
        let mut es = app.world_mut().resource_mut::<Enemies>();
        assert_eq!(es.0[0].kind, Kind::Warden);
        es.0[0].mode = Mode::Idle;
        es.0[0].yaw = 0.0;
    }
    {
        let mut p = app.world_mut().resource_mut::<Player>();
        p.pos = Vec2::new(5.5, 2.5);
        p.yaw = -std::f32::consts::FRAC_PI_2;
    }
    for _ in 0..60 {
        app.press(KeyCode::Up);
        step(&mut app, &clock, 1);
    }
    assert!(app.world().resource::<Toast>().text.contains("sealed"));
    assert!(
        app.world().resource::<Player>().pos.y > 2.0,
        "still in the arena"
    );
    // once it's dead the door opens
    app.world_mut().resource_mut::<Enemies>().0[0].mode = Mode::Dead;
    for _ in 0..120 {
        app.press(KeyCode::Up);
        step(&mut app, &clock, 1);
    }
    assert_eq!(
        *app.world().resource::<State<GameState>>().get(),
        GameState::DeckClear
    );
}

#[test]
fn blasting_cracked_rock_finds_a_secret() {
    let map = "map:\n########\n#@..*o.#\n#####X##\n";
    let clock = ManualClock::new();
    let mut app = deepcore::configure_playing(App::headless(60, 20).clock(clock.clone()), 1);
    let level = parse(map).unwrap();
    app.add_system(Stage::Startup, move |w: &mut World| {
        deepcore::load_level(w, level.clone(), 1)
    });
    step(&mut app, &clock, 1);
    assert_eq!(app.world().resource::<Tally>().secrets, 1);
    {
        let mut a = app.world_mut().resource_mut::<deepcore::combat::Arsenal>();
        a.owned[3] = true;
        a.ammo[3] = 2;
        a.current = deepcore::combat::Weapon::Launcher;
    }
    app.press(' ');
    step(&mut app, &clock, 90);
    assert_eq!(app.world().resource::<Tally>().found, 1);
    assert_eq!(app.world().resource::<Secrets>().found, vec![true]);
    assert!(
        !app.world()
            .resource::<Deck>()
            .world
            .cell(4, 1)
            .unwrap()
            .is_solid()
    );
}

#[test]
fn every_deck_renders_on_the_gpu() {
    use termarc::gpu::{OffscreenBackend, device, image_io, reference};
    let Some(gpu) = device::shared() else { return };
    for n in 1..=level::DECKS.len() {
        let clock = ManualClock::new();
        let backend = OffscreenBackend::new(gpu, 80, 26, 12.0);
        let mut app =
            deepcore::configure_playing(App::new().with_backend(backend).clock(clock.clone()), 1);
        app.add_system(Stage::Startup, move |w: &mut World| {
            deepcore::load_deck(w, n)
        });
        step(&mut app, &clock, 3);
        let g = app.backend_mut::<OffscreenBackend>().unwrap();
        let want = g.reference_scene();
        let got = g.last_image().unwrap();
        let d = reference::compare(&got.rgba, &want.rgba, 2);
        assert!(d.within(0.005), "deck {n}: {d:?}");
        if let Some(dir) = std::env::var_os("SCREENSHOT_DIR") {
            image_io::save_png(
                std::path::Path::new(&dir).join(format!("deepcore-deck{n}.png")),
                got.width,
                got.height,
                &got.rgba,
            )
            .unwrap();
        }
    }
}
