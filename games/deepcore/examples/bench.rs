//! Deepcore's heaviest view at 1440p: deck 3 lit (lamps, strobes, the lantern, a muzzle
//! flash), timed on the GPU. Also the CPU caster at terminal sizes.
//!
//! `cargo run -p deepcore --release --example bench`.

use std::time::{Duration, Instant};

use termarc::gpu::cells::Layout;
use termarc::gpu::device::{self, Offscreen, TARGET_FORMAT};
use termarc::gpu::font::Fonts;
use termarc::gpu::renderer::FrameRenderer;
use termarc::prelude::*;

fn main() {
    let gpu = device::shared().expect("a GPU adapter");
    // play a moment of deck 3 to get a real frame (100x30 cells)
    let clock = ManualClock::new();
    let backend = termarc::gpu::OffscreenBackend::new(gpu, 100, 30, 16.0);
    let mut app =
        deepcore::configure_playing(App::new().with_backend(backend).clock(clock.clone()), 3);
    clock.advance(Duration::from_millis(17));
    app.step().unwrap();
    deepcore::load_deck(app.world_mut(), 3);
    app.world_mut()
        .resource_mut::<deepcore::player::Player>()
        .pos = Vec2::new(18.4, 3.6);
    app.world_mut()
        .resource_mut::<deepcore::player::Player>()
        .yaw = std::f32::consts::PI;
    for i in 0..10 {
        if i == 8 {
            app.press(' ');
        }
        clock.advance(Duration::from_millis(17));
        app.step().unwrap();
    }
    let frame = app
        .backend::<termarc::gpu::OffscreenBackend>()
        .unwrap()
        .last_scene()
        .clone();
    // render it at 2560x1440
    let layout = Layout::centred(frame.size(), (25, 48), (2560, 1440));
    let target = Offscreen::new(gpu, 2560, 1440);
    let mut r = FrameRenderer::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), 26.0);
    r.enable_timing(gpu);
    let mut gpu_ms = Vec::new();
    let mut wall = Duration::ZERO;
    for i in 0..40 {
        let start = Instant::now();
        r.render_to(gpu, &frame, layout, &target.view);
        let _ = gpu.device.poll(wgpu_poll());
        if i >= 10 {
            wall += start.elapsed();
            if let Some(t) = r.gpu_times(gpu) {
                gpu_ms.push(t.total_ms());
            }
        }
    }
    gpu_ms.sort_by(f32::total_cmp);
    let median = gpu_ms.get(gpu_ms.len() / 2).copied().unwrap_or(f32::NAN);
    let frame_ms = wall.as_secs_f32() * 1000.0 / 30.0;
    println!(
        "deck 3 lit at 2560x1440: frame {frame_ms:.2} ms, gpu {median:.2} ms ({:.0} fps; target 60)",
        1000.0 / frame_ms
    );
    // the CPU caster at terminal sizes
    let view = deepcore::view::grid_view(app.world(), 1.0);
    for (w, h) in [(80, 44), (160, 92)] {
        let start = Instant::now();
        for _ in 0..20 {
            let _ = termarc::render::raycast::render(&view, w, h);
        }
        println!(
            "CPU caster {w}x{h}: {:.2} ms",
            start.elapsed().as_secs_f32() * 1000.0 / 20.0
        );
    }
}

fn wgpu_poll() -> termarc::gpu::wgpu::PollType {
    termarc::gpu::wgpu::PollType::wait_indefinitely()
}
