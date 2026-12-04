//! Render the README screenshots of Deepcore into `docs/screenshots/`: the terminal view as
//! SVG and the GPU view as PNG, of the same moment.
//!
//! Run with `cargo run -p deepcore --example screenshots` (or `scripts/screenshots.sh`).
//! The PNG needs a GPU; without one it's skipped.

use std::path::PathBuf;
use std::time::Duration;

use deepcore::enemies::{Enemies, Mode};
use deepcore::player::Player;
use termarc::prelude::*;
use termarc::render::svg::SvgOptions;

fn dir() -> PathBuf {
    let d = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/screenshots");
    std::fs::create_dir_all(&d).expect("create docs/screenshots");
    d
}

/// Deck 3 (the smeltery): across the furnace hall, a brute on its way, arc bolts in the air.
fn stage(app: &mut App, clock: &ManualClock) {
    let step = |app: &mut App, n: usize| {
        for _ in 0..n {
            clock.advance(Duration::from_nanos(16_666_667));
            app.step().expect("step");
        }
    };
    step(app, 1);
    deepcore::load_deck(app.world_mut(), 3);
    {
        let w = app.world_mut();
        let mut p = w.resource_mut::<Player>();
        p.pos = Vec2::new(18.4, 3.6);
        p.prev.0 = p.pos;
        p.yaw = std::f32::consts::PI + 0.12;
        p.prev.1 = p.yaw;
        drop(p);
        let mut es = w.resource_mut::<Enemies>();
        for e in es.0.iter_mut() {
            e.mode = Mode::Hunt;
        }
        drop(es);
        let mut a = w.resource_mut::<deepcore::combat::Arsenal>();
        a.owned = [true, true, true, true];
        a.ammo = [60, 12, 90, 4];
        a.current = deepcore::combat::Weapon::ArcCutter;
    }
    for i in 0..14 {
        if i % 5 == 0 {
            app.press(' ');
        }
        step(app, 1);
    }
}

fn main() {
    // the terminal
    let clock = ManualClock::new();
    let mut app = deepcore::configure_playing(App::headless(100, 30).clock(clock.clone()), 3);
    stage(&mut app, &clock);
    let frame = app
        .backend::<HeadlessBackend>()
        .expect("headless")
        .last_frame()
        .clone();
    let svg = dir().join("deepcore.svg");
    std::fs::write(&svg, frame.to_svg(&SvgOptions::default())).expect("write svg");
    println!("{}", svg.display());
    // the GPU
    let Some(gpu) = termarc::gpu::device::shared() else {
        eprintln!("no GPU: skipping deepcore-gpu.png");
        return;
    };
    let clock = ManualClock::new();
    let backend = termarc::gpu::OffscreenBackend::new(gpu, 100, 30, 16.0);
    let mut app =
        deepcore::configure_playing(App::new().with_backend(backend).clock(clock.clone()), 3);
    stage(&mut app, &clock);
    let g = app
        .backend::<termarc::gpu::OffscreenBackend>()
        .expect("offscreen");
    let img = g.last_image().expect("a frame");
    let png = dir().join("deepcore-gpu.png");
    termarc::gpu::image_io::save_png(&png, img.width, img.height, &img.rgba).expect("write png");
    println!("{}", png.display());
}
