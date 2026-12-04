//! `--lighting`: torchlight changes colours only, never the game.
#![allow(missing_docs)]

use termarc::prelude::*;

fn run(lit: bool) -> (u64, App) {
    let mut app = delve::configure(App::headless(80, 30), 11);
    if lit {
        app.world_mut()
            .insert_resource(delve::lighting::Lighting(true));
    }
    app.step().unwrap();
    app.press('n');
    app.step().unwrap();
    for c in "lllljjjjhhhhkkkkllll".chars() {
        app.press(c);
        app.step().unwrap();
    }
    (delve::checksum(app.world()), app)
}

#[test]
fn lighting_is_visual_only() {
    let (plain_hash, unlit) = run(false);
    let (lit_hash, lit) = run(true);
    assert_eq!(lit_hash, plain_hash);
    let f0 = lit
        .backend::<HeadlessBackend>()
        .unwrap()
        .last_frame()
        .clone();
    let f1 = unlit
        .backend::<HeadlessBackend>()
        .unwrap()
        .last_frame()
        .clone();
    let (b0, b1) = (f0, f1);
    // the same characters everywhere; different colours somewhere in the map
    let size = b0.size();
    let mut recoloured = 0;
    for y in 0..i32::from(size.h) {
        for x in 0..i32::from(size.w) {
            let p = Point::new(x, y);
            let (g0, g1) = (b0.get(p).unwrap(), b1.get(p).unwrap());
            assert_eq!(g0.ch, g1.ch, "{p:?}");
            if g0.fg != g1.fg || g0.bg != g1.bg {
                recoloured += 1;
            }
        }
    }
    assert!(recoloured > 50, "only {recoloured} cells lit");
    // the status panel and log are not lit
    let panel = Point::new(i32::from(size.w) - 5, 3);
    assert_eq!(b0.get(panel), b1.get(panel));
}
