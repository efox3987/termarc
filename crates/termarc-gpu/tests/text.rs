//! Text: fonts, the glyph atlases and cache, and text rendered on the GPU.
#![allow(missing_docs)]

use std::path::PathBuf;

use proptest::prelude::*;
use termarc_core::{Attrs, Color, Glyph, Point, Size};
use termarc_gpu::atlas::{Atlas, GLYPH_ATLAS, GLYPH_COLOUR, GlyphKey, Glyphs, slot};
use termarc_gpu::cells::{CellPass, Layout};
use termarc_gpu::device::{self, Offscreen, TARGET_FORMAT};
use termarc_gpu::font::{FaceStyle, Fonts, Raster, cell_metrics};
use termarc_gpu::image_io::{load_png, save_png};
use termarc_gpu::reference;
use termarc_render::{CellBuffer, Frame, Style};

fn raster(w: u32, h: u32, seed: u8) -> Raster {
    Raster {
        w,
        h,
        colour: false,
        data: (0..w * h)
            .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed) | 1)
            .collect(),
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn atlas_slots_never_overlap_and_survive_growth(
        sizes in prop::collection::vec((1u32..40, 1u32..60), 1..120),
    ) {
        let mut atlas = Atlas::new(64, 1);
        let mut placed: Vec<(u32, u32, Raster)> = Vec::new();
        for (i, (w, h)) in sizes.into_iter().enumerate() {
            let r = raster(w, h, i as u8);
            let pos = loop {
                if let Some(p) = atlas.insert(&r) {
                    break Some(p);
                }
                if !atlas.grow(1024) {
                    break None;
                }
            };
            let Some((x, y)) = pos else { continue };
            prop_assert!(x + w <= atlas.size() && y + h <= atlas.size());
            for (ox, oy, o) in &placed {
                let apart = x + w <= *ox || *ox + o.w <= x || y + h <= *oy || *oy + o.h <= y;
                prop_assert!(apart, "slots overlap");
            }
            placed.push((x, y, r));
        }
        // every slot still holds its pixels, whatever growth happened since
        for (x, y, r) in &placed {
            for j in 0..r.h {
                for i in 0..r.w {
                    prop_assert_eq!(atlas.pixel(x + i, y + j)[0], r.data[(j * r.w + i) as usize]);
                }
            }
        }
    }

    #[test]
    fn the_cache_stays_bounded_and_correct_across_flushes(
        chars in prop::collection::vec(0x21u32..0x7f, 1..300),
    ) {
        let mut g = Glyphs::new(Fonts::bundled_only(), 14.0, (9, 18), 64);
        let mut fresh = Fonts::bundled_only();
        let mut live = Vec::new();
        for c in chars {
            let key = GlyphKey { ch: char::from_u32(c).unwrap(), style: FaceStyle::default(), wide: false };
            let code = g.code(key);
            if g.take_flushed() {
                live.clear(); // earlier codes are stale now
            }
            live.push((key, code));
            prop_assert!(g.mask.size() <= 64, "the atlas respects its limit");
            prop_assert!(g.len() <= 64 * 64 / (9 * 18));
        }
        for (key, code) in live {
            let want = fresh.rasterize(key.ch, key.style, 14.0, 9, 18);
            if code == 0 {
                prop_assert!(want.data.iter().all(|&b| b == 0), "only blank glyphs get code 0");
                continue;
            }
            let (x, y) = slot(code);
            for j in 0..18 {
                for i in 0..9 {
                    prop_assert_eq!(g.mask.pixel(x + i, y + j)[0], want.data[(j * 9 + i) as usize]);
                }
            }
        }
    }
}

#[test]
fn metrics_scale_with_the_font_size() {
    let a = cell_metrics(10.0);
    let b = cell_metrics(20.0);
    assert!(b.width >= a.width * 2 - 1 && b.width <= a.width * 2 + 1);
    assert!(b.height >= a.height * 2 - 1 && b.height <= a.height * 2 + 1);
    let m = cell_metrics(16.0);
    assert!(m.baseline > 0.0 && m.baseline < m.height as f32);
    assert!(m.height > m.width, "cells are taller than wide");
}

#[test]
fn glyphs_have_ink_and_styles_differ() {
    let mut f = Fonts::bundled_only();
    let m = cell_metrics(18.0);
    let regular = f.rasterize('a', FaceStyle::default(), 18.0, m.width, m.height);
    let bold = f.rasterize(
        'a',
        FaceStyle {
            bold: true,
            italic: false,
        },
        18.0,
        m.width,
        m.height,
    );
    let italic = f.rasterize(
        'a',
        FaceStyle {
            bold: false,
            italic: true,
        },
        18.0,
        m.width,
        m.height,
    );
    let ink = |r: &Raster| r.data.iter().map(|&b| u32::from(b)).sum::<u32>();
    assert!(ink(&regular) > 0);
    assert!(ink(&bold) > ink(&regular), "bold has more ink");
    assert_ne!(italic.data, regular.data);
    // descenders stay inside the cell box
    let g = f.rasterize('g', FaceStyle::default(), 18.0, m.width, m.height);
    let bottom_row = &g.data[((m.height - 1) * m.width) as usize..];
    assert!(
        bottom_row.iter().all(|&b| b < 128),
        "descender clipped at the very bottom"
    );
    let lower = (m.baseline as u32 + 1..m.height)
        .any(|y| (0..m.width).any(|x| g.data[(y * m.width + x) as usize] > 0));
    assert!(lower, "'g' has a descender below the baseline");
}

/// Characters G3 draws procedurally (box drawing, blocks, Braille, and the few geometric
/// shapes the games use that JetBrains Mono lacks).
fn procedural(c: char) -> bool {
    matches!(c as u32, 0x2500..=0x259f | 0x2800..=0x28ff) || c == '♥'
}

#[test]
fn every_character_the_games_use_is_in_the_bundled_font() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut chars = std::collections::BTreeSet::new();
    for dir in [
        "games/delve/src",
        "games/cavefall/src",
        "crates/termarc-render/src/ui",
        "crates/termarc-particles/src",
    ] {
        let mut stack = vec![root.join(dir)];
        while let Some(d) = stack.pop() {
            let Ok(entries) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in entries.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                } else if p.extension().is_some_and(|x| x == "rs") {
                    chars.extend(std::fs::read_to_string(&p).unwrap().chars());
                }
            }
        }
    }
    let mut fonts = Fonts::bundled_only();
    let missing: String = chars
        .into_iter()
        .filter(|&c| !c.is_control() && !procedural(c))
        .filter(|&c| unicode_width(c) == 1)
        .filter(|&c| !fonts.has(c))
        .collect();
    assert!(missing.is_empty(), "no bundled glyph for {missing:?}");
}

fn unicode_width(c: char) -> usize {
    // CJK in test strings needs a system fallback font, checked separately
    if (c as u32) >= 0x1100
        && termarc_render::CellBuffer::rasterize(&{
            let mut f = Frame::new(Size::new(2, 1));
            f.layer(0).glyph(Point::new(0, 0), Glyph::new(c));
            f
        })
        .row(0)[1]
            .ch
            == termarc_render::CONTINUATION
    {
        2
    } else {
        1
    }
}

#[test]
fn missing_characters_get_the_missing_glyph_box() {
    let mut f = Fonts::bundled_only();
    assert!(!f.has('\u{e000}'), "a private-use character");
    let r = f.rasterize('\u{e000}', FaceStyle::default(), 16.0, 10, 20);
    assert!(
        r.data.iter().any(|&b| b > 0),
        "drawn as a visible box, not nothing"
    );
}

#[test]
fn system_fallbacks_cover_cjk_and_emoji_when_installed() {
    let mut f = Fonts::new();
    if f.has('漢') {
        let r = f.rasterize('漢', FaceStyle::default(), 16.0, 20, 20);
        let half =
            |lo: u32, hi: u32| (0..20).any(|y| (lo..hi).any(|x| r.data[(y * 20 + x) as usize] > 0));
        assert!(half(0, 10) && half(10, 20), "a wide glyph inks both cells");
    } else {
        eprintln!("no CJK font installed; fallback check skipped");
    }
    if f.has('🔥') {
        let r = f.rasterize('🔥', FaceStyle::default(), 16.0, 20, 20);
        assert!(r.colour, "emoji come out in colour");
        assert!(r.data.chunks(4).any(|p| p[3] > 0));
    } else {
        eprintln!("no emoji font installed; colour check skipped");
    }
}

fn specimen() -> CellBuffer {
    let mut f = Frame::new(Size::new(40, 6));
    {
        let mut l = f.layer(0);
        l.text(
            Point::new(1, 0),
            "termarc GPU text 0123456789",
            Style::default(),
        );
        l.text(
            Point::new(1, 1),
            "Bold weight: ABC xyz",
            Style::DEFAULT.with(Attrs::BOLD),
        );
        l.text(
            Point::new(1, 2),
            "Italic style: ABC xyz",
            Style::DEFAULT.with(Attrs::ITALIC),
        );
        l.text(
            Point::new(1, 3),
            "underlined and dim",
            Style::DEFAULT.with(Attrs::UNDERLINE | Attrs::DIM),
        );
        l.text(
            Point::new(1, 4),
            " reverse ",
            Style::fg(Color::rgb(240, 200, 80)).with(Attrs::REVERSE),
        );
        l.text(
            Point::new(12, 4),
            "{}[]()<>=+-*/@#$%&",
            Style::fg(Color::rgb(120, 200, 255)),
        );
        l.text(
            Point::new(1, 5),
            "°²×éπ←↑→↓≈♥◆◇▲▶",
            Style::fg(Color::rgb(255, 120, 120)),
        );
    }
    CellBuffer::rasterize(&f)
}

#[test]
fn text_specimen_matches_reference_and_golden() {
    let Some(gpu) = device::shared() else { return };
    let mut pass = CellPass::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), 16.0);
    let buf = specimen();
    let m = cell_metrics(16.0);
    let cell = (m.width, m.height);
    let (w, h) = (40 * cell.0, 6 * cell.1);
    let target = Offscreen::new(gpu, w, h);
    let layout = Layout::centred(buf.size(), cell, (w, h));
    pass.render_to(gpu, &buf, layout, &target.view);
    let got = target.read(gpu);
    let want = reference::render(&buf, layout, pass.glyphs());
    let d = reference::compare(&got, &want, 2);
    assert!(d.within(0.005), "GPU vs reference: {d:?}");

    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/golden/text.png");
    if std::env::var_os("UPDATE_GOLDEN").is_some() || !path.exists() {
        save_png(&path, w, h, &got).unwrap();
        eprintln!("wrote {}", path.display());
        return;
    }
    let (gw, gh, golden) = load_png(&path).unwrap();
    assert_eq!(
        (gw, gh),
        (w, h),
        "golden size (regenerate with UPDATE_GOLDEN=1)"
    );
    let d = reference::compare(&got, &golden, 2);
    assert!(
        d.within(0.005),
        "differs from tests/golden/text.png: {d:?} (UPDATE_GOLDEN=1 to accept)"
    );
}

#[test]
fn a_full_atlas_flushes_and_the_frame_still_matches() {
    let Some(gpu) = device::shared() else { return };
    let mut pass = CellPass::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), 12.0);
    let m = cell_metrics(12.0);
    let cell = (m.width, m.height);
    let style = |bold: bool| FaceStyle {
        bold,
        italic: false,
    };
    let frame = |bold: bool| {
        let mut f = Frame::new(Size::new(16, 6));
        for (i, c) in (0x21u32..0x7f).enumerate() {
            let mut g = Glyph::new(char::from_u32(c).unwrap());
            if bold {
                g = g.attrs(Attrs::BOLD);
            }
            f.layer(0)
                .glyph(Point::new((i % 16) as i32, (i / 16) as i32), g);
        }
        CellBuffer::rasterize(&f)
    };
    // the smallest atlas that holds one frame's glyphs but not both frames'
    let fits = |limit: u32, sets: &[bool]| {
        let mut g = Glyphs::new(Fonts::bundled_only(), 12.0, cell, limit);
        g.take_flushed();
        for &bold in sets {
            for c in 0x21u32..0x7f {
                g.code(GlyphKey {
                    ch: char::from_u32(c).unwrap(),
                    style: style(bold),
                    wide: false,
                });
            }
        }
        !g.take_flushed()
    };
    let limit = (5..13)
        .map(|p| 1u32 << p)
        .find(|&l| fits(l, &[false]))
        .unwrap();
    assert!(
        !fits(limit, &[false, true]),
        "the two frames overflow {limit}"
    );
    pass.glyphs().set_atlas_limit(limit);
    let before = pass.glyphs().flushes();
    let (regular, bold) = (frame(false), frame(true));
    let layout = Layout::centred(regular.size(), cell, (16 * cell.0, 6 * cell.1));
    for buf in [&regular, &bold, &regular] {
        let target = Offscreen::new(gpu, layout.target.0, layout.target.1);
        pass.render_to(gpu, buf, layout, &target.view);
        let got = target.read(gpu);
        let want = reference::render(buf, layout, pass.glyphs());
        let d = reference::compare(&got, &want, 2);
        assert!(d.within(0.005), "after a flush: {d:?}");
        assert!(pass.last_upload().full || pass.glyphs().flushes() == before + 1);
    }
    assert!(
        pass.glyphs().flushes() >= before + 2,
        "the small atlas really did flush"
    );
}

#[test]
fn colour_glyphs_render_from_the_colour_atlas() {
    let Some(gpu) = device::shared() else { return };
    let mut pass = CellPass::new(gpu, TARGET_FORMAT, Fonts::new(), 16.0);
    if !pass.glyphs().fonts.has('🔥') {
        eprintln!("no emoji font installed; skipped");
        return;
    }
    let mut f = Frame::new(Size::new(4, 1));
    f.layer(0).glyph(Point::new(1, 0), Glyph::new('🔥'));
    let buf = CellBuffer::rasterize(&f);
    let m = cell_metrics(16.0);
    let layout = Layout::centred(buf.size(), (m.width, m.height), (4 * m.width, m.height));
    let target = Offscreen::new(gpu, layout.target.0, layout.target.1);
    pass.render_to(gpu, &buf, layout, &target.view);
    let got = target.read(gpu);
    let want = reference::render(&buf, layout, pass.glyphs());
    let d = reference::compare(&got, &want, 2);
    assert!(d.within(0.005), "{d:?}");
    let code = {
        let mut row = Vec::new();
        termarc_gpu::cells::pack_row(buf.row(0), pass.glyphs(), &mut row);
        row[1].glyph
    };
    assert_ne!(code & GLYPH_ATLAS, 0);
    assert_ne!(code & GLYPH_COLOUR, 0);
    assert!(
        got.chunks(4).any(|p| p[0] > 150 && p[2] < 100),
        "something fire-coloured was drawn"
    );
}
