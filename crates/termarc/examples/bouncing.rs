//! Realtime demo: balls bouncing at a fixed 60 Hz simulation rate with interpolated drawing.
//! Run: `cargo run -p termarc --example bouncing` (q or ctrl+c quits).
#![allow(missing_docs)]

use termarc::prelude::*;

struct Ball {
    pos: (f32, f32),
    prev: (f32, f32),
    vel: (f32, f32),
    color: Color,
}

fn main() -> termarc::Result<()> {
    App::new()
        .with_backend(TerminalBackend::new()?)
        .loop_mode(LoopMode::Continuous { fps: 60 })
        .with_plugin(DefaultPlugins)
        .with_system(Stage::Startup, |w: &mut World| {
            let mut rng = Rng::seed_from_u64(7);
            let colors = [
                Color::RED,
                Color::GREEN,
                Color::YELLOW,
                Color::CYAN,
                Color::MAGENTA,
                Color::ORANGE,
            ];
            for i in 0..12 {
                let pos = (rng.range(2, 40) as f32, rng.range(2, 12) as f32);
                let vel = (
                    rng.range(-30, 30) as f32 / 2.0 + 1.0,
                    rng.range(-15, 15) as f32 / 2.0 + 0.5,
                );
                w.spawn((Ball {
                    pos,
                    prev: pos,
                    vel,
                    color: colors[i % colors.len()],
                },));
            }
        })
        .with_system(Stage::PreUpdate, |w: &mut World| {
            if w.resource::<Input>().just_pressed('q') {
                w.send_event(AppExit);
            }
        })
        .with_system(Stage::FixedUpdate, |w: &mut World| {
            let dt = w.resource::<Time>().fixed_delta.as_secs_f32();
            let size = w.resource::<Viewport>().size;
            let (maxx, maxy) = (f32::from(size.w) - 1.0, f32::from(size.h) - 2.0);
            for b in w.query::<&mut Ball>().iter() {
                b.prev = b.pos;
                b.pos.0 += b.vel.0 * dt;
                b.pos.1 += b.vel.1 * dt;
                if b.pos.0 < 0.0 || b.pos.0 > maxx {
                    b.vel.0 = -b.vel.0;
                    b.pos.0 = b.pos.0.clamp(0.0, maxx);
                }
                if b.pos.1 < 1.0 || b.pos.1 > maxy {
                    b.vel.1 = -b.vel.1;
                    b.pos.1 = b.pos.1.clamp(1.0, maxy);
                }
            }
        })
        .with_system(Stage::Render, |w: &mut World| {
            let time = *w.resource::<Time>();
            let mut frame = w.resource_mut::<Frame>();
            let area = frame.area();
            frame.layer(1).text(
                Point::ZERO,
                format!(
                    " frame {}  fixed steps {}  α {:.2}   q to quit",
                    time.frame, time.fixed_steps, time.alpha
                ),
                Style::fg(Color::BLACK).on(Color::CYAN),
            );
            let mut l = frame.layer_clipped(0, area);
            for b in w.query::<&Ball>().iter() {
                let x = b.prev.0 + (b.pos.0 - b.prev.0) * time.alpha;
                let y = b.prev.1 + (b.pos.1 - b.prev.1) * time.alpha;
                l.glyph(
                    Point::new(x.round() as i32, y.round() as i32),
                    Glyph::new('●').fg(b.color),
                );
            }
        })
        .run()
}
