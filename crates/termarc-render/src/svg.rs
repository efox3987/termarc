//! Export a [`CellBuffer`] as an SVG image: screenshots for docs and bug reports, straight from
//! the headless backend.
//!
//! Glyphs whose shape *is* the picture are drawn as geometry, so they look the same whatever
//! font the viewer has: Braille dots (U+2800–U+28FF), block elements (`█ ▀ ▄ ▌ ▐ ░ ▒ ▓`) and
//! light box-drawing lines. Everything else is text in a monospace font, each character placed
//! at its own column so a font with different metrics can't drift out of the grid.
//!
//! ```
//! use termarc_core::{Color, Glyph, Point, Size};
//! use termarc_render::{CellBuffer, Frame, svg::SvgOptions};
//!
//! let mut frame = Frame::new(Size::new(6, 2));
//! frame.layer(0).glyph(Point::new(1, 0), Glyph::new('@').fg(Color::YELLOW));
//! let svg = CellBuffer::rasterize(&frame).to_svg(&SvgOptions::default());
//! assert!(svg.starts_with("<svg") && svg.contains(">@</text>"));
//! ```

use std::collections::BTreeMap;
use std::fmt::Write as _;

use termarc_core::{Attrs, Color, Glyph};

use crate::{CONTINUATION, CellBuffer};

/// How to draw the image.
#[derive(Clone, Debug, PartialEq)]
pub struct SvgOptions {
    /// Width of one cell, in SVG units (pixels at 1:1).
    pub cell_w: f32,
    /// Height of one cell.
    pub cell_h: f32,
    /// Font size for text glyphs.
    pub font_size: f32,
    /// What `Color::Reset` means for backgrounds.
    pub background: (u8, u8, u8),
    /// What `Color::Reset` means for text.
    pub foreground: (u8, u8, u8),
    /// CSS font-family list for text glyphs.
    pub font_family: String,
    /// Blank margin around the grid.
    pub padding: f32,
}

impl Default for SvgOptions {
    fn default() -> Self {
        SvgOptions {
            cell_w: 9.6,
            cell_h: 19.0,
            font_size: 16.0,
            background: crate::DEFAULT_BG,
            foreground: crate::DEFAULT_FG,
            font_family: "Menlo, Consolas, 'DejaVu Sans Mono', 'Liberation Mono', monospace".into(),
            padding: 12.0,
        }
    }
}

/// Where each of the 8 Braille dot bits sits in its 2×4 cell: (column, row).
const BRAILLE_DOTS: [(u8, u8); 8] = [
    (0, 0),
    (0, 1),
    (0, 2),
    (1, 0),
    (1, 1),
    (1, 2),
    (0, 3),
    (1, 3),
];

/// The resolved look of one cell.
struct Cell {
    ch: char,
    fg: (u8, u8, u8),
    bg: (u8, u8, u8),
    attrs: Attrs,
}

fn resolve(g: &Glyph, o: &SvgOptions) -> Cell {
    let fg = g.fg.to_rgb().unwrap_or(o.foreground);
    let bg = g.bg.and_then(Color::to_rgb).unwrap_or(o.background);
    let (fg, bg) = if g.attrs.contains(Attrs::REVERSE) {
        (bg, fg)
    } else {
        (fg, bg)
    };
    Cell {
        ch: g.ch,
        fg,
        bg,
        attrs: g.attrs,
    }
}

fn hex((r, g, b): (u8, u8, u8)) -> String {
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn escape(c: char, out: &mut String) {
    match c {
        '&' => out.push_str("&amp;"),
        '<' => out.push_str("&lt;"),
        '>' => out.push_str("&gt;"),
        '"' => out.push_str("&quot;"),
        c if c.is_control() => out.push('?'),
        c => out.push(c),
    }
}

/// Which edges a light box-drawing character connects: (left, right, up, down).
fn box_edges(c: char) -> Option<(bool, bool, bool, bool)> {
    Some(match c {
        '─' => (true, true, false, false),
        '│' => (false, false, true, true),
        '┌' => (false, true, false, true),
        '┐' => (true, false, false, true),
        '└' => (false, true, true, false),
        '┘' => (true, false, true, false),
        '├' => (false, true, true, true),
        '┤' => (true, false, true, true),
        '┬' => (true, true, false, true),
        '┴' => (true, true, true, false),
        '┼' => (true, true, true, true),
        _ => return None,
    })
}

/// Block elements as (x0, y0, x1, y1) fractions of the cell, and an opacity.
fn block(c: char) -> Option<((f32, f32, f32, f32), f32)> {
    Some(match c {
        '█' => ((0.0, 0.0, 1.0, 1.0), 1.0),
        '▀' => ((0.0, 0.0, 1.0, 0.5), 1.0),
        '▄' => ((0.0, 0.5, 1.0, 1.0), 1.0),
        '▌' => ((0.0, 0.0, 0.5, 1.0), 1.0),
        '▐' => ((0.5, 0.0, 1.0, 1.0), 1.0),
        '░' => ((0.0, 0.0, 1.0, 1.0), 0.25),
        '▒' => ((0.0, 0.0, 1.0, 1.0), 0.5),
        '▓' => ((0.0, 0.0, 1.0, 1.0), 0.75),
        _ => return None,
    })
}

/// A run of text glyphs sharing colour and attributes.
struct TextRun {
    y: u16,
    fg: (u8, u8, u8),
    attrs: Attrs,
    xs: Vec<u16>,
    text: String,
}

impl CellBuffer {
    /// Draw this buffer as a standalone SVG document. See the [module docs](crate::svg).
    pub fn to_svg(&self, o: &SvgOptions) -> String {
        let size = self.size();
        let (cw, ch) = (o.cell_w, o.cell_h);
        let width = f32::from(size.w) * cw + 2.0 * o.padding;
        let height = f32::from(size.h) * ch + 2.0 * o.padding;
        let mut out = String::new();
        let _ = write!(
            out,
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="{width:.0}" height="{height:.0}" viewBox="0 0 {width:.1} {height:.1}">"#
        );
        let _ = write!(
            out,
            r#"<rect width="100%" height="100%" rx="8" fill="{}"/><g transform="translate({p:.1} {p:.1})">"#,
            hex(o.background),
            p = o.padding
        );
        // backgrounds: one rect per run of equal, non-default background
        for y in 0..size.h {
            let row: Vec<Cell> = self.row(y).iter().map(|g| resolve(g, o)).collect();
            let mut x = 0;
            while x < row.len() {
                let bg = row[x].bg;
                let start = x;
                while x < row.len() && row[x].bg == bg {
                    x += 1;
                }
                if bg != o.background {
                    let _ = write!(
                        out,
                        r#"<rect x="{:.1}" y="{:.1}" width="{:.1}" height="{:.1}" fill="{}"/>"#,
                        start as f32 * cw,
                        f32::from(y) * ch,
                        (x - start) as f32 * cw + 0.3,
                        ch + 0.3,
                        hex(bg)
                    );
                }
            }
        }
        // geometry, gathered into one path per colour; text, gathered into runs
        let mut dots: BTreeMap<(u8, u8, u8), String> = BTreeMap::new();
        let mut lines: BTreeMap<(u8, u8, u8), String> = BTreeMap::new();
        let mut shades = String::new();
        let mut runs: Vec<TextRun> = Vec::new();
        let dot = (cw * 0.36).min(ch * 0.18);
        for y in 0..size.h {
            for (x, g) in self.row(y).iter().enumerate() {
                let c = resolve(g, o);
                let (x0, y0) = (x as f32 * cw, f32::from(y) * ch);
                if c.ch == ' ' || c.ch == CONTINUATION {
                    continue;
                }
                if ('\u{2800}'..='\u{28FF}').contains(&c.ch) {
                    let bits = c.ch as u32 - 0x2800;
                    let path = dots.entry(c.fg).or_default();
                    for (i, (dx, dy)) in BRAILLE_DOTS.iter().enumerate() {
                        if bits & (1 << i) != 0 {
                            let cx = x0 + cw * (0.25 + 0.5 * f32::from(*dx)) - dot / 2.0;
                            let cy = y0 + ch * (0.125 + 0.25 * f32::from(*dy)) - dot / 2.0;
                            let _ = write!(path, "M{cx:.1} {cy:.1}h{dot:.1}v{dot:.1}h-{dot:.1}z");
                        }
                    }
                } else if let Some(((fx0, fy0, fx1, fy1), opacity)) = block(c.ch) {
                    let (bx, by) = (x0 + fx0 * cw, y0 + fy0 * ch);
                    let (bw, bh) = ((fx1 - fx0) * cw + 0.3, (fy1 - fy0) * ch + 0.3);
                    if opacity < 1.0 {
                        let _ = write!(
                            shades,
                            r#"<rect x="{bx:.1}" y="{by:.1}" width="{bw:.1}" height="{bh:.1}" fill="{}" fill-opacity="{opacity}"/>"#,
                            hex(c.fg)
                        );
                    } else {
                        let _ = write!(
                            dots.entry(c.fg).or_default(),
                            "M{bx:.1} {by:.1}h{bw:.1}v{bh:.1}h-{bw:.1}z"
                        );
                    }
                } else if let Some((l, r, u, d)) = box_edges(c.ch) {
                    let (mx, my) = (x0 + cw / 2.0, y0 + ch / 2.0);
                    let path = lines.entry(c.fg).or_default();
                    for (on, ex, ey) in
                        [(l, x0, my), (r, x0 + cw, my), (u, mx, y0), (d, mx, y0 + ch)]
                    {
                        if on {
                            let _ = write!(path, "M{mx:.1} {my:.1}L{ex:.1} {ey:.1}");
                        }
                    }
                } else {
                    let x = x as u16;
                    match runs.last_mut() {
                        Some(r) if r.y == y && r.fg == c.fg && r.attrs == c.attrs => {
                            r.xs.push(x);
                            escape(c.ch, &mut r.text);
                        }
                        _ => {
                            let mut text = String::new();
                            escape(c.ch, &mut text);
                            runs.push(TextRun {
                                y,
                                fg: c.fg,
                                attrs: c.attrs,
                                xs: vec![x],
                                text,
                            });
                        }
                    }
                }
            }
        }
        out.push_str(&shades);
        for (colour, d) in &dots {
            let _ = write!(out, r#"<path fill="{}" d="{d}"/>"#, hex(*colour));
        }
        for (colour, d) in &lines {
            let _ = write!(
                out,
                r#"<path fill="none" stroke="{}" stroke-width="1.3" stroke-linecap="square" d="{d}"/>"#,
                hex(*colour)
            );
        }
        if !runs.is_empty() {
            let _ = write!(
                out,
                r#"<g font-family="{}" font-size="{}" xml:space="preserve">"#,
                o.font_family.replace('"', "'"),
                o.font_size
            );
            for r in &runs {
                let xs: Vec<String> =
                    r.xs.iter()
                        .map(|x| format!("{:.1}", f32::from(*x) * cw))
                        .collect();
                let mut style = String::new();
                if r.attrs.contains(Attrs::BOLD) {
                    style.push_str(r#" font-weight="bold""#);
                }
                if r.attrs.contains(Attrs::ITALIC) {
                    style.push_str(r#" font-style="italic""#);
                }
                if r.attrs.contains(Attrs::UNDERLINE) {
                    style.push_str(r#" text-decoration="underline""#);
                }
                if r.attrs.contains(Attrs::DIM) && !r.attrs.contains(Attrs::BOLD) {
                    style.push_str(r#" fill-opacity="0.6""#);
                }
                let _ = write!(
                    out,
                    r#"<text x="{}" y="{:.1}" fill="{}"{style}>{}</text>"#,
                    xs.join(" "),
                    f32::from(r.y) * ch + ch * 0.76,
                    hex(r.fg),
                    r.text
                );
            }
            out.push_str("</g>");
        }
        out.push_str("</g></svg>\n");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Frame, Style};
    use termarc_core::{Point, Size};

    fn buf(w: u16, h: u16, draw: impl FnOnce(&mut Frame)) -> CellBuffer {
        let mut f = Frame::new(Size::new(w, h));
        draw(&mut f);
        CellBuffer::rasterize(&f)
    }

    fn count(s: &str, pat: &str) -> usize {
        s.matches(pat).count()
    }

    #[test]
    fn blank_is_just_the_ground() {
        let svg = buf(10, 4, |_| {}).to_svg(&SvgOptions::default());
        assert_eq!(count(&svg, "<rect"), 1);
        assert!(!svg.contains("<text") && !svg.contains("<path"));
        assert!(svg.contains(r#"width="120" height="100""#), "{svg}");
    }

    #[test]
    fn braille_dots_become_squares() {
        let svg = buf(2, 1, |f| {
            f.layer(0)
                .glyph(Point::new(0, 0), Glyph::new('⣿').fg(Color::RED));
            f.layer(0)
                .glyph(Point::new(1, 0), Glyph::new('⠁').fg(Color::RED));
        })
        .to_svg(&SvgOptions::default());
        assert_eq!(count(&svg, "M"), 9, "8 + 1 dots: {svg}");
        assert_eq!(count(&svg, "<path"), 1, "one path per colour");
        assert!(!svg.contains("<text"), "no font needed");
    }

    #[test]
    fn box_drawing_becomes_lines() {
        let svg = buf(3, 1, |f| {
            f.layer(0).text(Point::new(0, 0), "┌─┐", Style::default());
        })
        .to_svg(&SvgOptions::default());
        assert_eq!(
            count(&svg, "L"),
            6,
            "two edges each for the corners and the line: {svg}"
        );
        assert!(!svg.contains("<text"));
    }

    #[test]
    fn text_is_escaped_and_placed_per_column() {
        let svg = buf(8, 1, |f| {
            f.layer(0)
                .text(Point::new(2, 0), "a<&\"b", Style::fg(Color::GREEN));
        })
        .to_svg(&SvgOptions::default());
        assert!(svg.contains(r#"x="19.2 28.8 38.4 48.0 57.6""#), "{svg}");
        assert!(svg.contains(">a&lt;&amp;&quot;b</text>"), "{svg}");
        assert_eq!(count(&svg, "<text"), 1, "one run");
    }

    #[test]
    fn colours_attributes_and_reverse() {
        let svg = buf(4, 1, |f| {
            f.layer(0).glyph(
                Point::new(0, 0),
                Glyph::new('x')
                    .fg(Color::rgb(1, 2, 3))
                    .bg(Color::rgb(250, 0, 0)),
            );
            f.layer(0)
                .glyph(Point::new(1, 0), Glyph::new('y').attrs(Attrs::BOLD));
            f.layer(0).glyph(
                Point::new(2, 0),
                Glyph::new('z')
                    .fg(Color::rgb(9, 9, 9))
                    .bg(Color::rgb(7, 7, 7))
                    .attrs(Attrs::REVERSE),
            );
        })
        .to_svg(&SvgOptions::default());
        assert!(svg.contains(r##"fill="#fa0000""##) && svg.contains(r##"fill="#010203""##));
        assert!(svg.contains(r#"font-weight="bold""#));
        // reversed: the background is the old foreground and the text the old background
        assert!(
            svg.contains(r##"fill="#090909"/>"##) && svg.contains(r##"fill="#070707">z<"##),
            "{svg}"
        );
    }

    #[test]
    fn half_blocks_and_shades() {
        let svg = buf(3, 1, |f| {
            f.layer(0)
                .text(Point::new(0, 0), "▀░█", Style::fg(Color::WHITE));
        })
        .to_svg(&SvgOptions::default());
        assert!(svg.contains(r#"fill-opacity="0.25""#));
        assert_eq!(count(&svg, "<path"), 1, "▀ and █ share a path");
    }

    #[test]
    fn tags_balance() {
        let svg = buf(20, 3, |f| {
            f.layer(0)
                .text(Point::new(0, 0), "┌ hi ┐ ⣿ █", Style::fg(Color::CYAN));
            f.layer(0)
                .text(Point::new(0, 1), "漢字 ok", Style::default());
        })
        .to_svg(&SvgOptions::default());
        for tag in ["svg", "g", "text"] {
            let open = count(&svg, &format!("<{tag} ")) + count(&svg, &format!("<{tag}>"));
            assert_eq!(open, count(&svg, &format!("</{tag}>")), "<{tag}> balanced");
        }
        // spaces aren't drawn; every character is placed at its own column instead, and a
        // wide character takes two
        assert!(
            svg.contains(r##"x="0.0 19.2 48.0 57.6" y="33.4" fill="#cccccc">漢字ok<"##),
            "{svg}"
        );
    }
}
