//! End to end on generated caves: blast the plugs open, rescue every miner, clear the cave,
//! and go deeper. The ship is set down on each pad rather than flown there (flying is covered
//! by the flight tests and the reachability proptest); what this checks is that the pieces fit
//! together on real caves, including that blasted plugs stay open once their rubble settles.
#![allow(missing_docs)]

mod common;

use cavefall::GameState;
use cavefall::charges::detonate;
use cavefall::level::{Level, PadKind, flyable};
use cavefall::rescue::{CAPACITY, Miner, Rescue};
use common::Game;
use termarc::prelude::*;

fn level(g: &Game) -> Level {
    g.app.world().resource::<Level>().clone()
}

/// Blast every plug open, as a player would: one charge striking each plug's edge from the
/// tunnel, on the side where open air lies just beyond it (nearest the start pad, if there are
/// several). Returns how many charges it took.
fn blast_plugs(g: &mut Game) -> usize {
    let mut used = 0;
    while let Some(plug) = level(g).plugs.first().copied() {
        used += 1;
        assert!(used <= 10, "plugs won't shatter");
        let start = level(g).pad(PadKind::Start).spawn();
        let t = g.app.world().resource::<Terrain>().clone();
        let edge = (0..64)
            .map(|k| Vec2::from_angle(k as f32 * std::f32::consts::TAU / 64.0))
            .filter(|d| !t.is_solid_at(plug.center + *d * (plug.radius + 3.0)))
            .map(|d| plug.center + d * plug.radius)
            .min_by(|a, b| a.distance(start).total_cmp(&b.distance(start)))
            .expect("a plug sits in a tunnel, with air on some side");
        detonate(g.app.world_mut(), edge);
        g.frames(2);
    }
    g.seconds(6.0); // let any loosened rock fall and settle
    used
}

fn waiting_on(g: &Game, pad: usize) -> usize {
    g.app
        .world()
        .query::<&Miner>()
        .iter()
        .filter(|m| m.pad == pad)
        .count()
}

fn clear_cave(g: &mut Game, seed: u64) {
    let l = level(g);
    let ctx = format!("seed {seed} cave {}", l.number);
    let before = g.app.world().resource::<Terrain>().clone();
    if !l.plugs.is_empty() {
        let used = blast_plugs(g);
        assert!(
            (1..=l.plugs.len()).contains(&used),
            "{ctx}: at most one charge per plug, took {used}"
        );
    }
    let t = g.app.world().resource::<Terrain>().clone();
    if !flyable(&t, &l) {
        let mut cleared = before.clone();
        for plug in &l.plugs {
            cleared.carve_circle(plug.center, plug.radius + 1.0);
        }
        eprintln!(
            "{ctx}: flyable with plugs carved cleanly: {}",
            flyable(&cleared, &l)
        );
        let mut grown = Vec::new();
        for y in 0..t.height() {
            for x in 0..t.width() {
                let p = Point::new(x, y);
                if t.is_solid(p) && !before.is_solid(p) {
                    grown.push(p);
                }
            }
        }
        eprintln!(
            "{ctx}: {} new solid tiles, e.g. {:?}",
            grown.len(),
            &grown[..grown.len().min(8)]
        );
        for (i, pad) in l.pads.iter().enumerate() {
            let only = Level {
                pads: vec![l.pads[l.pad_index(PadKind::Start)], *pad],
                ..l.clone()
            };
            eprintln!("pad {i} {pad:?} reachable: {}", flyable(&t, &only));
        }
        for plug in &l.plugs {
            let r = plug.radius as i32 + 6;
            let c = plug.center.floor_point();
            eprintln!("{ctx}: plug {plug:?}");
            for y in c.y - r..=c.y + r {
                let row: String = (c.x - r..=c.x + r)
                    .map(|x| match t.tile(Point::new(x, y)) {
                        termarc::physics::Tile::Empty => '.',
                        termarc::physics::Tile::Rock if plug.contains(Point::new(x, y)) => 'P',
                        termarc::physics::Tile::Rock => '#',
                        termarc::physics::Tile::Bedrock => 'B',
                    })
                    .collect();
                eprintln!("{row}");
            }
        }
        panic!("{ctx}: every pad reachable after blasting the plugs");
    }
    if g.state() != GameState::Playing {
        let ship = g.ship().map(|(b, _)| b.pos);
        let start = l.pad(PadKind::Start).spawn();
        let crash = g.session().last_crash;
        panic!(
            "{ctx}: {crash:?}; ship {ship:?} start {start:?}; plugs {:?}",
            l.plugs
        );
    }
    let total = g.app.world().resource::<Rescue>().total;
    assert_eq!(total as usize, l.miners.len(), "{ctx}");
    let target = l.pad_index(PadKind::Target);
    let rescue_pads: Vec<usize> = (0..l.pads.len())
        .filter(|i| l.pads[*i].kind == PadKind::Rescue)
        .collect();
    let mut trips = 0;
    while g.app.world().query::<&Miner>().iter().count() > 0 {
        trips += 1;
        assert!(trips <= 6, "{ctx}: too many trips");
        for &pad in &rescue_pads {
            if waiting_on(g, pad) > 0 && g.ship().is_some_and(|(_, s)| s.passengers < CAPACITY) {
                g.land_on(pad);
                g.seconds(2.5);
            }
        }
        g.land_on(target);
    }
    if g.state() == GameState::Playing {
        g.land_on(target); // nobody aboard (everyone was delivered on the last trip already)
    }
    assert_eq!(g.state(), GameState::LevelComplete, "{ctx}");
    let r = *g.app.world().resource::<Rescue>();
    assert_eq!((r.rescued, r.lost), (total, 0), "{ctx}: everyone saved");
    assert_eq!(g.session().tally.perfect, u64::from(total) * 250, "{ctx}");
}

#[test]
fn four_caves_deep_on_several_seeds() {
    play(&[3, 11, 2024], 4);
}

/// The long version (run by `scripts/ci.sh` in release).
#[test]
#[ignore]
fn six_caves_deep_on_many_seeds() {
    play(&(100..125).collect::<Vec<u64>>(), 6);
}

fn play(seeds: &[u64], caves: u32) {
    for &seed in seeds {
        let mut g = Game::generated(seed);
        for cave in 1..=caves {
            assert_eq!(level(&g).number, cave);
            clear_cave(&mut g, seed);
            g.key(KeyCode::Enter);
        }
        assert_eq!(level(&g).number, caves + 1);
        assert_eq!(g.session().last_crash, None, "no ship lost on the way");
        assert!(g.session().lives >= cavefall::START_LIVES);
        assert!(g.session().score > u64::from(caves) * 1_000);
    }
}
