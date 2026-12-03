//! Progression: deeper caves, the end-of-cave tally, extra ships, high scores.
#![allow(missing_docs)]

mod common;

use cavefall::level::Level;
use cavefall::progress::{Difficulty, EXTRA_SHIP_EVERY, HighScores, MAX_LIVES};
use cavefall::rescue::Toast;
use cavefall::{GameState, Session};
use common::{Game, RESCUE, TARGET};
use termarc::prelude::*;

fn level(g: &Game) -> Level {
    g.app.world().resource::<Level>().clone()
}
fn session_mut(g: &mut Game) -> termarc::ecs::ResMut<'_, Session> {
    g.app.world().resource_mut::<Session>()
}
fn crash(g: &mut Game) {
    g.place(Vec2::new(120.0, 70.0), Vec2::new(0.0, 60.0), 0.0);
    g.seconds(0.5);
    assert_eq!(g.state(), GameState::Crashed);
}

#[test]
fn clearing_a_cave_shows_the_tally_and_leads_deeper() {
    let mut g = Game::with_miners(1);
    g.land_on(RESCUE);
    g.seconds(1.5);
    g.set_fuel(30.0);
    g.land_on(TARGET);
    assert_eq!(g.state(), GameState::LevelComplete);
    let screen = g.app.screen().unwrap();
    for want in [
        "CAVE 1 CLEARED",
        "landing",
        "fuel left",
        "par 1:05",
        "nobody lost",
        "250",
        "Enter: on to cave 2",
    ] {
        assert!(screen.contains(want), "missing {want:?}:\n{screen}");
    }
    g.key(KeyCode::Enter);
    assert_eq!(g.state(), GameState::Playing);
    let l = level(&g);
    assert_eq!(l.number, 2);
    let d = Difficulty::for_cave(2);
    assert!(l.plugs.len() <= d.max_plugs);
    assert_eq!(g.session().cave_time, 0.0, "the clock restarts");
}

#[test]
fn the_clock_only_runs_while_flying() {
    let mut g = Game::new();
    g.seconds(1.0);
    let t = g.session().cave_time;
    assert!((t - 1.0).abs() < 0.05, "{t}");
    g.key('p');
    g.seconds(2.0);
    assert!(
        (g.session().cave_time - t).abs() < 0.05,
        "paused: no time passes"
    );
}

#[test]
fn deeper_caves_burn_fuel_faster() {
    let burn = |cave: u32| {
        let mut g = Game::new();
        g.app.world().resource_mut::<Level>().number = cave;
        g.hold('w');
        g.seconds(1.0);
        100.0 - g.ship().unwrap().1.fuel
    };
    let (shallow, deep) = (burn(1), burn(6));
    let ratio = deep / shallow;
    assert!(
        (ratio - Difficulty::for_cave(6).burn).abs() < 0.05,
        "{shallow} vs {deep}"
    );
}

#[test]
fn an_extra_ship_every_ten_thousand() {
    let mut g = Game::with_miners(1);
    session_mut(&mut g).score = EXTRA_SHIP_EVERY - 100;
    let lives = g.session().lives;
    g.land_on(RESCUE);
    g.seconds(1.5);
    g.land_on(TARGET); // 500 for the miner crosses the line
    assert_eq!(g.session().lives, lives + 1);
    assert_eq!(g.app.world().resource::<Toast>().text, "extra ship!");
}

#[test]
fn ships_are_capped() {
    let mut g = Game::new();
    session_mut(&mut g).lives = MAX_LIVES;
    session_mut(&mut g).score = EXTRA_SHIP_EVERY - 1;
    g.land_on(TARGET);
    assert_eq!(g.session().lives, MAX_LIVES);
}

#[test]
fn game_over_records_a_high_score_and_the_title_shows_it() {
    let mut g = Game::new();
    session_mut(&mut g).score = 4_321;
    session_mut(&mut g).lives = 1;
    crash(&mut g);
    g.seconds(cavefall::RESPAWN_DELAY + 0.5);
    assert_eq!(g.state(), GameState::GameOver);
    let scores = g.app.world().resource::<HighScores>().clone();
    assert_eq!(scores.last, Some(0));
    assert_eq!(scores.entries[0].score, 4_321);
    assert_eq!(scores.entries[0].cave, 1);
    let screen = g.app.screen().unwrap();
    assert!(
        screen.contains("a new high score!") && screen.contains("HIGH SCORES"),
        "{screen}"
    );
    assert!(screen.contains("▶ 1.    4321"), "{screen}");
    g.key(KeyCode::Enter);
    assert_eq!(g.state(), GameState::Title);
    assert!(g.app.screen().unwrap().contains("best 4321"));
    // a fresh run starts from scratch
    g.key(KeyCode::Enter);
    assert_eq!(
        (g.session().score, g.session().lives),
        (0, cavefall::START_LIVES)
    );
}

#[test]
fn quitting_mid_run_still_counts() {
    let mut g = Game::new();
    session_mut(&mut g).score = 700;
    g.key('p');
    g.key('q');
    assert_eq!(g.state(), GameState::Title);
    assert_eq!(g.app.world().resource::<HighScores>().best(), 700);
}

#[test]
fn scores_persist_across_runs_of_the_game() {
    let dir = std::env::temp_dir().join(format!("cavefall-progress-{}", std::process::id()));
    let path = dir.join("scores");
    let _ = std::fs::remove_dir_all(&dir);
    for score in [300, 900] {
        let mut g = Game::new();
        g.app.world_mut().insert_resource(HighScores::load(&path));
        session_mut(&mut g).score = score;
        g.key('p');
        g.key('q');
    }
    let saved = HighScores::load(&path);
    let scores: Vec<u64> = saved.entries.iter().map(|e| e.score).collect();
    assert_eq!(scores, [900, 300]);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn an_unwritable_table_is_reported_not_fatal() {
    let dir = std::env::temp_dir().join(format!("cavefall-blocked-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let blocker = dir.join("file");
    std::fs::write(&blocker, "not a directory").unwrap();
    let mut g = Game::new();
    // the table's directory would have to be inside a regular file
    g.app
        .world_mut()
        .insert_resource(HighScores::load(blocker.join("scores")));
    session_mut(&mut g).score = 50;
    session_mut(&mut g).lives = 1;
    crash(&mut g);
    g.seconds(cavefall::RESPAWN_DELAY + 0.5);
    assert_eq!(g.state(), GameState::GameOver);
    assert!(g.app.screen().unwrap().contains("scores not saved"));
    let _ = std::fs::remove_dir_all(&dir);
}
