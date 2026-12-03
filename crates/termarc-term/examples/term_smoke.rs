//! Manual smoke test for the terminal backend: a color chart plus a key echo.
//! Run: `cargo run -p termarc-term --example term_smoke` — press keys, `q` quits.
#![allow(missing_docs)]

use std::time::Duration;
use termarc_core::{Attrs, Color, Glyph, Named, Point, Rect};
use termarc_input::{InputEvent, KeyCode};
use termarc_render::{Backend, BorderStyle, Frame, InputBackend, RenderBackend, Style, ui};
use termarc_term::TerminalBackend;

fn main() -> termarc_core::Result<()> {
    let mut term = TerminalBackend::new()?.with_mouse(true);
    term.init()?;
    let mut last = String::from("(press keys, q to quit)");
    loop {
        let size = term.size()?;
        let mut f = Frame::new(size);
        {
            let mut l = f.layer(0);
            l.border(
                f_area(size),
                BorderStyle::Rounded,
                Style::fg(Color::CYAN),
                Some("termarc smoke test"),
            );
            let caps = term.capabilities();
            l.text(
                Point::new(2, 1),
                format!(
                    "backend: {}  color: {:?}  size: {}x{}",
                    caps.name, caps.color, size.w, size.h
                ),
                Style::DEFAULT,
            );
            for (i, n) in Named::ALL.iter().enumerate() {
                l.glyph(
                    Point::new(2 + i as i32 * 2, 3),
                    Glyph::new('█').fg(Color::Named(*n)),
                );
            }
            for x in 0..64 {
                let t = x as f32 / 63.0;
                let c = Color::RED.lerp(Color::BLUE, t);
                l.glyph(Point::new(2 + x, 5), Glyph::new(' ').bg(c));
            }
            for (i, (name, a)) in [
                ("bold", Attrs::BOLD),
                ("dim", Attrs::DIM),
                ("italic", Attrs::ITALIC),
                ("underline", Attrs::UNDERLINE),
                ("reverse", Attrs::REVERSE),
            ]
            .iter()
            .enumerate()
            {
                l.text(
                    Point::new(2 + i as i32 * 11, 7),
                    *name,
                    Style::DEFAULT.with(*a),
                );
            }
            l.text(Point::new(2, 9), "wide: 界 ✓ ─ │ ┼", Style::DEFAULT);
            ui::progress_bar(
                &mut l,
                Rect::new(2, 11, 30, 1),
                7,
                10,
                Color::GREEN,
                Color::DARK_GREY,
                "HP",
            );
            l.text(
                Point::new(2, 13),
                format!("last input: {last}"),
                Style::fg(Color::YELLOW),
            );
        }
        term.present(&f)?;
        match term.poll(Some(Duration::from_secs(5)))? {
            Some(InputEvent::Key(k)) if k.code == KeyCode::Char('q') => break,
            Some(ev) => last = format!("{ev:?}"),
            None => {}
        }
    }
    term.shutdown()
}

fn f_area(size: termarc_core::Size) -> Rect {
    size.rect()
}
