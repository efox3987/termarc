//! Cavefall's sound: the bank, the song, the engine, charges, rubble, landing and rescue.
#![allow(missing_docs)]

mod common;

use std::sync::{Arc, Mutex};

use cavefall::audio::{RUBBLE_PER_SECOND, SoundBank, engine_level, song};
use cavefall::charges;
use common::{Game, RESCUE, TARGET};
use termarc::audio::{Captured, Command, MusicCommand, SongRef, Target, analysis, render_offline};
use termarc::prelude::*;

const RATE: u32 = 48_000;

fn played(h: &Arc<Mutex<Captured>>) -> Vec<&'static str> {
    h.lock().unwrap().played()
}

fn count(h: &Arc<Mutex<Captured>>, name: &str) -> usize {
    played(h).iter().filter(|n| **n == name).count()
}

#[test]
fn every_sound_renders_cleanly() {
    let bank = SoundBank::new(RATE);
    for name in bank.names() {
        for k in 0..4 {
            let s = bank.get(name, k);
            assert!(analysis::peak(s.samples()) <= 1.0, "{name} clips");
            assert!(analysis::rms(s.samples()) > 0.01, "{name} is silent");
        }
    }
}

#[test]
fn the_song_stays_below_full_scale_at_every_intensity() {
    let song = song();
    let seconds = 4.0 * f64::from(song.steps_per_bar()) * song.step_seconds();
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
        assert!(
            analysis::peak(&out) < 1.0,
            "level {level}: {}",
            analysis::peak(&out)
        );
    }
}

#[test]
fn the_engine_follows_the_throttle() {
    // louder with thrust; pitch never falls as speed rises
    assert!(engine_level(true, 0.0).0 > engine_level(false, 0.0).0);
    let mut last = 0.0;
    for v in [0.0, 10.0, 30.0, 60.0, 80.0, 200.0] {
        let p = engine_level(true, v).1;
        assert!(p >= last, "{v}: {p}");
        last = p;
    }
    assert!(engine_level(true, 80.0).1 > engine_level(true, 0.0).1);
    // and in the game: holding thrust raises the engine voice
    let (mut g, heard) = Game::heard(0);
    g.frames(5);
    g.hold('w');
    g.frames(10);
    let h = heard.lock().unwrap();
    let up = h.log.iter().any(|l| {
        matches!(l.command, Command::Set { tween, .. } if tween.target == Target::Volume && tween.value > 0.5)
    });
    assert!(up, "the engine voice was turned up");
}

#[test]
fn a_charge_launches_and_booms() {
    let (mut g, heard) = Game::heard(0);
    g.app
        .world()
        .resource_mut::<Terrain>()
        .fill(Rect::new(2, 40, 40, 6), true);
    g.seconds(0.5);
    g.key('f');
    g.seconds(1.0);
    assert_eq!(count(&heard, "launch"), 1);
    assert_eq!(count(&heard, "blast"), 1, "{:?}", played(&heard));
}

#[test]
fn rubble_is_heard_but_rate_limited() {
    let (mut g, heard) = Game::heard(0);
    // three stalactites, severed at the root: a lot of rock comes down at once
    for x in [40, 60, 110] {
        g.app
            .world()
            .resource_mut::<Terrain>()
            .fill(Rect::new(x, 2, 10, 40), true);
    }
    g.frames(2);
    for x in [45.0, 65.0, 115.0] {
        charges::detonate(g.app.world_mut(), Vec2::new(x, 5.0));
    }
    let seconds = 4.0;
    g.seconds(seconds);
    let n = count(&heard, "rubble");
    assert!(n > 0, "rubble landed: {:?}", played(&heard));
    assert!(
        n as f32 <= RUBBLE_PER_SECOND * (seconds + 0.5) + 1.0,
        "{n} knocks in {seconds} s"
    );
}

#[test]
fn landing_rescue_and_crashing_are_heard() {
    let (mut g, heard) = Game::heard(2);
    g.land_on(RESCUE);
    g.seconds(3.0);
    assert!(count(&heard, "land") >= 1, "{:?}", played(&heard));
    assert!(count(&heard, "board") >= 1, "{:?}", played(&heard));
    g.land_on(TARGET);
    g.seconds(1.0);
    // a crash: straight into the floor, fast
    let (mut g2, heard2) = Game::heard(0);
    g2.place(Vec2::new(30.0, 60.0), Vec2::new(0.0, 80.0), 0.0);
    g2.seconds(1.0);
    assert_eq!(count(&heard2, "crash"), 1, "{:?}", played(&heard2));
}

#[test]
fn low_fuel_beeps() {
    let (mut g, heard) = Game::heard(0);
    g.set_fuel(10.0);
    g.place(Vec2::new(30.0, 40.0), Vec2::ZERO, 0.0);
    g.seconds(2.5);
    let n = count(&heard, "low-fuel");
    assert!((2..=3).contains(&n), "{n}");
}

#[test]
fn sound_never_changes_the_game() {
    let run = |sound: bool| {
        let mut g = if sound {
            Game::heard(1).0
        } else {
            Game::with_miners(1)
        };
        let mut sums = Vec::new();
        for f in 0..300 {
            if f % 40 == 0 {
                g.key('f');
            }
            if f % 7 == 0 {
                g.app.press('w');
            }
            g.frames(1);
            sums.push(cavefall::checksum(g.app.world()));
        }
        sums
    };
    assert_eq!(run(true), run(false));
}
