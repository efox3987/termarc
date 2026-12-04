//! The deck format.
#![allow(missing_docs)]

use deepcore::level::*;
use termarc::prelude::Point;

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
            ceiling: CEILING,
            grate: false
        }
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
