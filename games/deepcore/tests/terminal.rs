//! Deepcore in a terminal: the half-block view, the HUD, and the bytes it costs.
#![allow(missing_docs)]

use std::io::{self, Write};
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

#[test]
fn the_view_is_half_blocks_over_a_hud() {
    let clock = ManualClock::new();
    let mut app = deepcore::configure_playing(App::headless(80, 24).clock(clock.clone()), 1);
    clock.advance(Duration::from_millis(16));
    app.step().unwrap();
    let screen = app.screen().unwrap();
    let lines: Vec<&str> = screen.lines().collect();
    assert!(
        lines[5].chars().filter(|&c| c == '▀').count() > 70,
        "{}",
        lines[5]
    );
    assert!(
        lines[23].contains("HEALTH") && lines[23].contains("INTAKE"),
        "{}",
        lines[23]
    );
    // the crosshair
    assert_eq!(lines[11].chars().nth(40), Some('+'));
}

#[test]
fn walking_costs_a_bounded_number_of_bytes() {
    let buf = SharedBuf::default();
    let backend = termarc::term::TerminalBackend::virtual_terminal(
        buf.clone(),
        Size::new(80, 24),
        ColorDepth::TrueColor,
    );
    let clock = ManualClock::new();
    let mut app =
        deepcore::configure_playing(App::new().with_backend(backend).clock(clock.clone()), 1);
    app.step().unwrap();
    let mut sizes = Vec::new();
    for i in 0..240 {
        app.press(KeyEvent::new(if i % 4 == 0 {
            KeyCode::Right
        } else {
            KeyCode::Up
        }));
        clock.advance(Duration::from_nanos(16_666_667));
        let before = buf.0.lock().unwrap().len();
        app.step().unwrap();
        sizes.push(buf.0.lock().unwrap().len() - before);
    }
    sizes.sort_unstable();
    let avg = sizes.iter().sum::<usize>() / sizes.len();
    let p95 = sizes[sizes.len() * 95 / 100];
    eprintln!("deepcore 80x24 walking: average {avg} B/frame, p95 {p95}");
    // a moving 3D view changes most cells; this guards against regressions, not for thrift
    assert!(avg < 60_000, "average {avg}");
}
