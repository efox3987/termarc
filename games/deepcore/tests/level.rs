//! The deck format.
#![allow(missing_docs)]

use deepcore::level::*;
use std::collections::{BTreeSet, VecDeque};

use deepcore::world;
use termarc::prelude::{Color, Point};

#[test]
fn every_deck_parses() {
    for (i, src) in DECKS.iter().enumerate() {
        let l = parse(src).unwrap_or_else(|e| panic!("deck {}: {e}", i + 1));
        assert!(!l.exits.is_empty());
        assert!(matches!(l.tile(l.start), Tile::Floor { .. }));
    }
}

#[test]
fn the_legend() {
    let l = parse(
        "name: Test\nfacing: south\nmap:\n\
         #%=|!*\n\
         .,:12L\n\
         DRBY@X\n\
         csbwho\n\
         mgeqru\n\
         ypzx..\n",
    )
    .unwrap();
    assert_eq!(l.name, "Test");
    assert_eq!(l.facing, std::f32::consts::FRAC_PI_2);
    assert_eq!((l.width, l.height), (6, 6));
    let walls: Vec<Tile> = (0..6).map(|x| l.tile(Point::new(x, 0))).collect();
    assert_eq!(
        walls,
        [
            Wall::Rock,
            Wall::Panel,
            Wall::Grate,
            Wall::Pipes,
            Wall::Hazard,
            Wall::Cracked
        ]
        .map(Tile::Wall)
    );
    assert_eq!(
        l.tile(Point::new(1, 1)),
        Tile::Floor {
            height: 0.0,
            ceiling: CEILING,
            grate: true
        }
    );
    assert_eq!(
        l.tile(Point::new(2, 1)),
        Tile::Floor {
            height: 0.0,
            ceiling: HIGH_CEILING,
            grate: false
        }
    );
    assert_eq!(
        l.tile(Point::new(4, 1)),
        Tile::Floor {
            height: 2.0 * STEP,
            ceiling: CEILING + 2.0 * STEP,
            grate: false
        },
        "raised floors keep their head room"
    );
    assert_eq!(l.lamps, vec![Point::new(5, 1)]);
    assert_eq!(
        l.doors,
        vec![
            (Point::new(0, 2), None),
            (Point::new(1, 2), Some(Key::Red)),
            (Point::new(2, 2), Some(Key::Blue)),
            (Point::new(3, 2), Some(Key::Yellow)),
        ]
    );
    assert_eq!(
        (l.start, l.exits.clone()),
        (Point::new(4, 2), vec![Point::new(5, 2)])
    );
    let things: Vec<Thing> = l.things.iter().map(|t| t.0).collect();
    assert_eq!(
        things,
        vec![
            Thing::Crawler,
            Thing::Spitter,
            Thing::Brute,
            Thing::Warden,
            Thing::Health,
            Thing::Armour,
            Thing::Rivets,
            Thing::Shells,
            Thing::Cells,
            Thing::Charges,
            Thing::Keycard(Key::Red),
            Thing::Keycard(Key::Blue),
            Thing::Keycard(Key::Yellow),
            Thing::Scattergun,
            Thing::ArcCutter,
            Thing::Launcher,
        ]
    );
    // short rows are padded with rock; outside the map is rock
    let l = parse("map:\n@X\n#\n").unwrap();
    assert_eq!(l.tile(Point::new(1, 1)), Tile::Wall(Wall::Rock));
    assert_eq!(l.tile(Point::new(-1, 0)), Tile::Wall(Wall::Rock));
}

#[test]
fn errors_say_where() {
    let e = parse("name: x\nmap:\n#@#\n#Q#\n#X#\n").unwrap_err();
    assert_eq!((e.line, e.col), (4, 2));
    assert!(e.message.contains("'Q'"), "{e}");
    assert_eq!(e.to_string(), "4:2: unknown map character 'Q'");
    let e = parse("name: x\ncolour: red\nmap:\n@X\n").unwrap_err();
    assert_eq!((e.line, e.col), (2, 1));
    let e = parse("facing: up\nmap:\n@X\n").unwrap_err();
    assert_eq!((e.line, e.col), (1, 9));
    let e = parse("map:\n@.@X\n").unwrap_err();
    assert_eq!((e.line, e.col), (2, 3));
    assert!(
        parse("map:\n..X\n")
            .unwrap_err()
            .message
            .contains("no start")
    );
    assert!(
        parse("map:\n.@.\n")
            .unwrap_err()
            .message
            .contains("no exit")
    );
    assert!(parse("name: x\n").unwrap_err().message.contains("map:"));
    // comments and blank lines are fine anywhere before the map
    assert!(parse("; hello\n\nname: y\n; more\nmap:\n@X\n").is_ok());
}

#[test]
fn headers_set_the_mood() {
    let l = parse("ambient: 10 20 30\nfog: 1 2 3 0.25\nmap:\n@X+\n").unwrap();
    assert_eq!(l.ambient, Color::rgb(10, 20, 30));
    assert_eq!(l.fog, (Color::rgb(1, 2, 3), 0.25));
    assert_eq!(l.strobes, vec![Point::new(2, 0)]);
    let e = parse("ambient: 1 2\nmap:\n@X\n").unwrap_err();
    assert!(e.message.contains("3 numbers"), "{e}");
    let e = parse("fog: 1 2 3 7\nmap:\n@X\n").unwrap_err();
    assert!(e.message.contains("density"), "{e}");
    let e = parse("ambient: 1 2 300\nmap:\n@X\n").unwrap_err();
    assert_eq!(e.line, 1);
}

/// Everything reachable on foot from the start, given the keycards held (doors open; cracked
/// rock passable only if `blast`). Movement follows the game's own rules: step-up limits and
/// head room.
fn reach(l: &Level, keys: &BTreeSet<Key>, blast: bool) -> Vec<bool> {
    let w = world::build(l);
    // all doors open
    w.edit(|set| {
        for (p, _) in &l.doors {
            set(p.x as u32, p.y as u32, world::cell_for(l, *p, 0.0));
        }
    });
    let mut seen = vec![false; (l.width * l.height) as usize];
    let idx = |p: Point| (p.y * l.width + p.x) as usize;
    let mut q = VecDeque::from([l.start]);
    seen[idx(l.start)] = true;
    w.read(|d| {
        while let Some(p) = q.pop_front() {
            let z = d.get(p.x, p.y).map_or(0.0, |c| c.floor);
            for dir in [
                Point::new(1, 0),
                Point::new(-1, 0),
                Point::new(0, 1),
                Point::new(0, -1),
            ] {
                let n = p + dir;
                if n.x < 0 || n.y < 0 || n.x >= l.width || n.y >= l.height || seen[idx(n)] {
                    continue;
                }
                if let Some(Some(k)) = l.door_at(n)
                    && !keys.contains(&k)
                {
                    continue;
                }
                let cracked = l.tile(n) == Tile::Wall(Wall::Cracked);
                if !(blast && cracked) && world::blocks(d.get(n.x, n.y), z) {
                    continue;
                }
                seen[idx(n)] = true;
                q.push_back(n);
            }
        }
    });
    seen
}

#[test]
fn every_deck_can_be_finished_and_keys_come_before_their_doors() {
    for (i, src) in DECKS.iter().enumerate() {
        let l = parse(src).unwrap();
        let idx = |p: Point| (p.y * l.width + p.x) as usize;
        let mut keys = BTreeSet::new();
        let seen = loop {
            let seen = reach(&l, &keys, false);
            let found: BTreeSet<Key> = l
                .things
                .iter()
                .filter_map(|(t, p)| match t {
                    Thing::Keycard(k) if seen[idx(*p)] => Some(*k),
                    _ => None,
                })
                .collect();
            if found.is_subset(&keys) {
                break seen;
            }
            keys.extend(found);
        };
        let name = &l.name;
        assert!(
            l.exits.iter().any(|e| seen[idx(*e)]),
            "deck {} ({name}): the exit can't be reached",
            i + 1
        );
        for (p, k) in &l.doors {
            if let Some(k) = k {
                assert!(
                    keys.contains(k),
                    "deck {} ({name}): the {} door at {p:?} never opens",
                    i + 1,
                    k.name()
                );
            }
        }
        // every creature and pickup stands somewhere reachable (blasting allowed)
        let all = reach(&l, &keys, true);
        for (t, p) in &l.things {
            assert!(
                all[idx(*p)],
                "deck {} ({name}): {t:?} at {p:?} is sealed in",
                i + 1
            );
        }
        // each secret is next to reachable floor and opens onto somewhere new
        for g in l.secrets() {
            let touches = g.iter().any(|c| {
                [
                    Point::new(1, 0),
                    Point::new(-1, 0),
                    Point::new(0, 1),
                    Point::new(0, -1),
                ]
                .iter()
                .any(|d| {
                    let n = *c + *d;
                    n.x >= 0 && n.y >= 0 && n.x < l.width && n.y < l.height && seen[idx(n)]
                })
            });
            assert!(
                touches,
                "deck {} ({name}): the secret at {:?} can't be reached",
                i + 1,
                g[0]
            );
        }
        let more = all.iter().filter(|b| **b).count()
            > seen.iter().filter(|b| **b).count() + l.secrets().iter().map(Vec::len).sum::<usize>();
        assert!(
            l.secrets().is_empty() || more,
            "deck {} ({name}): its secrets hide nothing",
            i + 1
        );
    }
}

#[test]
fn the_decks_have_what_the_story_needs() {
    let decks: Vec<Level> = DECKS.iter().map(|s| parse(s).unwrap()).collect();
    assert_eq!(decks.len(), 6);
    let has = |l: &Level, t: Thing| l.things.iter().any(|(x, _)| *x == t);
    assert!(has(&decks[0], Thing::Scattergun));
    assert!(has(&decks[2], Thing::Launcher));
    assert!(has(&decks[3], Thing::ArcCutter));
    assert!(has(&decks[5], Thing::Warden));
    // secrets appear once the launcher can open them
    assert!(decks[..2].iter().all(|l| l.secrets().is_empty()));
    assert!(decks[2..].iter().any(|l| !l.secrets().is_empty()));
}
