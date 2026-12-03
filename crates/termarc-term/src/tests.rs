use super::*;
use proptest::prelude::*;
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};
use termarc_core::{Attrs, Color, Glyph, Named, Point, Rect};
use termarc_render::{CONTINUATION, CellBuffer, Style};

/// A cloneable in-memory writer.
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
impl SharedBuf {
    fn take(&self) -> Vec<u8> {
        std::mem::take(&mut self.0.lock().unwrap())
    }
}

fn parser(size: Size) -> vt100::Parser {
    vt100::Parser::new(
        NonZeroU16::new(size.h).unwrap(),
        NonZeroU16::new(size.w).unwrap(),
        0,
    )
}

fn expect_color(c: Color, depth: ColorDepth) -> vt100::Color {
    match (c, depth) {
        (Color::Reset, _) | (_, ColorDepth::Mono) => vt100::Color::Default,
        (Color::Named(n), _) => vt100::Color::Idx(n.index()),
        (Color::Rgb(r, g, b), ColorDepth::TrueColor) => vt100::Color::Rgb(r, g, b),
        (Color::Rgb(r, g, b), ColorDepth::Ansi256) => vt100::Color::Idx(rgb_to_256(r, g, b)),
        (Color::Rgb(r, g, b), ColorDepth::Ansi16) => vt100::Color::Idx(rgb_to_16(r, g, b).index()),
    }
}

/// Assert the emulated terminal shows exactly `expected`.
fn assert_screen(p: &vt100::Parser, expected: &CellBuffer, depth: ColorDepth) {
    let screen = p.screen();
    let size = expected.size();
    for y in 0..size.h {
        for x in 0..size.w {
            let g = expected
                .get(Point::new(i32::from(x), i32::from(y)))
                .unwrap();
            let cell = screen.cell(y, x).unwrap();
            let at = format!("cell ({x},{y})");
            if g.ch == CONTINUATION {
                assert!(
                    cell.is_wide_continuation(),
                    "{at}: expected wide continuation"
                );
                continue;
            }
            let contents = if cell.contents().is_empty() {
                " "
            } else {
                cell.contents()
            };
            assert_eq!(contents, g.ch.to_string(), "{at}: char");
            assert_eq!(cell.fgcolor(), expect_color(g.fg, depth), "{at}: fg");
            assert_eq!(
                cell.bgcolor(),
                expect_color(g.bg.unwrap(), depth),
                "{at}: bg"
            );
            assert_eq!(cell.bold(), g.attrs.contains(Attrs::BOLD), "{at}: bold");
            let attrs = diff::effective_attrs(g.attrs);
            assert_eq!(cell.dim(), attrs.contains(Attrs::DIM), "{at}: dim");
            assert_eq!(
                cell.italic(),
                g.attrs.contains(Attrs::ITALIC),
                "{at}: italic"
            );
            assert_eq!(
                cell.underline(),
                g.attrs.contains(Attrs::UNDERLINE),
                "{at}: underline"
            );
            assert_eq!(
                cell.inverse(),
                g.attrs.contains(Attrs::REVERSE),
                "{at}: inverse"
            );
        }
    }
}

/// Count escape sequences ending in `final_byte` (e.g. `H` = cursor move, `m` = SGR).
fn count_csi(bytes: &[u8], final_byte: u8) -> usize {
    let mut n = 0;
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == 0x1b && bytes[i + 1] == b'[' {
            let mut j = i + 2;
            while j < bytes.len() && !(0x40..=0x7e).contains(&bytes[j]) {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == final_byte {
                n += 1;
            }
            i = j;
        }
        i += 1;
    }
    n
}

fn frame_with(size: Size, f: impl FnOnce(&mut Frame)) -> Frame {
    let mut fr = Frame::new(size);
    f(&mut fr);
    fr
}

#[test]
fn identical_frame_writes_nothing() {
    let size = Size::new(10, 3);
    let mut r = DiffRenderer::new(ColorDepth::TrueColor);
    let f = frame_with(size, |f| {
        f.layer(0)
            .text(Point::new(1, 1), "hello", Style::fg(Color::RED));
    });
    let mut out = Vec::new();
    r.render(&f, &mut out).unwrap();
    assert!(!out.is_empty());
    let mut out2 = Vec::new();
    r.render(&f, &mut out2).unwrap();
    assert!(out2.is_empty(), "no-op frame emitted {} bytes", out2.len());
    assert_eq!(r.last_cells_written, 0);
}

#[test]
fn single_change_is_one_move_one_cell() {
    let size = Size::new(20, 5);
    let mut r = DiffRenderer::new(ColorDepth::TrueColor);
    let base = |f: &mut Frame| {
        f.layer(0)
            .fill(Rect::new(0, 0, 20, 5), Glyph::new('.').fg(Color::GREY));
    };
    r.render(&frame_with(size, base), &mut Vec::new()).unwrap();
    let mut out = Vec::new();
    r.render(
        &frame_with(size, |f| {
            base(f);
            f.layer(1)
                .glyph(Point::new(7, 2), Glyph::new('@').fg(Color::GREY));
        }),
        &mut out,
    )
    .unwrap();
    assert_eq!(r.last_cells_written, 1);
    assert_eq!(count_csi(&out, b'H'), 1, "exactly one cursor move");
    assert_eq!(count_csi(&out, b'm'), 0, "same style as pen: no SGR needed");
}

#[test]
fn contiguous_run_needs_one_move_and_one_style() {
    let size = Size::new(20, 2);
    let mut r = DiffRenderer::new(ColorDepth::TrueColor);
    r.render(&Frame::new(size), &mut Vec::new()).unwrap();
    let mut out = Vec::new();
    r.render(
        &frame_with(size, |f| {
            f.layer(0).text(
                Point::new(2, 1),
                "abcdef",
                Style::fg(Color::YELLOW).with(Attrs::BOLD),
            );
        }),
        &mut out,
    )
    .unwrap();
    assert_eq!(r.last_cells_written, 6);
    assert_eq!(count_csi(&out, b'H'), 1);
    // reset + bold + fg + bg once for the whole run
    assert_eq!(count_csi(&out, b'm'), 4);
}

#[test]
fn first_frame_and_resize_clear_screen() {
    let buf = SharedBuf::default();
    let mut t =
        TerminalBackend::virtual_terminal(buf.clone(), Size::new(8, 2), ColorDepth::TrueColor);
    t.init().unwrap();
    buf.take();
    t.present(&Frame::new(Size::new(8, 2))).unwrap();
    assert!(String::from_utf8_lossy(&buf.take()).contains("\x1b[2J"));
    t.present(&Frame::new(Size::new(8, 2))).unwrap();
    assert!(buf.take().is_empty());
    t.push_input(InputEvent::Resize(Size::new(10, 3)));
    assert_eq!(
        t.poll(Some(Duration::ZERO)).unwrap(),
        Some(InputEvent::Resize(Size::new(10, 3)))
    );
    assert_eq!(t.size().unwrap(), Size::new(10, 3));
    t.present(&Frame::new(Size::new(10, 3))).unwrap();
    assert!(String::from_utf8_lossy(&buf.take()).contains("\x1b[2J"));
}

#[test]
fn shutdown_restores_and_is_idempotent() {
    let buf = SharedBuf::default();
    let mut t =
        TerminalBackend::virtual_terminal(buf.clone(), Size::new(4, 2), ColorDepth::TrueColor)
            .with_mouse(true);
    t.init().unwrap();
    let enter = String::from_utf8_lossy(&buf.take()).to_string();
    assert!(enter.contains("\x1b[?1049h"), "alternate screen");
    assert!(enter.contains("\x1b[?25l"), "hide cursor");
    assert!(enter.contains("\x1b[?1000h"), "mouse capture");
    t.shutdown().unwrap();
    let leave = String::from_utf8_lossy(&buf.take()).to_string();
    assert!(
        leave.contains("\x1b[?1049l")
            && leave.contains("\x1b[?25h")
            && leave.contains("\x1b[?1000l")
    );
    t.shutdown().unwrap();
    assert!(buf.take().is_empty(), "second shutdown is a no-op");
}

#[test]
fn keyboard_enhancement_pushed_and_popped() {
    let buf = SharedBuf::default();
    let mut t =
        TerminalBackend::virtual_terminal(buf.clone(), Size::new(4, 2), ColorDepth::TrueColor)
            .with_keyboard_enhancement(true);
    assert!(!t.capabilities().key_release, "not active before init");
    t.init().unwrap();
    assert!(t.capabilities().key_release);
    let enter = String::from_utf8_lossy(&buf.take()).to_string();
    assert!(enter.contains("\x1b[>15u"), "push flags 1|2|4|8: {enter:?}");
    t.shutdown().unwrap();
    assert!(!t.keyboard_enhanced());
    let leave = String::from_utf8_lossy(&buf.take()).to_string();
    let pop_at = leave.find("\x1b[<1u").expect("pop flags");
    assert!(
        pop_at < leave.find("\x1b[?1049l").unwrap(),
        "pop before leaving the alt screen"
    );

    // default virtual terminal: legacy keyboard, no protocol bytes
    let buf = SharedBuf::default();
    let mut t =
        TerminalBackend::virtual_terminal(buf.clone(), Size::new(4, 2), ColorDepth::TrueColor);
    t.init().unwrap();
    assert!(!t.capabilities().key_release);
    t.shutdown().unwrap();
    let all = String::from_utf8_lossy(&buf.take()).to_string();
    assert!(
        !all.contains("\x1b[>") && !all.contains("\x1b[<1u"),
        "{all:?}"
    );
}

#[test]
fn keyboard_enhancement_popped_on_panic() {
    let buf = SharedBuf::default();
    let b2 = buf.clone();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let mut t = TerminalBackend::virtual_terminal(b2, Size::new(4, 2), ColorDepth::TrueColor)
            .with_keyboard_enhancement(true);
        t.init().unwrap();
        panic!("crash with protocol active");
    }));
    assert!(r.is_err());
    let s = String::from_utf8_lossy(&buf.take()).to_string();
    assert!(s.contains("\x1b[<1u"), "flags popped during unwind");
}

#[test]
fn panic_while_active_restores_terminal() {
    let buf = SharedBuf::default();
    let b2 = buf.clone();
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
        let mut t = TerminalBackend::virtual_terminal(b2, Size::new(4, 2), ColorDepth::TrueColor);
        t.init().unwrap();
        panic!("game crashed");
    }));
    assert!(result.is_err());
    let s = String::from_utf8_lossy(&buf.take()).to_string();
    let leave_at = s
        .rfind("\x1b[?1049l")
        .expect("left alternate screen during unwind");
    assert!(leave_at > s.find("\x1b[?1049h").unwrap());
    assert!(s.contains("\x1b[?25h"), "cursor shown again");
}

#[test]
fn virtual_input_script_then_close() {
    let mut t = TerminalBackend::virtual_terminal(Vec::new(), Size::new(4, 2), ColorDepth::Mono);
    t.push_key('q');
    assert_eq!(
        t.poll(None).unwrap(),
        Some(InputEvent::Key(KeyEvent::char('q')))
    );
    assert_eq!(t.poll(Some(Duration::ZERO)).unwrap(), None);
    assert_eq!(t.poll(None).unwrap(), Some(InputEvent::CloseRequested));
    assert_eq!(t.capabilities().color, ColorDepth::Mono);
}

#[test]
fn named_and_wide_chars_roundtrip() {
    let size = Size::new(12, 3);
    let f = frame_with(size, |f| {
        let mut l = f.layer(0);
        l.text(
            Point::new(0, 0),
            "a界b",
            Style::fg(Color::Named(Named::BrightCyan)),
        );
        l.glyph(
            Point::new(5, 1),
            Glyph::new('@')
                .fg(Color::YELLOW)
                .bg(Color::Named(Named::Blue))
                .bold(),
        );
        l.text(
            Point::new(0, 2),
            "rev",
            Style::DEFAULT.with(Attrs::REVERSE | Attrs::UNDERLINE),
        );
    });
    for depth in [
        ColorDepth::TrueColor,
        ColorDepth::Ansi256,
        ColorDepth::Ansi16,
        ColorDepth::Mono,
    ] {
        let mut r = DiffRenderer::new(depth);
        let mut out = Vec::new();
        r.render(&f, &mut out).unwrap();
        let mut p = parser(size);
        p.process(&out);
        assert_screen(&p, &CellBuffer::rasterize(&f), depth);
    }
}

// ----------------------------------------------------------------- property-based round-trip

#[derive(Debug, Clone)]
struct GlyphCmd {
    x: i32,
    y: i32,
    ch: char,
    fg: Color,
    bg: Option<Color>,
    attrs: u8,
}

fn color() -> impl Strategy<Value = Color> {
    prop_oneof![
        Just(Color::Reset),
        (0usize..16).prop_map(|i| Color::Named(Named::ALL[i])),
        (any::<u8>(), any::<u8>(), any::<u8>()).prop_map(|(r, g, b)| Color::Rgb(r, g, b)),
    ]
}

fn glyph_cmd(size: Size) -> impl Strategy<Value = GlyphCmd> {
    (
        -1..i32::from(size.w) + 1,
        -1..i32::from(size.h) + 1,
        prop_oneof![8 => proptest::char::range('!', '~'), 2 => Just('界'), 1 => Just(' '), 1 => Just('█')],
        color(),
        proptest::option::of(color()),
        0u8..32,
    )
        .prop_map(|(x, y, ch, fg, bg, attrs)| GlyphCmd { x, y, ch, fg, bg, attrs })
}

fn attrs_from(bits: u8) -> Attrs {
    let mut a = Attrs::NONE;
    for (i, f) in [
        Attrs::BOLD,
        Attrs::DIM,
        Attrs::ITALIC,
        Attrs::UNDERLINE,
        Attrs::REVERSE,
    ]
    .into_iter()
    .enumerate()
    {
        if bits & (1 << i) != 0 {
            a |= f;
        }
    }
    a
}

fn build(size: Size, cmds: &[GlyphCmd]) -> Frame {
    frame_with(size, |f| {
        let mut l = f.layer(0);
        for c in cmds {
            let mut g = Glyph::new(c.ch).fg(c.fg).attrs(attrs_from(c.attrs));
            g.bg = c.bg;
            l.glyph(Point::new(c.x, c.y), g);
        }
    })
}

#[derive(Debug, Clone)]
enum Step {
    Frame(Vec<GlyphCmd>),
    Invalidate,
}

fn steps(size: Size) -> impl Strategy<Value = Vec<Step>> {
    proptest::collection::vec(
        prop_oneof![
            9 => proptest::collection::vec(glyph_cmd(size), 0..60).prop_map(Step::Frame),
            1 => Just(Step::Invalidate),
        ],
        1..6,
    )
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 200, ..ProptestConfig::default() })]

    /// The diff stream, fed to a real terminal emulator, always reproduces the latest frame —
    /// for any sequence of frames, at every color depth.
    #[test]
    fn diff_stream_reproduces_every_frame(
        steps in steps(Size::new(16, 6)),
        depth in prop_oneof![Just(ColorDepth::TrueColor), Just(ColorDepth::Ansi256), Just(ColorDepth::Ansi16), Just(ColorDepth::Mono)],
    ) {
        let size = Size::new(16, 6);
        let mut r = DiffRenderer::new(depth);
        let mut p = parser(size);
        for step in &steps {
            match step {
                Step::Invalidate => r.invalidate(),
                Step::Frame(cmds) => {
                    let f = build(size, cmds);
                    let mut out = Vec::new();
                    r.render(&f, &mut out).unwrap();
                    p.process(&out);
                    assert_screen(&p, &CellBuffer::rasterize(&f), depth);
                    prop_assert_eq!(r.front(), &CellBuffer::rasterize(&f));
                }
            }
        }
    }
}
