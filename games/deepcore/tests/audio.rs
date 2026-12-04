//! Deepcore's sound: the bank, the songs, occlusion, and what a scene makes you hear.
#![allow(missing_docs)]

use std::sync::{Arc, Mutex};
use std::time::Duration;

use deepcore::audio::{SoundBank, occlusion, song_for, songs};
use deepcore::enemies::{Enemies, Mode};
use deepcore::level::parse;
use deepcore::player::Player;
use deepcore::world::{Deck, Doors};
use termarc::audio::{
    AudioPlugin, Capture, Captured, Command, MusicCommand, Params, SongRef, analysis,
    render_offline,
};
use termarc::prelude::*;

const RATE: u32 = 48_000;
const STEP: Duration = Duration::from_nanos(16_666_667);

fn step(app: &mut App, clock: &ManualClock, n: usize) {
    for _ in 0..n {
        clock.advance(STEP);
        app.step().unwrap();
    }
}

/// A deck from `map`, with sound captured.
fn scene(map: &str) -> (App, ManualClock, Arc<Mutex<Captured>>) {
    let clock = ManualClock::new();
    let cap = Capture::new(RATE);
    let heard = cap.handle();
    let base = App::headless(80, 24)
        .clock(clock.clone())
        .with_plugin(AudioPlugin::new(cap));
    let mut app = deepcore::configure_playing(base, 1);
    let level = parse(map).unwrap();
    app.add_system(Stage::Startup, move |w: &mut World| {
        deepcore::load_level(w, level.clone(), 1)
    });
    step(&mut app, &clock, 2);
    (app, clock, heard)
}

fn played(heard: &Arc<Mutex<Captured>>) -> Vec<&'static str> {
    heard.lock().unwrap().played()
}

/// The spatial parameters of every play of `name`.
fn plays_of(heard: &Arc<Mutex<Captured>>, name: &str) -> Vec<Params> {
    heard
        .lock()
        .unwrap()
        .log
        .iter()
        .filter_map(|l| match &l.command {
            Command::Play { sound, params, .. } if sound.name() == name => Some(*params),
            _ => None,
        })
        .collect()
}

#[test]
fn every_sound_renders_cleanly() {
    let bank = SoundBank::new(RATE);
    let mut n = 0;
    for name in bank.names() {
        for k in 0..4 {
            let s = bank.get(name, k);
            assert_eq!(s.name(), *name);
            assert!(analysis::peak(s.samples()) <= 1.0, "{name} clips");
            assert!(analysis::rms(s.samples()) > 0.01, "{name} is silent");
            assert!(s.duration() < 3.0, "{name}: {} s", s.duration());
        }
        n += 1;
    }
    assert!(n >= 25, "{n} sounds");
}

#[test]
fn the_songs_play_without_clipping_at_every_intensity() {
    for (name, song) in songs() {
        let seconds = 8.0 * f64::from(song.steps_per_bar()) * song.step_seconds() / 2.0;
        for level in 0..=3u8 {
            let cmds = [
                (0, Command::Music(MusicCommand::Intensity(level))),
                (
                    0,
                    Command::Music(MusicCommand::Play {
                        song: SongRef(Arc::new(song.compile(RATE))),
                        fade: 0.0,
                        at_bar: false,
                    }),
                ),
            ];
            let out = render_offline(RATE, 8, &cmds, (seconds * f64::from(RATE)) as usize);
            let peak = analysis::peak(&out);
            assert!(peak < 1.0, "{name} at {level}: peak {peak}");
            assert!(analysis::rms(&out) > 0.02, "{name} at {level} is too quiet");
        }
    }
    assert_eq!(
        (song_for(1), song_for(4), song_for(6)),
        ("station", "depths", "core")
    );
}

#[test]
fn walls_muffle() {
    // two walls across the row: open, then one wall, then two
    let map = "map:\n###########\n#@..#..#..#\n#...#..#..#\n#########X#\n";
    let level = parse(map).unwrap();
    let world = deepcore::world::build(&level);
    world.read(|d| {
        let from = Vec2::new(1.5, 1.5);
        assert_eq!(
            occlusion(d, from, Vec2::new(3.5, 1.5), 0.6),
            0.0,
            "in the open"
        );
        let one = occlusion(d, from, Vec2::new(5.5, 1.5), 0.6);
        assert!(one > 0.4 && one < 1.0, "one wall: {one}");
        assert_eq!(
            occlusion(d, from, Vec2::new(8.5, 1.5), 0.6),
            1.0,
            "two walls"
        );
    });
}

#[test]
fn firing_is_heard() {
    let (mut app, clock, heard) = scene("map:\n##########\n#@.......#\n########X#\n");
    app.press(' ');
    step(&mut app, &clock, 3);
    assert!(played(&heard).contains(&"pistol"), "{:?}", played(&heard));
}

#[test]
fn creatures_are_heard_where_they_are_and_muffled_by_walls() {
    // a crawler in the open to the player's right (facing east: +y is to the right on screen)
    // and one behind a wall
    let map = "map:\n############\n#@...#.c...#\n#....#.....#\n#..c.......#\n##########X#\n";
    let (mut app, clock, heard) = scene(map);
    app.world_mut().resource_mut::<Player>().yaw = 0.0;
    for e in app.world_mut().resource_mut::<Enemies>().0.iter_mut() {
        e.mode = Mode::Hunt;
    }
    step(&mut app, &clock, 2);
    let calls = plays_of(&heard, "crawler");
    assert_eq!(calls.len(), 2, "{:?}", played(&heard));
    let sp: Vec<_> = calls.iter().map(|p| p.spatial.unwrap()).collect();
    let open = sp.iter().find(|s| s.pos.y > 3.0).unwrap();
    let walled = sp.iter().find(|s| s.pos.y < 2.0).unwrap();
    assert_eq!(open.occlusion, 0.0);
    assert!(walled.occlusion > 0.4, "{walled:?}");
    // and the walled one really is duller in the mix
    let mixed = |spatial| {
        let s = SoundBank::new(RATE).get("crawler", 0).clone();
        let l = termarc::audio::Listener::screen(Vec2::new(1.5, 1.5), 0.0);
        render_offline(
            RATE,
            4,
            &[
                (0, Command::Listener(l)),
                (
                    0,
                    Command::Play {
                        id: termarc::audio::VoiceId(1),
                        sound: s,
                        params: Params {
                            spatial: Some(spatial),
                            ..Default::default()
                        },
                    },
                ),
            ],
            12_000,
        )
    };
    // (the chitter is a narrow band near 3 kHz: the muffling shows as level, not tone)
    let mut clear = *walled;
    clear.occlusion = 0.0;
    let (w_rms, c_rms) = (analysis::rms(&mixed(*walled)), analysis::rms(&mixed(clear)));
    assert!(w_rms < c_rms * 0.6, "{w_rms} vs {c_rms}");
}

#[test]
fn deaths_doors_and_pickups_are_heard() {
    let map = "map:\n###########\n#@h..D..c.#\n#.........#\n#########X#\n";
    let (mut app, clock, heard) = scene(map);
    // walk over the health
    app.world_mut().resource_mut::<Player>().vitals.health = 50;
    app.world_mut().resource_mut::<Player>().pos = Vec2::new(2.5, 1.5);
    step(&mut app, &clock, 2);
    // open the door
    app.world_mut().resource_mut::<Doors>().0[0].opening = true;
    step(&mut app, &clock, 90);
    // kill the crawler
    app.world_mut().resource_mut::<Enemies>().0[0].mode = Mode::Dead;
    step(&mut app, &clock, 2);
    let p = played(&heard);
    for want in ["health", "door", "door-thunk", "death"] {
        assert!(p.contains(&want), "{want} missing from {p:?}");
    }
    let _ = app.world().resource::<Deck>();
}

#[test]
fn music_follows_the_fight() {
    // three crawlers at the far end of a long hall: out of earshot, so the music is calm
    let map = "map:\n##################################\n#@..............................c#\n#..............................c.#\n#...............................c#\n################################X#\n";
    let (mut app, clock, _heard) = scene(map);
    step(&mut app, &clock, 5);
    assert_eq!(app.world().resource::<Audio>().intensity(), 0, "calm");
    // they come for the player
    for (i, e) in app
        .world_mut()
        .resource_mut::<Enemies>()
        .0
        .iter_mut()
        .enumerate()
    {
        e.mode = Mode::Hunt;
        e.pos = Vec2::new(4.5 + i as f32, 2.5);
    }
    step(&mut app, &clock, 2);
    assert!(
        app.world().resource::<Audio>().intensity() >= 2,
        "three creatures close by"
    );
}

#[test]
fn pausing_muffles_and_dying_stops_the_music() {
    let (mut app, clock, heard) = scene("map:\n##########\n#@.......#\n########X#\n");
    app.press('p');
    step(&mut app, &clock, 2);
    {
        let h = heard.lock().unwrap();
        assert!(
            h.log
                .iter()
                .any(|l| matches!(l.command, Command::BusFilter { cutoff, .. } if cutoff < 1000.0))
        );
    }
    app.press('p');
    step(&mut app, &clock, 2);
    app.world_mut().resource_mut::<Player>().vitals.health = 0;
    step(&mut app, &clock, 3);
    let h = heard.lock().unwrap();
    assert!(h.played().contains(&"dead"));
    assert!(
        h.log
            .iter()
            .any(|l| matches!(l.command, Command::Music(MusicCommand::Stop { .. })))
    );
}

#[test]
fn sound_never_changes_the_game() {
    let map = "map:\n############\n#@..c..s...#\n#.....b....#\n##########X#\n";
    let run = |with_sound: bool| {
        let clock = ManualClock::new();
        let mut base = App::headless(60, 20).clock(clock.clone());
        if with_sound {
            base = base.with_plugin(AudioPlugin::new(Capture::new(RATE)));
        }
        let mut app = deepcore::configure_playing(base, 3);
        let level = parse(map).unwrap();
        app.add_system(Stage::Startup, move |w: &mut World| {
            deepcore::load_level(w, level.clone(), 1)
        });
        let mut sums = Vec::new();
        for f in 0..400 {
            if f % 9 == 0 {
                app.press(' ');
            }
            if f % 3 == 0 {
                app.press(KeyCode::Up);
            }
            clock.advance(STEP);
            app.step().unwrap();
            sums.push(deepcore::checksum(app.world()));
        }
        sums
    };
    assert_eq!(run(true), run(false));
}
