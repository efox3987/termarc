//! Render the README screenshots of Cavefall as SVG into `docs/screenshots/`.
//!
//! Run with `cargo run -p cavefall --example screenshots` (or `scripts/screenshots.sh` for
//! every game). The scene is staged in a real generated cave and then simulated: the lander
//! hovers over a rescue pad on its exhaust and fires a charge at a plug of cracked rock.

use std::path::PathBuf;
use std::time::Duration;

use termarc::prelude::*;
use termarc::render::svg::SvgOptions;

fn save(app: &App, name: &str) {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../docs/screenshots");
    std::fs::create_dir_all(&dir).expect("create docs/screenshots");
    let frame = app
        .backend::<HeadlessBackend>()
        .expect("headless")
        .last_frame()
        .clone();
    let path = dir.join(format!("{name}.svg"));
    std::fs::write(&path, frame.to_svg(&SvgOptions::default())).expect("write screenshot");
    println!("{}\n{}", path.display(), app.screen().unwrap_or_default());
}

fn main() {
    let clock = ManualClock::new();
    let mut app = cavefall::configure(App::headless(80, 24).clock(clock.clone()), 0);
    let step = |app: &mut App| {
        clock.advance(Duration::from_nanos(16_666_667));
        app.step().expect("step");
    };
    step(&mut app);
    app.press(KeyCode::Enter);
    step(&mut app);
    // cave 3 of seed 0: two miners on a rescue pad, a plug of cracked rock beside it
    cavefall::load_level(app.world_mut(), 3);
    app.world().resource_mut::<cavefall::Session>().score = 2_750;
    let above = Vec2::new(108.5, 104.0);
    for (b, s) in app
        .world()
        .query::<(&mut RigidBody, &mut cavefall::ship::Ship)>()
        .iter()
    {
        b.teleport(above, -0.18);
        b.set_velocity(Vec2::new(1.5, 2.0));
        s.charges = 4;
        s.fuel = 71.0;
    }
    app.world()
        .resource_mut::<cavefall::camera::Camera>()
        .reset();
    app.backend_mut::<HeadlessBackend>()
        .expect("headless")
        .push_key('w');
    for _ in 0..24 {
        step(&mut app);
    }
    let plug = {
        let level = app.world().resource::<cavefall::level::Level>();
        level
            .plugs
            .iter()
            .min_by(|a, b| {
                a.center
                    .distance(above)
                    .total_cmp(&b.center.distance(above))
            })
            .copied()
            .expect("a plug in this cave")
    };
    let from = above + Vec2::new(0.0, -4.0);
    let dir = (plug.center - from).normalize_or_zero();
    cavefall::charges::spawn_charge(app.world_mut(), from + dir * 10.0, dir * 70.0);
    for _ in 0..5 {
        step(&mut app);
    }
    save(&app, "cavefall-rescue");
    // fly on until the charge strikes and the plug crumbles
    for _ in 0..60 {
        step(&mut app);
        if !app
            .world()
            .resource::<cavefall::level::Level>()
            .plugs
            .contains(&plug)
        {
            break;
        }
    }
    for _ in 0..6 {
        step(&mut app);
    }
    save(&app, "cavefall-blast");
}
