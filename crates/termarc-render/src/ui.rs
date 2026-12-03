//! Immediate-mode UI helpers. They only emit [`DrawCmd`](crate::DrawCmd)s, so they work with
//! every backend.

use crate::buffer::char_width;
use crate::{BorderStyle, LayerMut, Line, Span, Style};
use termarc_core::{Attrs, Color, Point, Rect};

/// Display width of a string in cells.
pub fn str_width(s: &str) -> usize {
    s.chars().map(char_width).sum()
}

/// A cleared, bordered panel. Returns the inner area.
pub fn panel(layer: &mut LayerMut<'_>, rect: Rect, title: Option<&str>, style: Style) -> Rect {
    layer.clear(rect, style);
    layer.border(rect, BorderStyle::Single, style, title);
    rect.inner(1)
}

/// Text centred horizontally in the first row of `rect`.
pub fn centered_text(layer: &mut LayerMut<'_>, rect: Rect, text: &str, style: Style) {
    let w = str_width(text) as i32;
    let x = rect.x + ((rect.w - w) / 2).max(0);
    layer.text_clipped(
        Point::new(x, rect.y),
        text,
        style,
        rect.w.clamp(0, 65535) as u16,
    );
}

/// A horizontal bar in the first row of `rect`, `value/max` full, with a centred label like
/// `"HP: 7/10"`.
pub fn progress_bar(
    layer: &mut LayerMut<'_>,
    rect: Rect,
    value: i32,
    max: i32,
    fill: Color,
    empty: Color,
    label: &str,
) {
    let row = rect.row(0);
    if row.is_empty() {
        return;
    }
    let filled = if max <= 0 {
        0
    } else {
        ((i64::from(value.clamp(0, max)) * i64::from(row.w) + i64::from(max) / 2) / i64::from(max))
            as i32
    };
    let (a, b) = row.split_left(filled);
    layer.clear(a, Style::DEFAULT.on(fill));
    layer.clear(b, Style::DEFAULT.on(empty));
    let text = if label.is_empty() {
        format!("{value}/{max}")
    } else {
        format!("{label}: {value}/{max}")
    };
    centered_text(layer, row, &text, Style::fg(Color::WHITE).with(Attrs::BOLD));
}

/// Word-wrap a styled line to `width` columns. Words longer than the width are split.
/// Leading spaces of continuation lines are dropped.
pub fn wrap(line: &Line, width: usize) -> Vec<Line> {
    if width == 0 {
        return Vec::new();
    }
    // Tokenise into (text, style, is_space) runs.
    let mut tokens: Vec<(String, Style, bool)> = Vec::new();
    for span in &line.0 {
        let mut cur = String::new();
        let mut cur_space = None;
        for ch in span.text.chars() {
            let sp = ch == ' ';
            if cur_space.is_some_and(|s| s != sp) {
                tokens.push((
                    std::mem::take(&mut cur),
                    span.style,
                    cur_space.unwrap_or(false),
                ));
            }
            cur_space = Some(sp);
            cur.push(ch);
        }
        if !cur.is_empty() {
            tokens.push((cur, span.style, cur_space.unwrap_or(false)));
        }
    }

    let mut out: Vec<Line> = vec![Line::default()];
    let mut used = 0usize;
    let push = |out: &mut Vec<Line>, text: &str, style: Style| {
        let l = out.last_mut().expect("non-empty");
        match l.0.last_mut() {
            Some(s) if s.style == style => s.text.push_str(text),
            _ => l.0.push(Span::styled(text, style)),
        }
    };
    for (text, style, is_space) in tokens {
        let w = str_width(&text);
        if is_space {
            if used == 0 {
                continue;
            }
            if used + w <= width {
                push(&mut out, &text, style);
                used += w;
            } else {
                out.push(Line::default());
                used = 0;
            }
            continue;
        }
        if used + w > width && used > 0 {
            out.push(Line::default());
            used = 0;
        }
        if w <= width - used {
            push(&mut out, &text, style);
            used += w;
            continue;
        }
        // Hard-split an over-long word.
        let mut chunk = String::new();
        for ch in text.chars() {
            let cw = char_width(ch);
            if used + cw > width {
                push(&mut out, &chunk, style);
                chunk.clear();
                out.push(Line::default());
                used = 0;
            }
            chunk.push(ch);
            used += cw;
        }
        if !chunk.is_empty() {
            push(&mut out, &chunk, style);
        }
    }
    // Trim trailing spaces on each line.
    for l in &mut out {
        while let Some(s) = l.0.last_mut() {
            let t = s.text.trim_end_matches(' ').len();
            s.text.truncate(t);
            if s.text.is_empty() {
                l.0.pop();
            } else {
                break;
            }
        }
    }
    out
}

/// Draw one styled line at `pos`, truncated to `max_width`.
pub fn line(layer: &mut LayerMut<'_>, pos: Point, line: &Line, max_width: u16) {
    let mut x = pos.x;
    let mut left = usize::from(max_width);
    for s in &line.0 {
        if left == 0 {
            break;
        }
        let w = str_width(&s.text).min(left);
        layer.text_clipped(Point::new(x, pos.y), s.text.clone(), s.style, w as u16);
        x += w as i32;
        left -= w;
    }
}

/// A scrolling message log: wraps every message to the rect width and shows the most recent
/// rows that fit (newest at the bottom).
pub fn message_log(layer: &mut LayerMut<'_>, rect: Rect, messages: &[Line]) {
    if rect.is_empty() {
        return;
    }
    let width = rect.w as usize;
    let rows: Vec<Line> = messages.iter().flat_map(|m| wrap(m, width)).collect();
    let skip = rows.len().saturating_sub(rect.h as usize);
    for (i, l) in rows[skip..].iter().enumerate() {
        line(
            layer,
            Point::new(rect.x, rect.y + i as i32),
            l,
            rect.w as u16,
        );
    }
}

/// A vertical list with an optional highlighted selection, scrolled so the selection is
/// visible. Returns the index of the first visible item.
pub fn list_select(
    layer: &mut LayerMut<'_>,
    rect: Rect,
    items: &[Line],
    selected: Option<usize>,
    highlight: Style,
) -> usize {
    if rect.is_empty() {
        return 0;
    }
    let h = rect.h as usize;
    let first = match selected {
        Some(s) if s >= h => s + 1 - h,
        _ => 0,
    };
    for (row, (i, item)) in items.iter().enumerate().skip(first).take(h).enumerate() {
        let y = rect.y + row as i32;
        let pos = Point::new(rect.x, y);
        if Some(i) == selected {
            layer.clear(Rect::new(rect.x, y, rect.w, 1), highlight);
            let hl = Line(
                item.0
                    .iter()
                    .map(|s| {
                        Span::styled(
                            s.text.clone(),
                            Style {
                                fg: highlight.fg,
                                ..s.style
                            },
                        )
                    })
                    .collect(),
            );
            line(layer, pos, &hl, rect.w as u16);
        } else {
            line(layer, pos, item, rect.w as u16);
        }
    }
    first
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CellBuffer, Frame};
    use insta::assert_snapshot;
    use proptest::prelude::*;
    use termarc_core::Size;

    fn plain(lines: &[Line]) -> Vec<String> {
        lines.iter().map(Line::plain).collect()
    }

    #[test]
    fn wrap_words() {
        let l = Line::from("the quick brown fox jumps");
        assert_eq!(plain(&wrap(&l, 10)), ["the quick", "brown fox", "jumps"]);
        assert_eq!(plain(&wrap(&l, 100)), ["the quick brown fox jumps"]);
        assert_eq!(
            plain(&wrap(&Line::from("abcdefghij"), 4)),
            ["abcd", "efgh", "ij"]
        );
        assert_eq!(plain(&wrap(&Line::from("  lead"), 10)), ["lead"]);
        assert_eq!(plain(&wrap(&Line::from("ab  cd"), 3)), ["ab", "cd"]);
        assert!(wrap(&l, 0).is_empty());
    }

    #[test]
    fn wrap_preserves_styles() {
        let red = Style::fg(Color::RED);
        let l = Line::from("You hit the ")
            .push(Span::styled("orc", red))
            .push(" hard.");
        let w = wrap(&l, 14);
        assert_eq!(plain(&w), ["You hit the", "orc hard."]);
        assert_eq!(w[1].0[0], Span::styled("orc", red));
    }

    proptest! {
        #[test]
        fn wrap_respects_width_and_keeps_words(words in proptest::collection::vec("[a-z]{1,12}", 0..20), width in 1usize..20) {
            let text = words.join(" ");
            let out = wrap(&Line::from(text.as_str()), width);
            for l in &out {
                prop_assert!(str_width(&l.plain()) <= width, "{:?} too wide", l.plain());
            }
            let joined: String = out.iter().map(Line::plain).collect::<Vec<_>>().join("").replace(' ', "");
            prop_assert_eq!(joined, text.replace(' ', ""));
        }
    }

    #[test]
    fn widgets_snapshot() {
        let mut f = Frame::new(Size::new(30, 12));
        {
            let mut l = f.layer(0);
            let inner = panel(
                &mut l,
                Rect::new(0, 0, 30, 12),
                Some("Status"),
                Style::DEFAULT,
            );
            progress_bar(
                &mut l,
                inner.row(0),
                7,
                10,
                Color::RED,
                Color::DARK_GREY,
                "HP",
            );
            progress_bar(&mut l, inner.row(1), 0, 0, Color::RED, Color::DARK_GREY, "");
            let msgs: Vec<Line> = vec![
                "Welcome to the dungeon.".into(),
                "A goblin appears and snarls at you menacingly.".into(),
                "You hit the goblin.".into(),
            ];
            message_log(&mut l, Rect::new(inner.x, inner.y + 3, inner.w, 3), &msgs);
            let items: Vec<Line> = ["potion", "scroll", "dagger", "shield"]
                .iter()
                .map(|s| Line::from(*s))
                .collect();
            let first = list_select(
                &mut l,
                Rect::new(inner.x, inner.y + 7, 10, 2),
                &items,
                Some(2),
                Style::fg(Color::BLACK).on(Color::YELLOW),
            );
            assert_eq!(first, 1);
            centered_text(&mut l, inner.row(9), "[esc] close", Style::DEFAULT);
        }
        let b = CellBuffer::rasterize(&f);
        // the bar's filled part has the fill background
        assert_eq!(b.get(Point::new(1, 1)).unwrap().bg, Some(Color::RED));
        assert_eq!(b.get(Point::new(28, 1)).unwrap().bg, Some(Color::DARK_GREY));
        assert_snapshot!(b.to_text());
    }
}
