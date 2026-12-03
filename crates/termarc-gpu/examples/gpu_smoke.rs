//! Open a GPU window through the real engine loop, draw some text, and close after a while.
//!
//! `cargo run -p termarc-gpu --example gpu_smoke [-- frames]` (`NO_VSYNC=1` to unthrottle)
use termarc_core::{Color, Point, Result};
use termarc_ecs::World;
use termarc_engine::{App, AppExit, DefaultPlugins, LoopMode, Stage, Time};
use termarc_gpu::{GpuBackend, GpuOptions};
use termarc_render::{Frame, Style};

fn main() -> Result<()> {
    let frames: u64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(120);
    let start = std::time::Instant::now();
    let mut seen = 0u64;
    App::new()
        .with_backend(GpuBackend::with_options(GpuOptions {
            title: "termarc gpu smoke".into(),
            vsync: std::env::var_os("NO_VSYNC").is_none(),
            ..GpuOptions::default()
        })?)
        .loop_mode(LoopMode::Continuous { fps: 60 })
        .with_plugin(DefaultPlugins)
        .with_system(Stage::Render, |w: &mut World| {
            let elapsed = w.resource::<Time>().elapsed;
            let mut frame = w.resource_mut::<Frame>();
            let mut l = frame.layer(0);
            l.text(
                Point::new(2, 1),
                format!("termarc on the GPU: {:>6.2}s", elapsed.as_secs_f32()),
                Style::fg(Color::rgb(120, 220, 160)),
            );
            l.text(
                Point::new(2, 3),
                "The quick brown fox jumps over the lazy dog.",
                Style::DEFAULT,
            );
        })
        .with_system(Stage::Update, move |w: &mut World| {
            seen += 1;
            if seen >= frames {
                w.send_event(AppExit);
            }
        })
        .run()?;
    println!("ran {frames} frames in {:?}", start.elapsed());
    Ok(())
}
