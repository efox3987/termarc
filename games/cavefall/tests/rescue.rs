//! Rescuing miners: boarding, capacity, delivery, losses.
#![allow(missing_docs)]

mod common;

use cavefall::GameState;
use cavefall::rescue::{CAPACITY, Miner, RESCUE_POINTS, Rescue, Toast};
use common::{Game, RESCUE, START, TARGET};
use termarc::prelude::*;

fn miners(g: &Game) -> Vec<Miner> {
    g.app.world().query::<&Miner>().iter().copied().collect()
}
fn rescue(g: &Game) -> Rescue {
    *g.app.world().resource::<Rescue>()
}
fn toast(g: &Game) -> String {
    g.app.world().resource::<Toast>().text.clone()
}
fn aboard(g: &Game) -> u32 {
    g.ship().map_or(0, |(_, s)| s.passengers)
}

#[test]
fn miners_walk_over_and_climb_aboard() {
    let mut g = Game::with_miners(2);
    assert_eq!(miners(&g).len(), 2);
    assert_eq!(rescue(&g).total, 2);
    let homes: Vec<f32> = miners(&g).iter().map(|m| m.home).collect();
    assert!(homes[0] != homes[1], "they stand apart");
    g.land_on(RESCUE);
    g.seconds(1.5);
    assert_eq!(aboard(&g), 2);
    assert!(miners(&g).is_empty());
    assert!(toast(&g).contains("head for base"), "{}", toast(&g));
    let top = g.app.screen().unwrap().lines().next().unwrap().to_string();
    assert!(top.contains("MINERS 0/2▲2"), "{top}");
}

#[test]
fn leaving_early_sends_them_back_home() {
    let mut g = Game::with_miners(2);
    g.land_on(RESCUE);
    assert!(
        miners(&g).iter().any(|m| m.walking && m.x != m.home),
        "on their way"
    );
    g.hold('w');
    g.seconds(0.4);
    g.release('w');
    // fly off elsewhere (it would otherwise drop straight back onto the pad)
    g.place(Vec2::new(120.0, 40.0), Vec2::ZERO, 0.0);
    g.seconds(2.0);
    assert_eq!(aboard(&g), 0, "nobody made it aboard");
    for m in miners(&g) {
        assert!(
            (m.x - m.home).abs() < 1e-3 && !m.walking,
            "back home: {m:?}"
        );
    }
}

#[test]
fn delivering_the_last_miner_clears_the_cave() {
    let mut g = Game::with_miners(1);
    g.set_fuel(40.0);
    g.land_on(RESCUE);
    g.seconds(1.5);
    assert_eq!(aboard(&g), 1);
    g.set_fuel(40.0); // landing on the rescue pad refuelled; spend some again
    g.land_on(TARGET);
    assert_eq!(g.state(), GameState::LevelComplete);
    let r = rescue(&g);
    assert_eq!((r.rescued, r.lost, r.outstanding()), (1, 0, 0));
    let t = g.session().tally;
    assert_eq!((t.landing, t.fuel, t.perfect), (1_000, 400, 250));
    assert_eq!(g.session().score, RESCUE_POINTS + t.total());
    assert!(g.app.screen().unwrap().contains("miners rescued 1/1"));
}

#[test]
fn base_is_not_enough_while_miners_wait() {
    let mut g = Game::with_miners(2);
    g.land_on(TARGET);
    assert_eq!(g.state(), GameState::Playing);
    assert_eq!(toast(&g), "2 miner(s) still waiting");
    assert_eq!(g.session().score, 0);
}

#[test]
fn capacity_limits_a_trip() {
    let mut g = Game::with_miners(4);
    g.land_on(RESCUE);
    g.seconds(3.0);
    assert_eq!(aboard(&g), CAPACITY);
    let left = miners(&g);
    assert_eq!(left.len(), 1);
    assert!(
        (left[0].x - left[0].home).abs() < 1e-3,
        "the one left behind waits at home"
    );
    // first trip
    g.land_on(TARGET);
    assert_eq!(g.state(), GameState::Playing);
    assert!(
        toast(&g).starts_with("3 rescued (+1500), 1 still waiting"),
        "{}",
        toast(&g)
    );
    assert_eq!(aboard(&g), 0);
    // second trip
    g.land_on(RESCUE);
    g.seconds(2.0);
    assert_eq!(aboard(&g), 1);
    g.land_on(TARGET);
    assert_eq!(g.state(), GameState::LevelComplete);
    assert_eq!(rescue(&g).rescued, 4);
}

#[test]
fn passengers_make_the_ship_sluggish() {
    let climb = |passengers: u32| {
        let mut g = Game::new();
        for s in g.app.world().query::<&mut cavefall::ship::Ship>().iter() {
            s.passengers = passengers;
        }
        g.hold('w');
        g.seconds(1.0);
        g.ship().unwrap().0.pos.y
    };
    let (empty, full) = (climb(0), climb(CAPACITY));
    assert!(
        full > empty + 3.0,
        "a full ship climbs less: {empty} vs {full}"
    );
}

#[test]
fn crashing_loses_the_passengers() {
    let mut g = Game::with_miners(1);
    g.land_on(RESCUE);
    g.seconds(1.5);
    assert_eq!(aboard(&g), 1);
    g.place(Vec2::new(120.0, 70.0), Vec2::new(0.0, 60.0), 0.0);
    g.seconds(0.5);
    assert_eq!(g.state(), GameState::Crashed);
    assert_eq!(rescue(&g).lost, 1);
    g.seconds(cavefall::RESPAWN_DELAY + 0.5);
    let (b, s) = g.ship().unwrap();
    assert_eq!(s.passengers, 0);
    assert!(
        (b.pos.x - 65.5).abs() < 1.0,
        "respawned on the rescue pad, the last checkpoint"
    );
    // nobody left to save: the base finishes the cave
    g.land_on(TARGET);
    assert_eq!(g.state(), GameState::LevelComplete);
    assert!(g.app.screen().unwrap().contains("(1 lost)"));
    let _ = START;
}
