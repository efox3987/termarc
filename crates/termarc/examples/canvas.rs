//! Sub-cell canvas demo: a Braille particle fountain and a spinning wireframe over a
//! half-block sky. Run: `cargo run -p termarc --example canvas` (q or ctrl+c quits).
#![allow(missing_docs)]

use termarc::prelude::*;

struct Spark {
    pos: (f32, f32),
    vel: (f32, f32),
    age: f32,
}

#[derive(Default)]
struct Sparks(Vec<Spark>);
struct Spin(f32);

const RAMP: [Color; 5] = [
    Color::rgb(255, 245, 170),
    Color::rgb(255, 180, 60),
    Color::rgb(230, 90, 40),
    Color::rgb(130, 70, 60),
    Color::rgb(70, 60, 60),
];

fn main() -> termarc::Result<()> {
    App::new()
        .with_backend(TerminalBackend::new()?)
        .loop_mode(LoopMode::Continuous { fps: 60 })
        .with_plugin(DefaultPlugins)
        .with_resource(Sparks::default())
        .with_resource(Spin(0.0))
        .with_resource(Rng::seed_from_u64(3))
        .with_system(Stage::PreUpdate, |w: &mut World| {
            if w.resource::<Input>().just_pressed('q') {
                w.send_event(AppExit);
            }
        })
        .with_system(Stage::FixedUpdate, |w: &mut World| {
            let size = w.resource::<Viewport>().size;
            let (dw, dh) = (f32::from(size.w) * 2.0, f32::from(size.h) * 4.0);
            let mut rng = w.resource_mut::<Rng>();
            let mut sparks = w.resource_mut::<Sparks>();
            for _ in 0..10 {
                let a = std::f32::consts::FRAC_PI_2 + (rng.next_f32() - 0.5) * 0.6;
                let s = 1.6 + rng.next_f32() * 1.2;
                sparks.0.push(Spark {
                    pos: (dw * 0.3, dh - 4.0),
                    vel: (a.cos() * s, -a.sin() * s),
                    age: 0.0,
                });
            }
            for p in &mut sparks.0 {
                p.vel.1 += 0.035; // gravity, in dots per step²
                p.pos.0 += p.vel.0;
                p.pos.1 += p.vel.1;
                if p.pos.1 > dh - 2.0 && p.vel.1 > 0.0 {
                    p.vel.1 *= -0.45; // bounce off the floor
                    p.vel.0 *= 0.8;
                }
                p.age += 1.0 / 120.0;
            }
            sparks.0.retain(|p| p.age < 1.0);
            w.resource_mut::<Spin>().0 += 0.03;
        })
        .with_system(Stage::Render, |w: &mut World| {
            let size = w.resource::<Viewport>().size;
            let mut frame = w.resource_mut::<Frame>();
            // half-block sky gradient in the top quarter (colour per pixel)
            let mut sky = HalfBlockCanvas::new(size.w, size.h / 4);
            let (pw, ph) = sky.pixels();
            for y in 0..ph {
                let c =
                    Color::rgb(20, 24, 60).lerp(Color::rgb(8, 10, 16), y as f32 / ph.max(1) as f32);
                for x in 0..pw {
                    sky.set(Point::new(x, y), c);
                }
            }
            sky.draw(&mut frame.layer(0), Point::ZERO);
            // braille particles and a spinning triangle
            let mut c = BrailleCanvas::new(size.w, size.h);
            for p in &w.resource::<Sparks>().0 {
                let i = ((p.age * RAMP.len() as f32) as usize).min(RAMP.len() - 1);
                c.plot(p.pos.0, p.pos.1, RAMP[i]);
            }
            let (dw, dh) = c.dots();
            let center = (dw as f32 * 0.7, dh as f32 * 0.5);
            let r = dh as f32 * 0.3;
            let a = w.resource::<Spin>().0;
            let pts: Vec<Point> = (0..3)
                .map(|k| {
                    let t = a + k as f32 * std::f32::consts::TAU / 3.0;
                    Point::new(
                        (center.0 + t.cos() * r) as i32,
                        (center.1 + t.sin() * r) as i32,
                    )
                })
                .collect();
            for k in 0..3 {
                c.line(pts[k], pts[(k + 1) % 3], Color::CYAN);
            }
            c.circle(
                Point::new(center.0 as i32, center.1 as i32),
                (r * 0.35) as i32,
                Color::MAGENTA,
            );
            c.line(
                Point::new(0, dh - 1),
                Point::new(dw - 1, dh - 1),
                Color::GREY,
            );
            c.draw(&mut frame.layer(1), Point::ZERO);
            frame.layer(2).text(
                Point::new(1, 0),
                format!(
                    " {} sparks · braille + half-block · q quits ",
                    w.resource::<Sparks>().0.len()
                ),
                Style::fg(Color::WHITE),
            );
        })
        .run()
}
