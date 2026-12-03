//! Open a GPU window through the real engine loop, run a few frames and close.
//!
//! `cargo run -p termarc-gpu --example gpu_smoke [-- frames]`
use termarc_core::Result;
use termarc_engine::{App, DefaultPlugins, LoopMode};
use termarc_gpu::{GpuBackend, GpuOptions};

fn main() -> Result<()> {
    let frames: u64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(120);
    let start = std::time::Instant::now();
    let mut seen = 0u64;
    App::new()
        .with_backend(GpuBackend::with_options(GpuOptions {
            vsync: std::env::var_os("NO_VSYNC").is_none(),
            ..GpuOptions::default()
        })?)
        .loop_mode(LoopMode::Continuous { fps: 60 })
        .with_plugin(DefaultPlugins)
        .with_system(
            termarc_engine::Stage::Update,
            move |w: &mut termarc_ecs::World| {
                seen += 1;
                if seen >= frames {
                    w.send_event(termarc_engine::AppExit);
                }
            },
        )
        .run()?;
    println!("ran {frames} frames in {:?}", start.elapsed());
    Ok(())
}
