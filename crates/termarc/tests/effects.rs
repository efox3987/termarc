//! Cross-crate: physics terrain + destruction + particles + the terminal backend together.
//! A blast in a destructible cave throws debris particles that bounce off the physics terrain;
//! the scene renders identically on the headless and terminal backends, within a byte budget.
#![allow(missing_docs)]

use std::io::{self, Write};
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use termarc::prelude::*;

#[derive(Clone, Default)]
struct SharedBuf(Arc<Mutex<Vec<u8>>>);
impl Write for SharedBuf {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(b);
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

const COLS: u16 = 60;
const ROWS: u16 = 20;

#[derive(Clone, Copy)]
struct Debris(termarc::particles::RampId);

fn build(app: App, clock: &ManualClock) -> App {
    let (w, h) = (i32::from(COLS) * 2, i32::from(ROWS) * 4);
    let mut app = app
        .clock(clock.clone())
        .with_plugin(PhysicsPlugin::default())
        .with_plugin(DestructionPlugin::default())
        .with_plugin(ParticlePlugin::new(3_000).with_solid(|t: &Terrain, p| t.is_solid(p)));
    let mut t = Terrain::new(w, h);
    t.fill(Rect::new(0, 0, w, 6), true);
    t.fill(Rect::new(0, h - 8, w, 8), true);
    t.fill(Rect::new(0, 0, 3, h), true);
    t.fill(Rect::new(w - 3, 0, 3, h), true);
    t.fill(Rect::new(54, 6, 12, 14), true); // a slab hanging from the ceiling, as wide as the cut
    app.insert_resource(t);
    let ramp = app
        .world()
        .resource_mut::<Particles>()
        .add_ramp(ColorRamp::dust());
    app.insert_resource(Debris(ramp));
    app.add_system(Stage::Render, |w: &mut World| {
        let alpha = w.resource::<Time>().alpha;
        let mut c = BrailleCanvas::new(COLS, ROWS);
        {
            let t = w.resource::<Terrain>();
            for p in t.bounds().points().filter(|p| t.is_solid(*p)) {
                c.set(p, Color::rgb(140, 110, 80));
            }
        }
        for (b, r) in w.query::<(&RigidBody, &Rubble)>().iter() {
            let (pos, angle) = b.interpolated(alpha);
            for t in r.world_tiles(pos, angle) {
                c.set(t.floor_point(), Color::rgb(180, 150, 110));
            }
        }
        w.resource::<Particles>()
            .draw_braille(&mut c, alpha, Vec2::ZERO);
        c.draw(&mut w.resource_mut::<Frame>().layer(0), Point::ZERO);
    });
    app
}

/// Cut the slab loose at the ceiling and spray debris from every carved tile.
fn detonate(app: &mut App) -> usize {
    let w = app.world_mut();
    let b = blast(w, Vec2::new(60.0, 7.0), 6.0, 50.0);
    let ramp = w.resource::<Debris>().0;
    let spec = ParticleSpec::new(ramp)
        .speed(15.0..70.0)
        .life(0.8..2.0)
        .gravity(1.0)
        .drag(0.5)
        .on_hit(OnHit::Bounce(0.35));
    let mut p = w.resource_mut::<Particles>();
    for tile in &b.carved {
        p.burst(
            &spec,
            8,
            Vec2::from(*tile) + Vec2::new(0.5, 0.5),
            Vec2::ZERO,
        );
    }
    b.carved.len()
}

fn emulated_screen(bytes: &[u8]) -> vt100::Parser {
    let mut p = vt100::Parser::new(
        NonZeroU16::new(ROWS).unwrap(),
        NonZeroU16::new(COLS).unwrap(),
        0,
    );
    p.process(bytes);
    p
}

#[test]
fn blast_debris_rubble_and_rendering_agree() {
    let (hc, tc) = (ManualClock::new(), ManualClock::new());
    let mut headless = build(App::headless(COLS, ROWS), &hc);
    let buf = SharedBuf::default();
    let backend = termarc::term::TerminalBackend::virtual_terminal(
        buf.clone(),
        Size::new(COLS, ROWS),
        ColorDepth::TrueColor,
    );
    let mut term = build(App::new().with_backend(backend), &tc);
    headless.step().unwrap();
    term.step().unwrap();
    let carved = detonate(&mut headless);
    assert_eq!(detonate(&mut term), carved);
    assert!(carved > 50);
    assert!(headless.world().resource::<Particles>().len() > 400);

    let mut bytes_per_frame = Vec::new();
    let mut saw_rubble = false;
    for frame in 0..240 {
        hc.advance(Duration::from_millis(16));
        tc.advance(Duration::from_millis(16));
        let before = buf.0.lock().unwrap().len();
        headless.step().unwrap();
        term.step().unwrap();
        bytes_per_frame.push(buf.0.lock().unwrap().len() - before);

        let w = headless.world();
        saw_rubble |= w.query::<&Rubble>().iter().count() > 0;
        let t = w.resource::<Terrain>();
        for q in w.resource::<Particles>().iter() {
            assert!(
                !t.is_solid(q.pos.floor_point()),
                "frame {frame}: debris inside rock at {:?}",
                q.pos
            );
        }
        if frame % 20 == 0 {
            // identical scenes on both backends, cell for cell
            let h = headless
                .backend::<HeadlessBackend>()
                .unwrap()
                .last_frame()
                .clone();
            let screen = emulated_screen(&buf.0.lock().unwrap());
            for y in 0..ROWS {
                for x in 0..COLS {
                    let g = h.get(Point::new(i32::from(x), i32::from(y))).unwrap();
                    let c = screen.screen().cell(y, x).unwrap();
                    let ch = if c.contents().is_empty() {
                        " ".to_string()
                    } else {
                        c.contents().to_string()
                    };
                    assert_eq!(ch, g.ch.to_string(), "frame {frame} ({x},{y})");
                }
            }
        }
    }
    assert!(saw_rubble, "the slab came down as rubble");
    assert!(
        headless.world().resource::<Particles>().is_empty(),
        "debris burned out"
    );
    let peak = *bytes_per_frame.iter().max().unwrap();
    let avg = bytes_per_frame.iter().sum::<usize>() / bytes_per_frame.len();
    eprintln!("blast scene: peak {peak} B/frame, average {avg} B/frame");
    assert!(peak < 16_000, "peak frame {peak} bytes");
    assert!(avg < 4_000, "average {avg} bytes/frame");
}
