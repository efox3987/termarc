//! Sub-cell canvases through the real diff renderer:
//! 1. correctness — a terminal emulator shows exactly the rasterised frame;
//! 2. bandwidth — bytes per frame for realistic and worst-case animations, which sets the
//!    particle budget for physics-heavy games (run with `--nocapture` to see the table).
#![allow(missing_docs)]

use std::num::NonZeroU16;
use termarc_core::{Color, Point, Rng, Size};
use termarc_render::{BrailleCanvas, CellBuffer, ColorDepth, Frame, HalfBlockCanvas};
use termarc_term::DiffRenderer;

const COLS: u16 = 120;
const ROWS: u16 = 40;
const FRAMES: usize = 120;

fn emulate(bytes: &[u8]) -> vt100::Parser {
    let mut p = vt100::Parser::new(
        NonZeroU16::new(ROWS).unwrap(),
        NonZeroU16::new(COLS).unwrap(),
        0,
    );
    p.process(bytes);
    p
}

fn assert_matches(p: &vt100::Parser, expected: &CellBuffer) {
    for y in 0..ROWS {
        for x in 0..COLS {
            let g = expected
                .get(Point::new(i32::from(x), i32::from(y)))
                .unwrap();
            let c = p.screen().cell(y, x).unwrap();
            let got = if c.contents().is_empty() {
                " "
            } else {
                c.contents()
            };
            assert_eq!(got, g.ch.to_string(), "char at ({x},{y})");
        }
    }
}

struct Particle {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    age: u32,
}

/// Exhaust/smoke-like particles: spawn at a nozzle, drift, rise, fade through a color ramp.
fn smoke(n: usize, palette: Option<&[Color]>) -> impl FnMut(&mut Frame) {
    let mut rng = Rng::seed_from_u64(1);
    let mut ps: Vec<Particle> = Vec::new();
    let pal: Option<Vec<Color>> = palette.map(<[Color]>::to_vec);
    let mut canvas = BrailleCanvas::new(COLS, ROWS);
    move |frame: &mut Frame| {
        for _ in 0..n / 60 {
            ps.push(Particle {
                x: 120.0 + rng.range(-4, 4) as f32,
                y: 150.0,
                vx: rng.range(-100, 100) as f32 / 60.0,
                vy: -(rng.range(40, 160) as f32) / 60.0,
                age: 0,
            });
        }
        ps.retain(|p| p.age < 60);
        canvas.clear();
        for p in &mut ps {
            p.x += p.vx;
            p.y += p.vy;
            p.vy += 0.01;
            p.age += 1;
            let t = p.age as f32 / 60.0;
            let color = match &pal {
                Some(pal) => pal[((t * pal.len() as f32) as usize).min(pal.len() - 1)],
                None => Color::rgb(255, 230, 120).lerp(Color::rgb(80, 80, 90), t),
            };
            canvas.plot(p.x, p.y, color);
        }
        canvas.draw(&mut frame.layer(0), Point::ZERO);
    }
}

/// Worst case: every half-block pixel on screen changes color every frame.
fn full_field() -> impl FnMut(&mut Frame) {
    let mut t = 0f32;
    let mut c = HalfBlockCanvas::new(COLS, ROWS);
    move |frame: &mut Frame| {
        t += 0.1;
        let (w, h) = c.pixels();
        for y in 0..h {
            for x in 0..w {
                let v = ((x as f32 * 0.15 + t).sin() + (y as f32 * 0.2 - t).cos()) * 0.25 + 0.5;
                c.set(
                    Point::new(x, y),
                    Color::rgb(40, 40, 60).lerp(Color::rgb(255, 120, 40), v),
                );
            }
        }
        c.draw(&mut frame.layer(0), Point::ZERO);
    }
}

/// A ship-sized wireframe moving across an otherwise static screen.
fn small_sprite() -> impl FnMut(&mut Frame) {
    let mut x = 10.0f32;
    let mut c = BrailleCanvas::new(COLS, ROWS);
    move |frame: &mut Frame| {
        x += 0.7;
        c.clear();
        let p = Point::new(x as i32, 80);
        c.line(p, p + Point::new(6, 12), Color::WHITE);
        c.line(p, p + Point::new(-6, 12), Color::WHITE);
        c.line(p + Point::new(-6, 12), p + Point::new(6, 12), Color::WHITE);
        c.draw(&mut frame.layer(0), Point::ZERO);
    }
}

/// Returns (first frame bytes, average bytes of later frames, max).
fn measure(depth: ColorDepth, mut scene: impl FnMut(&mut Frame)) -> (usize, usize, usize) {
    let mut r = DiffRenderer::new(depth);
    let mut all = Vec::new();
    let mut sizes = Vec::new();
    let mut last = None;
    for _ in 0..FRAMES {
        let mut f = Frame::new(Size::new(COLS, ROWS));
        scene(&mut f);
        let mut out = Vec::new();
        r.render(&f, &mut out).unwrap();
        sizes.push(out.len());
        all.extend_from_slice(&out);
        last = Some(f);
    }
    assert_matches(&emulate(&all), &CellBuffer::rasterize(&last.unwrap()));
    let later = &sizes[1..];
    (
        sizes[0],
        later.iter().sum::<usize>() / later.len(),
        *later.iter().max().unwrap(),
    )
}

#[test]
fn canvas_bandwidth_budget() {
    let ramp = [
        Color::rgb(255, 240, 150),
        Color::rgb(255, 170, 60),
        Color::rgb(220, 80, 40),
        Color::rgb(120, 90, 80),
        Color::rgb(70, 70, 75),
    ];
    let rows: Vec<(&str, ColorDepth, (usize, usize, usize))> = vec![
        (
            "sprite (braille)",
            ColorDepth::TrueColor,
            measure(ColorDepth::TrueColor, small_sprite()),
        ),
        (
            "smoke 600 live, 5-colour ramp",
            ColorDepth::TrueColor,
            measure(ColorDepth::TrueColor, smoke(600, Some(&ramp))),
        ),
        (
            "smoke 600 live, smooth RGB",
            ColorDepth::TrueColor,
            measure(ColorDepth::TrueColor, smoke(600, None)),
        ),
        (
            "smoke 600 live, smooth → 256",
            ColorDepth::Ansi256,
            measure(ColorDepth::Ansi256, smoke(600, None)),
        ),
        (
            "smoke 3000 live, 5-colour ramp",
            ColorDepth::TrueColor,
            measure(ColorDepth::TrueColor, smoke(3000, Some(&ramp))),
        ),
        (
            "full-screen field (half-block)",
            ColorDepth::TrueColor,
            measure(ColorDepth::TrueColor, full_field()),
        ),
        (
            "full-screen field → 256",
            ColorDepth::Ansi256,
            measure(ColorDepth::Ansi256, full_field()),
        ),
    ];
    eprintln!(
        "\n{COLS}x{ROWS}, {FRAMES} frames            first   avg/frame   max     avg KB/s @60fps"
    );
    for (name, _, (first, avg, max)) in &rows {
        eprintln!(
            "{name:<34} {first:>7} {avg:>9} {max:>7} {:>12.0}",
            *avg as f64 * 60.0 / 1024.0
        );
    }
    // Budget: typical gameplay (a sprite plus a few hundred particles) must stay under
    // ~1 MB/s at 60 fps so it is smooth even over SSH and on slow terminals.
    let budget_per_frame = 1024 * 1024 / 60;
    assert!(
        rows[0].2.1 < 1_000,
        "a moving sprite should cost well under 1 KB/frame"
    );
    assert!(
        rows[1].2.1 < budget_per_frame,
        "600 ramp-coloured particles over budget: {:?}",
        rows[1].2
    );
}
