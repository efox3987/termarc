//! Output-efficiency check: drive Delve through the real terminal backend (virtual) and
//! measure bytes written per frame. Guards against regressions in the diff renderer.
#![allow(missing_docs)]

use std::io::{self, Write};
use std::sync::{Arc, Mutex};
use termarc::prelude::*;

#[derive(Clone, Default)]
struct Counter(Arc<Mutex<Vec<usize>>>);
impl Write for Counter {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().push(b.len());
        Ok(b.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn bytes_per_frame_stay_small() {
    let counter = Counter::default();
    let backend = termarc::term::TerminalBackend::virtual_terminal(
        counter.clone(),
        Size::new(80, 30),
        ColorDepth::TrueColor,
    );
    let mut app = delve::configure(App::new().with_backend(backend), 7);
    app.step().unwrap();
    app.press('n');
    app.step().unwrap();
    let before = counter.0.lock().unwrap().len();
    let script = "lllljjjjhhhhkkkk".repeat(4);
    for c in script.chars() {
        app.press(c);
        app.step().unwrap();
    }
    let writes = counter.0.lock().unwrap();
    let frames = &writes[before..];
    let total: usize = frames.iter().sum();
    let avg = total / script.len();
    let full_frame = writes[1]; // first full draw of the game screen (after init sequence)
    eprintln!(
        "first full frame {full_frame} bytes; walking: avg {avg} bytes/frame over {} frames, max {}",
        script.len(),
        frames.iter().max().unwrap()
    );
    assert!(
        avg < full_frame / 2,
        "diffing should make walking frames much smaller than a full redraw"
    );
}
