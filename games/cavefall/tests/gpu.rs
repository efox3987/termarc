//! cavefall on the GPU renderer (offscreen): every frame is drawn without errors and matches the
//! CPU reference. `SCREENSHOT_DIR=dir` also saves the last frame as a PNG.
#![allow(missing_docs)]

use std::time::Duration;

use termarc::gpu::{OffscreenBackend, device, image_io, reference};
use termarc::prelude::*;

#[test]
fn runs_on_the_gpu_and_matches_the_reference() {
    let Some(gpu) = device::shared() else { return };
    let clock = ManualClock::new();
    let backend = OffscreenBackend::new(gpu, 100, 32, 14.0);
    let mut app = cavefall::configure(App::new().with_backend(backend).clock(clock.clone()), 3);
    let keys = [
        KeyEvent::new(KeyCode::Enter),
        KeyEvent::char('l'),
        KeyEvent::char('j'),
        KeyEvent::char('l'),
    ];
    for i in 0..120 {
        if i % 30 == 10 {
            app.press(keys[(i / 30) % keys.len()]);
        }
        clock.advance(Duration::from_millis(16));
        app.step().unwrap();
        if i % 40 == 39 {
            let g = app.backend_mut::<OffscreenBackend>().unwrap();
            let cells = g.last_frame().clone();
            let want = g.reference(&cells);
            let got = g.last_image().unwrap();
            let d = reference::compare(&got.rgba, &want.rgba, 2);
            assert!(d.within(0.005), "frame {i}: {d:?}");
            assert!(
                got.rgba.chunks(4).any(|p| p[..3] != got.rgba[..3]),
                "frame {i} isn't blank"
            );
        }
    }
    if let Some(dir) = std::env::var_os("SCREENSHOT_DIR") {
        let g = app.backend::<OffscreenBackend>().unwrap();
        let img = g.last_image().unwrap();
        let path = std::path::Path::new(&dir).join("cavefall-gpu.png");
        image_io::save_png(&path, img.width, img.height, &img.rgba).unwrap();
    }
}
