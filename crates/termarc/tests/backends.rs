//! Cross-crate integration: one tiny game, driven through the public `termarc` API, produces
//! identical screens on the headless backend and on the terminal backend (as decoded by a
//! terminal emulator). This is the proof that rendering is decoupled from the engine.
#![allow(missing_docs)]

use std::io::{self, Write};
use std::num::NonZeroU16;
use std::sync::{Arc, Mutex};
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

struct Pos(Point);
struct Player;
struct Walls(Grid<bool>);

fn build(app: App) -> App {
    let walls = Grid::from_ascii(
        "##############################\n\
         #............#...............#\n\
         #............#...............#\n\
         #............................#\n\
         #............#...............#\n\
         ##############################",
        '#',
    );
    app.loop_mode(LoopMode::Reactive { max_wait: None })
        .with_plugin(DefaultPlugins)
        .with_actions(ActionMap::new().with_all(keys::directions()))
        .with_resource(Walls(walls))
        .with_system(Stage::Startup, |w: &mut World| {
            w.spawn((Pos(Point::new(2, 2)), Player));
        })
        .with_system(Stage::Update, |w: &mut World| {
            let Some(dir) = w.resource::<ActionState<Dir>>().first() else {
                return;
            };
            let walls = w.resource::<Walls>();
            for pos in w.query::<&mut Pos>().with::<Player>().iter() {
                let next = pos.0 + dir.offset();
                if !walls.0[next] {
                    pos.0 = next;
                }
            }
        })
        .with_system(Stage::Render, |w: &mut World| {
            let player = w
                .query::<&Pos>()
                .with::<Player>()
                .single()
                .map(|p| p.0)
                .unwrap();
            let size = w.resource::<Viewport>().size;
            let (map_area, hud) = size.rect().split_top(size.h as i32 - 1);
            let camera = Camera::new(player, map_area);
            let walls = w.resource::<Walls>();
            let mut frame = w.resource_mut::<Frame>();
            {
                let mut l = frame.layer_with_camera(0, &camera);
                for (p, &wall) in walls.0.iter() {
                    let g = if wall {
                        Glyph::new('#').fg(Color::GREY).bg(Color::DARK_GREY)
                    } else {
                        Glyph::new('.').fg(Color::Named(Named::BrightBlack))
                    };
                    l.glyph(p, g);
                }
                l.glyph(player, Glyph::new('@').fg(Color::YELLOW).bold());
            }
            frame.layer(10).text(
                hud.origin(),
                format!("pos {},{} 界", player.x, player.y),
                Style::fg(Color::CYAN).with(Attrs::UNDERLINE),
            );
        })
}

fn emulated_screen(bytes: &[u8], size: Size) -> vt100::Parser {
    let mut p = vt100::Parser::new(
        NonZeroU16::new(size.h).unwrap(),
        NonZeroU16::new(size.w).unwrap(),
        0,
    );
    p.process(bytes);
    p
}

fn assert_same(headless: &CellBuffer, term: &vt100::Parser) {
    let screen = term.screen();
    for y in 0..headless.size().h {
        for x in 0..headless.size().w {
            let g = headless.get(Point::new(x as i32, y as i32)).unwrap();
            let c = screen.cell(y, x).unwrap();
            if g.ch == termarc::render::CONTINUATION {
                assert!(c.is_wide_continuation());
                continue;
            }
            let ch = if c.contents().is_empty() {
                " "
            } else {
                c.contents()
            };
            assert_eq!(ch, g.ch.to_string(), "char at ({x},{y})");
            let want_fg = match g.fg {
                Color::Reset => vt100::Color::Default,
                Color::Named(n) => vt100::Color::Idx(n.index()),
                Color::Rgb(r, gg, b) => vt100::Color::Rgb(r, gg, b),
            };
            assert_eq!(c.fgcolor(), want_fg, "fg at ({x},{y})");
            assert_eq!(c.bold(), g.attrs.contains(Attrs::BOLD), "bold at ({x},{y})");
            assert_eq!(
                c.underline(),
                g.attrs.contains(Attrs::UNDERLINE),
                "underline at ({x},{y})"
            );
        }
    }
}

#[test]
fn headless_and_terminal_render_identically() {
    let size = Size::new(20, 7);
    let mut headless = build(App::headless(size.w, size.h));
    let buf = SharedBuf::default();
    let term_backend =
        termarc::term::TerminalBackend::virtual_terminal(buf.clone(), size, ColorDepth::TrueColor);
    let mut term = build(App::new().with_backend(term_backend));

    let script = "llllllllllljjjkkkkhhh";
    headless.step().unwrap();
    term.step().unwrap();
    for (i, c) in std::iter::once(' ').chain(script.chars()).enumerate() {
        if i > 0 {
            headless.press(c);
            term.press(c);
            headless.step().unwrap();
            term.step().unwrap();
        }
        let h = headless
            .backend::<HeadlessBackend>()
            .unwrap()
            .last_frame()
            .clone();
        let bytes = buf.0.lock().unwrap().clone();
        assert_same(&h, &emulated_screen(&bytes, size));
    }
    insta::assert_snapshot!(headless.screen().unwrap());
}

#[test]
fn walker_frames_snapshot() {
    let mut app = build(App::headless(24, 6));
    app.step().unwrap();
    let mut frames = vec![app.screen().unwrap()];
    for c in "lllljjjjhh".chars() {
        app.press(c);
        app.step().unwrap();
        frames.push(app.screen().unwrap());
    }
    insta::assert_snapshot!(frames.join("\n------------------------\n"));
}

#[test]
fn quitting_with_ctrl_c_through_run() {
    let mut backend = HeadlessBackend::new(10, 4);
    backend
        .push_chars("lll")
        .push_key(KeyEvent::ctrl('c'))
        .push_chars("jjj");
    let app = build(App::new().with_backend(backend));
    app.run().unwrap(); // ctrl+c exits before consuming the remaining keys
}

fn player_hash(w: &World) -> u64 {
    let p = w
        .query::<&Pos>()
        .with::<Player>()
        .single()
        .map(|p| p.0)
        .unwrap();
    StateHash::new().u64(p.x as u64).u64(p.y as u64).finish()
}

/// The GPU renderer (offscreen) shows exactly the cell frames the headless backend
/// produces, drawn as the CPU reference draws them.
#[test]
fn gpu_offscreen_renders_the_same_frames() {
    let Some(gpu) = termarc_gpu::device::shared() else {
        return;
    };
    let size = Size::new(20, 7);
    let mut headless = build(App::headless(size.w, size.h));
    let backend = termarc_gpu::OffscreenBackend::new(gpu, size.w, size.h, 14.0);
    let mut on_gpu = build(App::new().with_backend(backend));
    headless.step().unwrap();
    on_gpu.step().unwrap();
    for c in std::iter::once(None).chain("llllljjjkkhh".chars().map(Some)) {
        if let Some(c) = c {
            headless.press(c);
            on_gpu.press(c);
            headless.step().unwrap();
            on_gpu.step().unwrap();
        }
        let want = headless
            .backend::<HeadlessBackend>()
            .unwrap()
            .last_frame()
            .clone();
        let g = on_gpu
            .backend_mut::<termarc_gpu::OffscreenBackend>()
            .unwrap();
        assert_eq!(g.last_frame(), &want, "same cells");
        let reference = g.reference(&want);
        let image = g.last_image().unwrap();
        assert_eq!(
            (image.width, image.height),
            (reference.width, reference.height)
        );
        let d = termarc_gpu::reference::compare(&image.rgba, &reference.rgba, 2);
        assert!(d.within(0.005), "GPU frame vs CPU reference: {d:?}");
    }
}

/// A replay recorded on one backend verifies, checksum for checksum, on another.
#[test]
fn a_headless_recording_verifies_on_the_gpu_backend() {
    let Some(gpu) = termarc_gpu::device::shared() else {
        return;
    };
    let mut rec = build(App::headless(20, 7)).checksum(player_hash).record();
    rec.step().unwrap();
    for c in "lllljjhhhkkl".chars() {
        rec.press(c);
        rec.step().unwrap();
    }
    let recording = rec.recording().unwrap().clone();
    let backend = termarc_gpu::OffscreenBackend::new(gpu, 31, 9, 12.0);
    let mut play = build(App::new().with_backend(backend))
        .checksum(player_hash)
        .replay(
            recording,
            ReplayOptions {
                speed: 0.0,
                ..Default::default()
            },
        );
    play.step_until(200, |a| a.has_exited()).unwrap();
    let status = *play.world().resource::<ReplayStatus>();
    assert!(status.finished, "{status:?}");
    assert_eq!(status.diverged_at, None, "{status:?}");
}
