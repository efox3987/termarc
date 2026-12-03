//! Particles driven through the App loop.
#![allow(missing_docs)]

use std::time::Duration;
use termarc_core::{Point, Vec2};
use termarc_ecs::World;
use termarc_engine::{App, ManualClock, Stage, Time};
use termarc_particles::{ColorRamp, Emitter, OnHit, ParticlePlugin, ParticleSpec, Particles};
use termarc_render::{BrailleCanvas, Frame};

struct Floor(i32);

fn app(clock: &ManualClock) -> App {
    let mut app = App::headless(40, 10).clock(clock.clone()).with_plugin(
        ParticlePlugin::new(5_000)
            .with_seed(7)
            .with_solid(|f: &Floor, p: Point| p.y >= f.0),
    );
    app.insert_resource(Floor(30));
    let ramp = app
        .world()
        .resource_mut::<Particles>()
        .add_ramp(ColorRamp::fire());
    let spec = ParticleSpec::new(ramp)
        .cone(-std::f32::consts::FRAC_PI_2, 0.4)
        .speed(20.0..40.0)
        .life(10.0..20.0)
        .gravity(1.0)
        .on_hit(OnHit::Bounce(0.3));
    let mut e = Emitter::new(spec, 90.0);
    e.pos = Vec2::new(40.0, 20.0);
    app.world_mut().spawn((e,));
    app
}

fn run(frames_ms: &[u64]) -> (u64, Vec<(u32, u32)>) {
    let clock = ManualClock::new();
    let mut app = app(&clock);
    app.step().unwrap();
    for ms in frames_ms {
        clock.advance(Duration::from_millis(*ms));
        app.step().unwrap();
    }
    let p = app.world().resource::<Particles>();
    (
        p.spawned,
        p.iter()
            .map(|q| (q.pos.x.to_bits(), q.pos.y.to_bits()))
            .collect(),
    )
}

#[test]
fn emission_rate_and_results_independent_of_frame_pacing() {
    let steady = run(&[50; 40]); // 2 s
    let jittery: Vec<u64> = (0..200).map(|i| [3, 17, 9, 1, 20][i % 5]).collect();
    assert_eq!(jittery.iter().sum::<u64>(), 2000);
    let uneven = run(&jittery);
    assert_eq!(steady.0, 180, "90/s for 2 s");
    assert_eq!(steady, uneven, "bit-identical");
}

#[test]
fn particles_land_on_the_solid_resource() {
    let clock = ManualClock::new();
    let mut app = app(&clock);
    app.step().unwrap();
    for _ in 0..240 {
        clock.advance(Duration::from_millis(16));
        app.step().unwrap();
    }
    let p = app.world().resource::<Particles>();
    assert!(p.len() > 100);
    assert!(p.iter().all(|q| q.pos.y < 30.0), "nobody below the floor");
    assert!(
        p.iter().filter(|q| q.pos.y > 29.0).count() > 20,
        "a puddle on the floor"
    );
}

#[test]
fn inactive_emitter_stops_and_does_not_burst_on_reactivation() {
    let clock = ManualClock::new();
    let mut app = app(&clock);
    app.step().unwrap();
    for e in app.world().query::<&mut Emitter>().iter() {
        e.active = false;
    }
    for _ in 0..60 {
        clock.advance(Duration::from_millis(16));
        app.step().unwrap();
    }
    assert_eq!(app.world().resource::<Particles>().spawned, 0);
    for e in app.world().query::<&mut Emitter>().iter() {
        e.active = true;
    }
    clock.advance(Duration::from_millis(17));
    app.step().unwrap();
    assert!(app.world().resource::<Particles>().spawned <= 2);
}

#[test]
fn rendered_into_the_frame() {
    let clock = ManualClock::new();
    let mut app = app(&clock);
    app.add_system(Stage::Render, |w: &mut World| {
        let alpha = w.resource::<Time>().alpha;
        let mut c = BrailleCanvas::new(40, 10);
        w.resource::<Particles>()
            .draw_braille(&mut c, alpha, Vec2::ZERO);
        c.draw(&mut w.resource_mut::<Frame>().layer(0), Point::ZERO);
    });
    app.step().unwrap();
    for _ in 0..30 {
        clock.advance(Duration::from_millis(16));
        app.step().unwrap();
    }
    let screen = app.screen().unwrap();
    assert!(
        screen
            .chars()
            .filter(|c| ('\u{2801}'..='\u{28FF}').contains(c))
            .count()
            >= 5,
        "{screen}"
    );
}
