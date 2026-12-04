//! Stress scenes for the GPU renderer, timed against the targets in the plan.
//!
//! `cargo run -p termarc-gpu --release --example gpu_bench`. Frame time is wall-clock from
//! preparing the frame to the GPU finishing it, and targets are judged on it. The GPU column
//! comes from timestamp queries, where the adapter has them; it's for information only,
//! because on Metal the render pass's stage-boundary stamps under-report. Deepcore's 1440p
//! scene is in `games/deepcore/examples/bench.rs`.

use std::time::{Duration, Instant};

use termarc_core::{Color, Glyph, Point, Rect, Rng, Size, Vec2};
use termarc_gpu::cells::Layout;
use termarc_gpu::device::{self, Gpu, Offscreen, TARGET_FORMAT};
use termarc_gpu::font::{Fonts, cell_metrics};
use termarc_gpu::renderer::FrameRenderer;
use termarc_render::light::{Light, LightScene, Occluders, light_map};
use termarc_render::{CellBuffer, Frame, PixelSpace, Points, Shape, Style};

struct Result {
    name: &'static str,
    frame: Duration,
    gpu: Option<f32>,
    target_ms: f32,
}

fn time(
    gpu: &Gpu,
    r: &mut FrameRenderer,
    t: &Offscreen,
    layout: Layout,
    mut frame: impl FnMut(usize) -> Frame,
) -> (Duration, Option<f32>) {
    r.enable_timing(gpu);
    for i in 0..5 {
        r.render_to(gpu, &frame(i), layout, &t.view);
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    }
    let n = 30;
    let mut total = Duration::ZERO;
    let mut gpu_ms = Vec::new();
    for i in 0..n {
        let f = frame(i + 5);
        let start = Instant::now();
        r.render_to(gpu, &f, layout, &t.view);
        let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
        total += start.elapsed();
        if let Some(g) = r.gpu_times(gpu) {
            gpu_ms.push(g.total_ms());
        }
    }
    gpu_ms.sort_by(f32::total_cmp);
    (total / n as u32, gpu_ms.get(gpu_ms.len() / 2).copied())
}

fn churn_grid(i: usize, size: Size) -> Frame {
    let mut rng = Rng::with_stream(i as u64, 1);
    let mut f = Frame::new(size);
    let mut l = f.layer(0);
    for y in 0..i32::from(size.h) {
        let row: String = (0..size.w)
            .map(|_| char::from(b'!' + rng.range(0, 90) as u8))
            .collect();
        let c = Color::rgb(
            rng.range(80, 255) as u8,
            rng.range(80, 255) as u8,
            rng.range(80, 255) as u8,
        );
        l.text(
            Point::new(0, y),
            row,
            Style::fg(c).on(Color::rgb(rng.range(0, 40) as u8, 10, 20)),
        );
    }
    f
}

fn main() {
    let gpu = device::shared().expect("a GPU adapter");
    println!("{}", gpu.describe());
    let mut results = Vec::new();

    // 1. a full-churn text grid at 4K
    {
        let m = cell_metrics(30.0);
        let size = Size::new((3840 / m.width) as u16, (2160 / m.height) as u16);
        let layout = Layout::centred(size, (m.width, m.height), (3840, 2160));
        let t = Offscreen::new(gpu, 3840, 2160);
        let mut r = FrameRenderer::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), 30.0);
        let (frame, g) = time(gpu, &mut r, &t, layout, |i| churn_grid(i, size));
        results.push(Result {
            name: "4K text grid, every cell changing",
            frame,
            gpu: g,
            target_ms: 1.0,
        });
        // the CPU side alone: rasterise and pack
        let frames: Vec<Frame> = (0..20).map(|i| churn_grid(i, size)).collect();
        let start = Instant::now();
        let mut buf = CellBuffer::new(size);
        for f in &frames {
            buf.render(f);
        }
        let cpu = start.elapsed() / 20;
        results.push(Result {
            name: "  of which: CPU rasterise",
            frame: cpu,
            gpu: None,
            target_ms: 0.5,
        });
    }

    // 2. 100k points and 10k shapes at 1440p
    {
        let m = cell_metrics(16.0);
        let size = Size::new((2560 / m.width) as u16, (1440 / m.height) as u16);
        let layout = Layout::centred(size, (m.width, m.height), (2560, 1440));
        let t = Offscreen::new(gpu, 2560, 1440);
        let mut r = FrameRenderer::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), 16.0);
        let (w, h) = (f32::from(size.w) * 2.0, f32::from(size.h) * 4.0);
        let (frame, g) = time(gpu, &mut r, &t, layout, |i| {
            let mut rng = Rng::with_stream(i as u64, 2);
            let mut f = Frame::new(size);
            let mut l = f.layer(0);
            l.pixel_space(PixelSpace::braille_dots());
            let positions = (0..100_000)
                .map(|_| Vec2::new(rng.next_f32() * w, rng.next_f32() * h))
                .collect();
            l.points(Points {
                positions,
                colors: vec![Color::rgb(255, 210, 140)],
                size: 0.6,
            });
            for k in 0..10_000 {
                let c = Vec2::new(rng.next_f32() * w, rng.next_f32() * h);
                let shape = if k % 2 == 0 {
                    Shape::Disc {
                        center: c,
                        radius: 1.0 + rng.next_f32() * 3.0,
                    }
                } else {
                    Shape::Line {
                        a: c,
                        b: c + Vec2::new(6.0, 3.0),
                        width: 0.8,
                        cap: termarc_render::Cap::Round,
                    }
                };
                l.shape_alpha(shape, Color::rgb(90, 160, 255), 160);
            }
            f
        });
        results.push(Result {
            name: "100k points + 10k shapes, 1440p",
            frame,
            gpu: g,
            target_ms: 8.0,
        });
    }

    // 3. 64 soft-shadowed lights at 1440p
    {
        let occ = Occluders::new(320, 192);
        occ.edit(|set| {
            for y in 0..192 {
                for x in 0..320 {
                    set(
                        x,
                        y,
                        (x % 40 == 0 && y % 30 > 8) || (y % 48 == 0 && x % 52 > 10),
                    );
                }
            }
        });
        let size = Size::new(160, 48);
        let layout = Layout::centred(size, (16, 30), (2560, 1440));
        let t = Offscreen::new(gpu, 2560, 1440);
        let mut r = FrameRenderer::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), 16.0);
        let (frame, g) = time(gpu, &mut r, &t, layout, |i| {
            let mut f = Frame::new(size);
            f.layer(0).fill(
                Rect::new(0, 0, 160, 48),
                Glyph::new('·')
                    .fg(Color::rgb(200, 190, 170))
                    .bg(Color::rgb(150, 140, 130)),
            );
            let mut s = LightScene::new(occ.clone());
            s.ambient = Color::rgb(20, 20, 30);
            for k in 0..64 {
                let p = Vec2::new(
                    10.0 + (k % 16) as f32 * 19.0 + (i % 7) as f32,
                    12.0 + (k / 16) as f32 * 45.0,
                );
                s.lights.push(
                    Light::point(p, 40.0)
                        .size(1.5)
                        .color(Color::rgb(255, 200, 150)),
                );
            }
            f.layer(1).pixel_space(PixelSpace::braille_dots()).light(s);
            f
        });
        results.push(Result {
            name: "64 soft lights, 1440p",
            frame,
            gpu: g,
            target_ms: 4.0,
        });
        // the CPU tracer on the same occluders: a 320x192 map with 16 lights
        let mut s = LightScene::new(occ.clone());
        for k in 0..16 {
            let p = Vec2::new(10.0 + (k % 8) as f32 * 39.0, 20.0 + (k / 8) as f32 * 90.0);
            s.lights.push(Light::point(p, 70.0).size(1.5));
        }
        let start = Instant::now();
        for _ in 0..10 {
            let _ = light_map(&s, 320, 192, |x, y| {
                Vec2::new(x as f32 + 0.5, y as f32 + 0.5)
            });
        }
        results.push(Result {
            name: "CPU light map 320x192, 16 soft lights",
            frame: start.elapsed() / 10,
            gpu: None,
            target_ms: 5.0,
        });
    }

    println!(
        "\n{:<42} {:>10} {:>10} {:>9}  result",
        "scene", "frame", "gpu", "target"
    );
    for r in &results {
        let ms = r.frame.as_secs_f32() * 1000.0;
        // judged on wall time (preparation, upload and the GPU finishing): conservative,
        // and immune to backends whose pass timestamps are unreliable
        let ok = if ms <= r.target_ms { "ok" } else { "over" };
        let gpu = r.gpu.map_or("-".to_string(), |g| format!("{g:.2} ms"));
        println!(
            "{:<42} {:>7.2} ms {:>10} {:>6.1} ms  {ok}",
            r.name, ms, gpu, r.target_ms
        );
    }
}
