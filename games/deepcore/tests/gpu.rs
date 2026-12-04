//! Deepcore on the GPU renderer (offscreen): frames match the CPU reference.
//! `SCREENSHOT_DIR=dir` saves the last frame as a PNG.
#![allow(missing_docs)]

use std::time::Duration;

use termarc::gpu::{OffscreenBackend, device, image_io, reference};
use termarc::prelude::*;

#[test]
fn walks_on_the_gpu_and_matches_the_reference() {
    let Some(gpu) = device::shared() else { return };
    let clock = ManualClock::new();
    let backend = OffscreenBackend::new(gpu, 100, 32, 14.0);
    let mut app =
        deepcore::configure_playing(App::new().with_backend(backend).clock(clock.clone()), 1);
    for i in 0..90 {
        // walk east, turning a little
        let key = if i % 3 == 0 {
            KeyCode::Right
        } else {
            KeyCode::Up
        };
        if i > 20 {
            app.press(KeyEvent::new(key));
        }
        clock.advance(Duration::from_millis(16));
        app.step().unwrap();
        if i % 45 == 44 {
            let g = app.backend_mut::<OffscreenBackend>().unwrap();
            let want = g.reference_scene();
            let got = g.last_image().unwrap();
            let d = reference::compare(&got.rgba, &want.rgba, 2);
            assert!(d.within(0.005), "frame {i}: {d:?}");
        }
    }
    if let Some(dir) = std::env::var_os("SCREENSHOT_DIR") {
        let g = app.backend::<OffscreenBackend>().unwrap();
        let img = g.last_image().unwrap();
        image_io::save_png(
            std::path::Path::new(&dir).join("deepcore-gpu.png"),
            img.width,
            img.height,
            &img.rgba,
        )
        .unwrap();
    }
}
