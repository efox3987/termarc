//! Combat: shots, sight, the chase, noise, blasts and damage.
#![allow(missing_docs)]

use std::time::Duration;

use deepcore::combat::{self, Arsenal, Vitals, Weapon};
use deepcore::enemies::{self, Enemies, Enemy, Kind, Mode, Nav};
use deepcore::level::{Tile, Wall, parse};
use deepcore::player::Player;
use deepcore::world::{self, Deck};
use proptest::prelude::*;
use termarc::prelude::*;
use termarc::render::raycast::{TextureSet, Vec3, WorldData};

fn deck(map: &str) -> Deck {
    let level = parse(map).unwrap();
    let world = world::build(&level);
    Deck {
        n: 1,
        level,
        world,
        textures: TextureSet::new(vec![]),
    }
}

fn solid(d: &WorldData, p: Vec3) -> bool {
    d.get(p.x.floor() as i32, p.y.floor() as i32)
        .is_none_or(|c| p.z < c.floor || p.z > c.top())
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    #[test]
    fn hitscan_matches_brute_force_marching(
        cells in prop::collection::vec(prop::bool::weighted(0.15), 100),
        bodies in prop::collection::vec((1.5f32..8.5, 1.5f32..8.5), 0..6),
        ox in 1.2f32..8.8, oy in 1.2f32..8.8, yaw in 0f32..std::f32::consts::TAU,
    ) {
        let mut map = String::from("map:\n");
        for y in 0..10 {
            for x in 0..10 {
                let edge = x == 0 || y == 0 || x == 9 || y == 9;
                let here = (ox.floor() as usize, oy.floor() as usize) == (x, y);
                map.push(if edge || (cells[y * 10 + x] && !here) { '#' } else if (x, y) == (1, 1) && !here { 'X' } else { '.' });
            }
            map.push('\n');
        }
        // a start somewhere (not used)
        let map = map.replacen('.', "@", 1);
        prop_assume!(map.contains('X'));
        let d = deck(&map);
        let es: Vec<Enemy> = bodies.iter().map(|&(x, y)| {
            let mut e = Enemy::new(Kind::Crawler, Point::new(0, 0), 0.0);
            e.pos = Vec2::new(x, y);
            e
        }).collect();
        let o = Vec3::new(ox, oy, 0.62);
        let dir = Vec2::new(yaw.cos(), yaw.sin());
        let (hit, t) = d.world.read(|w| combat::hitscan(w, &es, o, dir, 40.0));
        // march
        let r = Kind::Crawler.stats().radius;
        let (mut want, mut s) = (None, 0.0f32);
        d.world.read(|w| {
            while s < 40.0 {
                let p = o + Vec3::new(dir.x, dir.y, 0.0) * s;
                if let Some(i) = es.iter().position(|e| (e.pos - p.xy()).length() < r) {
                    want = Some(i);
                    break;
                }
                if solid(w, p) {
                    break;
                }
                s += 0.002;
            }
        });
        if want.is_some() || hit.is_some() {
            // the same body, unless two bodies (or a body and a wall) are within a march step
            prop_assert!(want == hit || (t - s).abs() < 0.01, "cast {:?} at {} vs march {:?} at {}", hit, t, want, s);
        } else {
            // the march can step over a ray that only clips a wall's corner (a sliver shorter
            // than its step); then the cast is earlier and the ray just past its hit is solid
            let grazed = t < s
                && d.world.read(|w| {
                    (1..=10).any(|k| solid(w, o + Vec3::new(dir.x, dir.y, 0.0) * (t + k as f32 * 0.0002)))
                });
            prop_assert!((t - s).abs() < 0.01 || grazed, "wall at {} vs {}", t, s);
        }
    }
}

#[test]
fn creatures_see_through_open_doors_not_walls() {
    let d = deck("map:\n###########\n#@...D...c#\n#.....#...#\n#########X#\n");
    let mut e = Enemy::new(Kind::Spitter, Point::new(9, 1), std::f32::consts::PI);
    d.world.read(|w| {
        assert!(
            !enemies::sees(w, &e, Vec2::new(1.5, 1.5), 0.62, true),
            "the door is shut"
        )
    });
    // open it
    d.world
        .set(5, 1, world::cell_for(&d.level, Point::new(5, 1), 0.0));
    d.world.read(|w| {
        assert!(
            enemies::sees(w, &e, Vec2::new(1.5, 1.5), 0.62, true),
            "the door is open"
        )
    });
    // the wall in row 2 blocks
    e.pos = Vec2::new(9.5, 2.5);
    d.world
        .read(|w| assert!(!enemies::sees(w, &e, Vec2::new(3.5, 2.5), 0.62, false)));
    // facing away: not seen unless close
    e.pos = Vec2::new(8.5, 1.5);
    e.yaw = 0.0;
    d.world
        .read(|w| assert!(!enemies::sees(w, &e, Vec2::new(1.5, 1.5), 0.62, true)));
}

#[test]
fn the_chase_follows_the_shortest_path() {
    // a wall between them: the crawler must go round through the gap at the bottom
    let map = "map:\n#########\n#@..#..c#\n#...#...#\n#.......#\n#######X#\n";
    let d = deck(map);
    let mut e = Enemy::new(Kind::Crawler, Point::new(7, 1), 0.0);
    e.mode = Mode::Hunt;
    let ppos = Vec2::new(1.5, 1.5);
    let nav = Nav::update(None, &d, ppos.floor_point());
    let shortest = nav.map.get(e.pos.floor_point());
    assert_eq!(shortest, 10);
    let mut cells = vec![e.pos.floor_point()];
    let mut steps = 0;
    d.world.read(|w| {
        while (e.pos - ppos).length() > 1.0 && steps < 2000 {
            enemies::think(&mut e, &d, w, &nav, (ppos, 0.62), 1.0 / 60.0);
            let c = e.pos.floor_point();
            if *cells.last().unwrap() != c {
                cells.push(c);
            }
            assert!(c.x != 4 || c.y >= 3, "through the wall at {c:?}");
            steps += 1;
        }
    });
    assert!(steps < 2000, "never arrived");
    // it visited no more cells than the shortest path (plus the last stretch straight in)
    assert!(cells.len() as i32 <= shortest + 2, "{cells:?}");
    // and arrived in about path / speed
    let t = steps as f32 / 60.0;
    assert!(
        t < (shortest as f32 + 1.0) / Kind::Crawler.stats().speed + 0.5,
        "{t}s"
    );
}

#[test]
fn noise_carries_along_open_paths_only() {
    let map = "map:\n#################\n#@.....c.....D.c#\n#...............#\n###############X#\n";
    let clock = ManualClock::new();
    let mut app = deepcore::configure_playing(App::headless(60, 20).clock(clock.clone()), 1);
    let level = parse(map).unwrap();
    app.add_system(Stage::Startup, move |w: &mut World| {
        deepcore::load_level(w, level.clone(), 1)
    });
    clock.advance(Duration::from_millis(17));
    app.step().unwrap();
    // face away from both so neither sees; fire once
    {
        let w = app.world_mut();
        w.resource_mut::<Player>().yaw = std::f32::consts::PI;
        let mut es = w.resource_mut::<Enemies>();
        for e in es.0.iter_mut() {
            e.yaw = 0.0;
        }
    }
    app.press(' ');
    clock.advance(Duration::from_millis(17));
    app.step().unwrap();
    let es = app.world().resource::<Enemies>().0.clone();
    // the near one (6 cells along open floor) heard it; the far one is 14 cells away by the
    // open lower row (the door in row 1 is shut), beyond the pistol's 12
    assert_eq!(es[0].mode, Mode::Hunt, "near: {:?}", es[0]);
    assert_eq!(es[1].mode, Mode::Idle, "far: {:?}", es[1]);
}

#[test]
fn blasts_open_cracked_rock_only() {
    let map = "map:\n#########\n#@..*%#X#\n#...*..##\n#########\n";
    let mut d = deck(map);
    let near = combat::cracked_near(&d, Vec2::new(3.5, 1.5), combat::BLAST_RADIUS);
    assert_eq!(near, vec![Point::new(4, 1), Point::new(4, 2)]);
    assert_eq!(combat::shatter(&mut d, &near), 2);
    assert!(matches!(d.level.tile(Point::new(4, 1)), Tile::Floor { .. }));
    assert_eq!(
        d.level.tile(Point::new(5, 1)),
        Tile::Wall(Wall::Panel),
        "panels don't break"
    );
    assert!(!d.world.cell(4, 1).unwrap().is_solid());
    // and blast damage falls off and is stopped by walls
    d.world.read(|w| {
        let at = Vec3::new(2.5, 1.5, 0.3);
        let near = combat::blast_damage(w, at, Vec2::new(2.6, 1.5), 0.6);
        let far = combat::blast_damage(w, at, Vec2::new(4.2, 1.5), 0.6);
        assert!(near > far && far > 0);
        assert_eq!(combat::blast_damage(w, at, Vec2::new(5.5, 2.5), 0.6), 0);
    });
}

#[test]
fn damage_armour_and_grace() {
    let mut v = Vitals {
        health: 100,
        armour: 10,
        grace: 0.0,
        since_hit: 9.0,
    };
    assert_eq!(v.take(30), 20, "armour took a third");
    assert_eq!((v.health, v.armour), (80, 0));
    assert_eq!(v.take(30), 0, "invulnerable for a moment");
    v.tick(combat::GRACE);
    assert_eq!(v.take(30), 30, "no armour left");
    v.tick(1.0);
    v.armour = 100;
    assert_eq!(v.take(200), 50, "can't lose more than you have");
    assert_eq!(v.health, 0);
    // creatures die and flinch
    let mut e = Enemy::new(Kind::Brute, Point::new(1, 1), 0.0);
    assert!(!combat::hurt(&mut e, 10, 0.0));
    assert!(matches!(e.mode, Mode::Pain(_)));
    assert!(combat::hurt(&mut e, 500, 0.9));
    assert_eq!(e.mode, Mode::Dead);
    assert!(!combat::hurt(&mut e, 5, 0.0), "already dead");
}

#[test]
fn weapons_switch_and_run_dry() {
    let mut a = Arsenal::default();
    assert!(!a.select(1), "not owned");
    a.owned[1] = true;
    a.ammo[1] = 3;
    assert!(a.select(1));
    assert_eq!(a.current, Weapon::Scattergun);
    assert_eq!(a.next(), Weapon::Pistol);
    assert_eq!(a.give_ammo(1, 100), Weapon::Scattergun.max_ammo() - 3);
}

#[test]
fn a_fight_on_the_gpu() {
    use termarc::gpu::{OffscreenBackend, device, image_io, reference};
    let Some(gpu) = device::shared() else { return };
    let map = "map:\n%%%%%%%%%%%%\n%L........L%\n%@...c..s..%\n%.......b..X\n%L...h....L%\n%%%%%%%%%%%%\n";
    let clock = ManualClock::new();
    let mut app = deepcore::configure_playing(
        App::new()
            .with_backend(OffscreenBackend::new(gpu, 100, 32, 14.0))
            .clock(clock.clone()),
        4,
    );
    let level = parse(map).unwrap();
    app.add_system(Stage::Startup, move |w: &mut World| {
        deepcore::load_level(w, level.clone(), 1)
    });
    for i in 0..50 {
        if i % 9 == 0 {
            app.press(' ');
        }
        clock.advance(Duration::from_millis(17));
        app.step().unwrap();
    }
    let g = app.backend_mut::<OffscreenBackend>().unwrap();
    let want = g.reference_scene();
    let got = g.last_image().unwrap();
    let d = reference::compare(&got.rgba, &want.rgba, 2);
    assert!(d.within(0.005), "{d:?}");
    if let Some(dir) = std::env::var_os("SCREENSHOT_DIR") {
        image_io::save_png(
            std::path::Path::new(&dir).join("deepcore-fight.png"),
            got.width,
            got.height,
            &got.rgba,
        )
        .unwrap();
    }
}
