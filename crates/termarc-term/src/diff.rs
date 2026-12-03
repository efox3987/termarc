//! Double-buffered, diff-based terminal output.

use crate::color::to_terminal_color;
use crossterm::cursor::MoveTo;
use crossterm::style::{
    Attribute, Color as CtColor, Print, SetAttribute, SetBackgroundColor, SetForegroundColor,
};
use crossterm::terminal::{BeginSynchronizedUpdate, Clear, ClearType, EndSynchronizedUpdate};
use crossterm::{QueueableCommand, style::ResetColor};
use std::io::{self, Write};
use termarc_core::{Attrs, Glyph, Point, Size};
use termarc_render::{CONTINUATION, CellBuffer, ColorDepth, Frame};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Pen {
    fg: CtColor,
    bg: CtColor,
    attrs: Attrs,
}

/// Turns successive frames into minimal escape-sequence updates.
///
/// Keeps the last presented buffer (`front`) and, for each new frame, writes only the cells
/// that changed — tracking cursor position and the current SGR "pen" so redundant moves and
/// color codes are skipped.
#[derive(Debug)]
pub struct DiffRenderer {
    front: CellBuffer,
    back: CellBuffer,
    depth: ColorDepth,
    full_redraw: bool,
    pen: Option<Pen>,
    cursor: Option<Point>,
    /// Number of cells written by the last `render` (for tests and stats).
    pub last_cells_written: usize,
}

impl DiffRenderer {
    /// A renderer that will fully redraw on its first frame.
    pub fn new(depth: ColorDepth) -> Self {
        DiffRenderer {
            front: CellBuffer::new(Size::default()),
            back: CellBuffer::new(Size::default()),
            depth,
            full_redraw: true,
            pen: None,
            cursor: None,
            last_cells_written: 0,
        }
    }

    /// Color depth used for output.
    pub fn depth(&self) -> ColorDepth {
        self.depth
    }

    /// Forget the screen state; the next frame clears and redraws everything.
    pub fn invalidate(&mut self) {
        self.full_redraw = true;
        self.pen = None;
        self.cursor = None;
    }

    /// The buffer currently believed to be on screen.
    pub fn front(&self) -> &CellBuffer {
        &self.front
    }

    /// Rasterise `frame` and append the escape sequences that update the screen to `out`.
    pub fn render(&mut self, frame: &Frame, out: &mut Vec<u8>) -> io::Result<()> {
        self.back.render(frame);
        let size = self.back.size();
        let full = self.full_redraw || self.front.size() != size;
        self.last_cells_written = 0;

        let mut body: Vec<u8> = Vec::new();
        if full {
            body.queue(SetAttribute(Attribute::Reset))?;
            body.queue(ResetColor)?;
            body.queue(Clear(ClearType::All))?;
            self.pen = Some(Pen {
                fg: CtColor::Reset,
                bg: CtColor::Reset,
                attrs: Attrs::NONE,
            });
            self.cursor = None;
            self.front.resize(size); // blank == what the terminal shows after a clear
            self.full_redraw = false;
        }

        let back = std::mem::replace(&mut self.back, CellBuffer::new(Size::default()));
        for y in 0..size.h {
            let back_row = back.row(y);
            for x in 0..usize::from(size.w) {
                let g = back_row[x];
                if g.ch == CONTINUATION || g == self.front.row(y)[x] {
                    continue;
                }
                let wide = back_row.get(x + 1).is_some_and(|n| n.ch == CONTINUATION);
                self.emit(&mut body, Point::new(x as i32, i32::from(y)), g, wide)?;
            }
        }
        self.back = back;

        if !body.is_empty() {
            out.queue(BeginSynchronizedUpdate)?;
            out.extend_from_slice(&body);
            out.queue(EndSynchronizedUpdate)?;
        }
        std::mem::swap(&mut self.front, &mut self.back);
        Ok(())
    }

    fn emit(&mut self, out: &mut Vec<u8>, p: Point, g: Glyph, wide: bool) -> io::Result<()> {
        if self.cursor != Some(p) {
            out.queue(MoveTo(p.x as u16, p.y as u16))?;
        }
        let want = Pen {
            fg: to_terminal_color(g.fg, self.depth),
            bg: to_terminal_color(g.bg.unwrap_or_default(), self.depth),
            attrs: effective_attrs(g.attrs),
        };
        self.set_pen(out, want)?;
        out.queue(Print(g.ch))?;
        self.cursor = Some(Point::new(p.x + if wide { 2 } else { 1 }, p.y));
        self.last_cells_written += 1;
        Ok(())
    }

    fn set_pen(&mut self, out: &mut Vec<u8>, want: Pen) -> io::Result<()> {
        let cur = self.pen;
        let attrs_changed = cur.is_none_or(|c| c.attrs != want.attrs);
        if attrs_changed {
            out.queue(SetAttribute(Attribute::Reset))?;
            for (flag, attr) in [
                (Attrs::BOLD, Attribute::Bold),
                (Attrs::DIM, Attribute::Dim),
                (Attrs::ITALIC, Attribute::Italic),
                (Attrs::UNDERLINE, Attribute::Underlined),
                (Attrs::REVERSE, Attribute::Reverse),
            ] {
                if want.attrs.contains(flag) {
                    out.queue(SetAttribute(attr))?;
                }
            }
        }
        // SGR reset also resets colors, so re-send them after an attribute change.
        if attrs_changed || cur.is_none_or(|c| c.fg != want.fg) {
            out.queue(SetForegroundColor(want.fg))?;
        }
        if attrs_changed || cur.is_none_or(|c| c.bg != want.bg) {
            out.queue(SetBackgroundColor(want.bg))?;
        }
        self.pen = Some(want);
        Ok(())
    }
}

/// Terminals have a single "intensity" slot: SGR 1 (bold) and SGR 2 (dim) override each
/// other. When both are requested, bold wins.
pub fn effective_attrs(a: Attrs) -> Attrs {
    if a.contains(Attrs::BOLD) && a.contains(Attrs::DIM) {
        let mut out = Attrs::NONE;
        for f in [Attrs::BOLD, Attrs::ITALIC, Attrs::UNDERLINE, Attrs::REVERSE] {
            if a.contains(f) {
                out |= f;
            }
        }
        out
    } else {
        a
    }
}

/// Write a frame's update to `w` in a single `write_all`.
pub fn present_to<W: Write>(r: &mut DiffRenderer, frame: &Frame, w: &mut W) -> io::Result<()> {
    let mut buf = Vec::new();
    r.render(frame, &mut buf)?;
    if !buf.is_empty() {
        w.write_all(&buf)?;
        w.flush()?;
    }
    Ok(())
}
