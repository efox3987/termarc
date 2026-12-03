//! Mining charges and the destruction they cause.
#![allow(missing_docs)]

mod common;

use cavefall::GameState;
use cavefall::charges::{self, Charge, MAX_CHARGES};
use cavefall::rescue::{Miner, Rescue, Toast};
use cavefall::ship::CrashCause;
use common::{FUEL, Game, RESCUE};
use termarc::prelude::*;

fn live_charges(g: &Game) -> usize {
    g.app.world().query::<&Charge>().iter().count()
}
fn rock(g: &Game) -> usize {
    g.app.world().resource::<Terrain>().solid_count()
}
fn set_charges(g: &mut Game, n: u32) {
    for s in g.app.world().query::<&mut cavefall::ship::Ship>().iter() {
        s.charges = n;
    }
}
/// A stalactite hanging from the ceiling over the rescue pad (x=65): x 60..70, y 2..42.
fn hang_stalactite(g: &mut Game) {
    g.app
        .world()
        .resource_mut::<Terrain>()
        .fill(Rect::new(60, 2, 10, 40), true);
    g.frames(1);
}

#[test]
fn a_charge_flies_up_and_blasts_the_rock_overhead() {
    let mut g = Game::new();
    // a shelf off the left wall, above the start pad (x=30)
    g.app
        .world()
        .resource_mut::<Terrain>()
        .fill(Rect::new(2, 40, 40, 6), true);
    g.seconds(1.0);
    let before = rock(&g);
    g.key('f');
    assert_eq!(live_charges(&g), 1);
    assert_eq!(g.ship().unwrap().1.charges, MAX_CHARGES - 1);
    g.seconds(1.0);
    assert_eq!(live_charges(&g), 0, "it went off");
    assert!(
        rock(&g) < before - 20,
        "a crater in the shelf: {} -> {}",
        before,
        rock(&g)
    );
    assert!(
        g.app
            .world()
            .resource::<Terrain>()
            .is_solid(Point::new(5, 43)),
        "the rest still hangs on"
    );
    assert_eq!(g.state(), GameState::Playing, "far enough from the blast");
}

#[test]
fn an_empty_rack_fires_nothing() {
    let mut g = Game::new();
    set_charges(&mut g, 0);
    g.key('f');
    assert_eq!(live_charges(&g), 0);
}

#[test]
fn the_fuse_sets_it_off_in_mid_air() {
    let mut g = Game::new();
    let before = rock(&g);
    charges::spawn_charge(g.app.world_mut(), Vec2::new(100.0, 20.0), Vec2::ZERO);
    g.seconds(charges::FUSE - 0.2);
    assert_eq!(live_charges(&g), 1);
    let fell_to = g
        .app
        .world()
        .query::<(&RigidBody, &Charge)>()
        .iter()
        .next()
        .unwrap()
        .0
        .pos
        .y;
    assert!(
        fell_to > 25.0 && fell_to < 60.0,
        "falling slowly: {fell_to}"
    );
    g.seconds(0.4);
    assert_eq!(live_charges(&g), 0);
    assert_eq!(rock(&g), before, "nothing to carve in open air");
    assert!(g.app.world().resource::<Particles>().len() > 20);
}

#[test]
fn firing_point_blank_destroys_the_ship() {
    let mut g = Game::new();
    // nose against the pillar (x=150..158)
    g.place(
        Vec2::new(143.0, 60.0),
        Vec2::ZERO,
        std::f32::consts::FRAC_PI_2,
    );
    g.key('f');
    g.frames(5);
    assert_eq!(g.state(), GameState::Crashed);
    assert_eq!(g.session().last_crash.unwrap().0, CrashCause::OwnBlast);
}

#[test]
fn landing_on_a_pad_rearms() {
    let mut g = Game::new();
    set_charges(&mut g, 1);
    g.land_on(FUEL);
    assert_eq!(g.ship().unwrap().1.charges, MAX_CHARGES);
}

#[test]
fn a_severed_stalactite_crushes_the_miners_below() {
    let mut g = Game::with_miners(2);
    hang_stalactite(&mut g);
    charges::detonate(g.app.world_mut(), Vec2::new(65.0, 5.0)); // cut its root
    assert!(
        g.app.world().query::<&Rubble>().iter().count() > 0,
        "it came loose"
    );
    g.seconds(4.0);
    let r = *g.app.world().resource::<Rescue>();
    assert!(r.lost >= 1, "at least one miner was under it: {r:?}");
    assert_eq!(
        g.app.world().query::<&Miner>().iter().count() as u32,
        r.total - r.lost
    );
    assert!(g.app.world().resource::<Toast>().text.contains("crushed"));
}

#[test]
fn a_severed_stalactite_crushes_the_ship_below() {
    let mut g = Game::new();
    hang_stalactite(&mut g);
    g.land_on(RESCUE);
    charges::detonate(g.app.world_mut(), Vec2::new(65.0, 5.0));
    g.seconds(3.0);
    assert_eq!(
        g.session().last_crash.map(|c| c.0),
        Some(CrashCause::Rubble)
    );
}

#[test]
fn blasts_kill_miners_nearby() {
    let mut g = Game::with_miners(2);
    charges::detonate(g.app.world_mut(), Vec2::new(65.0, 74.0)); // both miners within 10 dots
    g.frames(1);
    assert_eq!(g.app.world().resource::<Rescue>().lost, 2);
    assert_eq!(
        g.app.world().resource::<Toast>().text,
        "2 miners were killed in the blast!"
    );
}

#[test]
fn hud_shows_the_rack() {
    let mut g = Game::new();
    set_charges(&mut g, 4);
    g.frames(2);
    let top = g.app.screen().unwrap().lines().next().unwrap().to_string();
    assert!(top.contains("◆◆◆◆◇◇"), "{top}");
    assert!(top.contains("SCORE"), "the HUD fits in 80 columns: {top}");
}

#[test]
fn one_charge_shatters_a_whole_plug() {
    let mut g = Game::new();
    // a plug of cracked rock standing on the floor between the fuel pad and the pillar
    let plug = cavefall::level::Plug {
        center: Vec2::new(125.0, 72.0),
        radius: 9.0,
    };
    {
        let w = g.app.world();
        let mut t = w.resource_mut::<Terrain>();
        for y in 60..85 {
            for x in 112..140 {
                if plug.contains(Point::new(x, y)) {
                    t.set(Point::new(x, y), true);
                }
            }
        }
        drop(t);
        w.resource_mut::<cavefall::level::Level>().plugs.push(plug);
    }
    g.frames(1);
    let before = rock(&g);
    charges::detonate(g.app.world_mut(), Vec2::new(125.0 - 9.0, 68.0)); // its left edge
    g.frames(1);
    let t = g.app.world().resource::<Terrain>();
    assert!(
        !t.is_solid_at(Vec2::new(125.0, 66.0)) && !t.is_solid_at(Vec2::new(131.0, 72.0)),
        "the far side is gone too"
    );
    assert!(
        before - rock(&g) > 150,
        "the whole plug: {} tiles",
        before - rock(&g)
    );
    assert!(
        g.app
            .world()
            .resource::<cavefall::level::Level>()
            .plugs
            .is_empty()
    );
    assert_eq!(
        g.app.world().query::<&Rubble>().iter().count(),
        0,
        "it turns to dust, not rubble"
    );
    assert_eq!(
        g.app.world().resource::<Toast>().text,
        "the cracked rock shatters!"
    );
}

#[test]
fn a_late_blast_cannot_undo_a_cleared_cave() {
    let mut g = Game::new();
    g.land_on(common::TARGET);
    assert_eq!(g.state(), GameState::LevelComplete);
    let score = g.session().score;
    // a charge fired just before touchdown goes off right by the landed ship
    let at = g.ship().unwrap().0.pos + Vec2::new(3.0, 0.0);
    charges::detonate(g.app.world_mut(), at);
    g.seconds(3.0);
    assert_eq!(g.state(), GameState::LevelComplete);
    assert!(
        g.ship().is_some(),
        "the ship survives: the cave is already won"
    );
    assert_eq!(g.session().last_crash, None);
    assert_eq!(g.session().score, score);
}
