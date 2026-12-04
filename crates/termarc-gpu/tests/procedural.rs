//! Procedural glyphs: the shader against its CPU twin, and the geometry's promises
//! (blocks tile, lines join seamlessly across cells, Braille dots where their bits say).
#![allow(missing_docs)]

use termarc_core::{Color, Glyph, Point, Size};
use termarc_gpu::cells::{CellPass, Layout};
use termarc_gpu::device::{self, Offscreen, TARGET_FORMAT};
use termarc_gpu::font::Fonts;
use termarc_gpu::procedural::{coverage, is_procedural};
use termarc_gpu::reference;
use termarc_render::{CellBuffer, Frame};

fn all() -> Vec<char> {
    (0x2500u32..0x25a0)
        .chain(0x2800..0x2900)
        .chain([0x2665])
        .filter_map(char::from_u32)
        .collect()
}

const SIZES: [(u32, u32); 9] = [
    (6, 12),
    (7, 15),
    (8, 16),
    (9, 19),
    (10, 21),
    (13, 27),
    (16, 33),
    (19, 40),
    (24, 48),
];

#[test]
fn every_procedural_glyph_matches_its_cpu_twin_exactly() {
    let Some(gpu) = device::shared() else { return };
    let chars = all();
    let cols = 32u16;
    let rows = chars.len().div_ceil(usize::from(cols)) as u16;
    let mut f = Frame::new(Size::new(cols, rows));
    for (i, &c) in chars.iter().enumerate() {
        let p = Point::new(
            (i % usize::from(cols)) as i32,
            (i / usize::from(cols)) as i32,
        );
        f.layer(0).glyph(
            p,
            Glyph::new(c)
                .fg(Color::rgb(255, 255, 255))
                .bg(Color::rgb(0, 0, 0)),
        );
    }
    let buf = CellBuffer::rasterize(&f);
    for cell in SIZES {
        let mut pass = CellPass::new(
            gpu,
            TARGET_FORMAT,
            Fonts::bundled_only(),
            cell.1 as f32 * 0.75,
        );
        let target = (u32::from(cols) * cell.0, u32::from(rows) * cell.1);
        let layout = Layout::centred(buf.size(), cell, target);
        let t = Offscreen::new(gpu, target.0, target.1);
        pass.render_to(gpu, &buf, layout, &t.view);
        let got = t.read(gpu);
        let want = reference::render(&buf, layout, pass.glyphs());
        // white on black: a coverage count off by one would move a channel by 5+
        let d = reference::compare(&got, &want, 1);
        assert_eq!(d.over, 0, "{cell:?}: {d:?}");
    }
}

fn grid(c: char, w: u32, h: u32) -> Vec<u32> {
    (0..h)
        .flat_map(|y| (0..w).map(move |x| coverage(c as u32, w, h, x, y)))
        .collect()
}

/// Widths from tiny to large (odd and even), each with a short, typical and tall height.
fn sizes() -> impl Iterator<Item = (u32, u32)> {
    [4u32, 5, 6, 7, 8, 9, 10, 11, 13, 16, 19, 24]
        .into_iter()
        .flat_map(|w| [w + 3, w * 2 + 1, w * 2 + 5].map(move |h| (w, h)))
}

#[test]
fn complementary_blocks_tile_exactly() {
    let pairs = [
        ('▀', '▄'),
        ('▌', '▐'),
        ('▔', '▇'),
        ('▏', '▕'), // left 1/8 + right 1/8 don't tile; checked as disjoint only
        ('▘', '▟'),
        ('▝', '▙'),
        ('▖', '▜'),
        ('▗', '▛'),
        ('▚', '▞'),
    ];
    for (w, h) in sizes() {
        for (a, b) in pairs {
            let (ga, gb) = (grid(a, w, h), grid(b, w, h));
            for (i, (x, y)) in ga.iter().zip(&gb).enumerate() {
                assert!(x + y <= 16, "{a}{b} overlap at {i} in {w}x{h}");
                assert!(*x == 0 || *x == 16, "{a} is crisp");
                if (a, b) != ('▏', '▕') {
                    assert_eq!(x + y, 16, "{a}{b} leave a gap at {i} in {w}x{h}");
                }
            }
        }
        assert!(grid('█', w, h).iter().all(|&n| n == 16));
        assert!(grid('░', w, h).iter().all(|&n| n == 4));
        assert!(grid('▒', w, h).iter().all(|&n| n == 8));
        assert!(grid('▓', w, h).iter().all(|&n| n == 12));
        // eighths grow monotonically
        for k in 0x2581u32..0x2588 {
            let (lo, hi) = (char::from_u32(k).unwrap(), char::from_u32(k + 1).unwrap());
            let (a, b) = (grid(lo, w, h), grid(hi, w, h));
            assert!(a.iter().zip(&b).all(|(x, y)| x <= y), "{lo} inside {hi}");
        }
    }
}

fn arms(c: char) -> u32 {
    termarc_gpu::procedural::BOX[(c as u32 - 0x2500) as usize]
}

fn column(g: &[u32], w: u32, h: u32, x: u32) -> Vec<u32> {
    (0..h).map(|y| g[(y * w + x) as usize]).collect()
}

fn row(g: &[u32], w: u32, y: u32) -> Vec<u32> {
    g[(y * w) as usize..((y + 1) * w) as usize].to_vec()
}

#[test]
fn box_lines_join_seamlessly_across_cells() {
    // the straight line each arm weight must meet at the cell edge
    let horizontal = ['─', '━', '═'];
    let vertical = ['│', '┃', '║'];
    // below 6px a double line (3px) can't help touching the cell edge
    for (w, h) in sizes().filter(|(w, _)| *w >= 6) {
        for cp in 0x2500u32..0x2580 {
            let c = char::from_u32(cp).unwrap();
            let e = arms(c);
            if e >> 8 != 0 {
                continue; // dashes, arcs and diagonals are checked elsewhere
            }
            let g = grid(c, w, h);
            let (up, right, down, left) = (e & 3, (e >> 2) & 3, (e >> 4) & 3, (e >> 6) & 3);
            for (weight, edge, line) in [(left, 0, horizontal), (right, w - 1, horizontal)] {
                let got = column(&g, w, h, edge);
                if weight == 0 {
                    assert!(
                        got.iter().all(|&n| n == 0),
                        "{c} has no arm at x={edge} ({w}x{h})"
                    );
                } else {
                    let l = line[weight as usize - 1];
                    assert_eq!(
                        got,
                        column(&grid(l, w, h), w, h, edge),
                        "{c} meets {l} ({w}x{h})"
                    );
                }
            }
            for (weight, edge, line) in [(up, 0, vertical), (down, h - 1, vertical)] {
                let got = row(&g, w, edge);
                if weight == 0 {
                    assert!(
                        got.iter().all(|&n| n == 0),
                        "{c} has no arm at y={edge} ({w}x{h})"
                    );
                } else {
                    let l = line[weight as usize - 1];
                    assert_eq!(got, row(&grid(l, w, h), w, edge), "{c} meets {l} ({w}x{h})");
                }
            }
        }
        // rounded corners meet light lines too
        for (c, right, down) in [
            ('╭', true, true),
            ('╮', false, true),
            ('╯', false, false),
            ('╰', true, false),
        ] {
            let g = grid(c, w, h);
            let ex = if right { w - 1 } else { 0 };
            let ey = if down { h - 1 } else { 0 };
            assert_eq!(
                column(&g, w, h, ex),
                column(&grid('─', w, h), w, h, ex),
                "{c} ({w}x{h})"
            );
            assert_eq!(
                row(&g, w, ey),
                row(&grid('│', w, h), w, ey),
                "{c} ({w}x{h})"
            );
        }
        // lines are continuous inside the cell, too
        let g = grid('─', w, h);
        let r: Vec<u32> = column(&g, w, h, 0);
        for x in 1..w {
            assert_eq!(column(&g, w, h, x), r, "─ is straight ({w}x{h})");
        }
    }
}

#[test]
fn double_lines_have_a_gap_and_corners_close() {
    for (w, h) in sizes().filter(|(w, _)| *w >= 6) {
        let g = grid('═', w, h);
        let col = column(&g, w, h, w / 2);
        let runs =
            col.windows(2).filter(|p| p[0] == 0 && p[1] == 16).count() + usize::from(col[0] == 16);
        assert_eq!(runs, 2, "═ is two lines ({w}x{h}): {col:?}");
        // ╔ leaves its top-left corner empty
        assert_eq!(grid('╔', w, h)[0], 0);
    }
}

#[test]
fn braille_dots_follow_their_bits() {
    for (w, h) in sizes() {
        let dot_cells = |bits: u32| grid(char::from_u32(0x2800 + bits).unwrap(), w, h);
        let full = dot_cells(0xff);
        for bit in 0..8u32 {
            let one = dot_cells(1 << bit);
            assert!(one.iter().any(|&n| n > 0), "dot {bit} visible at {w}x{h}");
            for (i, (a, f)) in one.iter().zip(&full).enumerate() {
                assert!(a <= f, "dot {bit} pixel {i} inside the full pattern");
            }
            // each dot stays in its quarter-column, quarter-row region
            let (col, rowi) = if bit < 6 {
                (bit / 3, bit % 3)
            } else {
                (bit - 6, 3)
            };
            for y in 0..h {
                for x in 0..w {
                    if one[(y * w + x) as usize] > 0 {
                        let cx = if x * 2 < w { 0 } else { 1 };
                        let ry = (y * 4 / h).min(3);
                        assert_eq!(cx, col, "dot {bit} column ({w}x{h})");
                        assert!(ry.abs_diff(rowi) <= 1, "dot {bit} row ({w}x{h})");
                    }
                }
            }
        }
        assert!(dot_cells(0).iter().all(|&n| n == 0));
    }
}

#[test]
fn diagonals_and_hearts_have_ink() {
    for (w, h) in sizes() {
        for c in ['╱', '╲', '╳', '♥'] {
            let g = grid(c, w, h);
            assert!(
                g.iter().filter(|&&n| n > 0).count() as u32 >= w.min(h),
                "{c} at {w}x{h}"
            );
        }
        // ╳ is exactly ╱ ∪ ╲
        let (a, b, x) = (grid('╱', w, h), grid('╲', w, h), grid('╳', w, h));
        for i in 0..x.len() {
            assert!(x[i] >= a[i].max(b[i]) && x[i] <= a[i] + b[i]);
        }
    }
}

#[test]
fn the_procedural_set_is_what_the_cache_hands_out() {
    for c in all() {
        assert!(is_procedural(c), "{c:?}");
    }
    assert!(!is_procedural('a') && !is_procedural('◆'));
}
