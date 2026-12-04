//! The cell pass: packing, GPU output against the CPU reference, and row-diff uploads.
#![allow(missing_docs)]

use proptest::prelude::*;
use termarc_core::{Attrs, Color, Glyph, Point, Size};
use termarc_gpu::atlas::{GLYPH_ATLAS, Glyphs};
use termarc_gpu::cells::{
    self, CellGpu, CellPass, DEFAULT_BG, DEFAULT_FG, FLAG_DIM, FLAG_NO_BG, FLAG_REVERSE,
    FLAG_UNDERLINE, FLAG_WIDE_LEFT, FLAG_WIDE_RIGHT, Layout,
};
use termarc_gpu::device::{self, Gpu, Offscreen, TARGET_FORMAT};
use termarc_gpu::font::Fonts;
use termarc_gpu::reference;
use termarc_render::{CellBuffer, Frame};

fn rgb((r, g, b): (u8, u8, u8)) -> u32 {
    (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
}

fn glyphs() -> Glyphs {
    Glyphs::new(Fonts::bundled_only(), 14.0, (8, 18), 2048)
}

fn pack1(g: Glyph) -> CellGpu {
    let mut out = Vec::new();
    cells::pack_row(&[g], &mut glyphs(), &mut out);
    out[0]
}

#[test]
fn packing_resolves_colours_and_flags() {
    let c = pack1(Glyph::new('a'));
    assert_ne!(
        c.glyph & GLYPH_ATLAS,
        0,
        "a visible glyph gets an atlas slot"
    );
    // no background of its own: the default colour, and see-through over pixel graphics
    assert_eq!(
        (c.fg, c.bg, c.flags),
        (rgb(DEFAULT_FG), rgb(DEFAULT_BG), FLAG_NO_BG)
    );
    let c = pack1(
        Glyph::new(' ')
            .fg(Color::rgb(1, 2, 3))
            .bg(Color::rgb(4, 5, 6)),
    );
    assert_eq!((c.glyph, c.fg, c.bg, c.flags), (0, 0x010203, 0x040506, 0));
    let all = Attrs::REVERSE | Attrs::DIM | Attrs::UNDERLINE;
    let c = pack1(Glyph::new('x').attrs(all));
    assert_eq!(
        c.flags,
        FLAG_REVERSE | FLAG_DIM | FLAG_UNDERLINE | FLAG_NO_BG
    );
    // bold beats dim, as on the terminal
    let c = pack1(Glyph::new('x').attrs(Attrs::DIM | Attrs::BOLD));
    assert_eq!(c.flags & FLAG_DIM, 0);
}

#[test]
fn wide_glyphs_share_one_double_width_slot() {
    let mut f = Frame::new(Size::new(4, 1));
    f.layer(0).glyph(Point::new(1, 0), Glyph::new('漢'));
    let buf = CellBuffer::rasterize(&f);
    let mut row = Vec::new();
    cells::pack_row(buf.row(0), &mut glyphs(), &mut row);
    assert_eq!(row[1].flags & FLAG_WIDE_LEFT, FLAG_WIDE_LEFT);
    assert_eq!(row[2].flags & FLAG_WIDE_RIGHT, FLAG_WIDE_RIGHT);
    assert_eq!(
        row[2].glyph, row[1].glyph,
        "the right half draws from the same slot"
    );
    assert_eq!(row[0].flags | row[3].flags, FLAG_NO_BG);
}

#[test]
fn layout_centres_the_grid() {
    let l = Layout::centred(Size::new(10, 5), (8, 16), (100, 100));
    assert_eq!(l.origin, (10, 10));
    let l = Layout::centred(Size::new(20, 10), (8, 16), (100, 100));
    assert_eq!(
        l.origin,
        (0, 0),
        "an oversized grid is pinned to the top-left"
    );
}

#[derive(Clone, Debug)]
struct CellSpec {
    ch: char,
    fg: Option<(u8, u8, u8)>,
    bg: Option<(u8, u8, u8)>,
    attrs: u8,
}

fn cell_spec() -> impl Strategy<Value = CellSpec> {
    (
        prop::sample::select(vec![' ', 'a', '#', '@', '.']),
        prop::option::of(any::<(u8, u8, u8)>()),
        prop::option::of(any::<(u8, u8, u8)>()),
        any::<u8>(),
    )
        .prop_map(|(ch, fg, bg, attrs)| CellSpec { ch, fg, bg, attrs })
}

fn build(w: u16, h: u16, specs: &[CellSpec]) -> CellBuffer {
    let mut f = Frame::new(Size::new(w, h));
    {
        let mut l = f.layer(0);
        for (i, s) in specs
            .iter()
            .enumerate()
            .take(usize::from(w) * usize::from(h))
        {
            let mut g = Glyph::new(s.ch);
            if let Some(c) = s.fg {
                g = g.fg(Color::rgb(c.0, c.1, c.2));
            }
            if let Some(c) = s.bg {
                g = g.bg(Color::rgb(c.0, c.1, c.2));
            }
            let mut a = Attrs::NONE;
            for (bit, attr) in [
                (1, Attrs::BOLD),
                (2, Attrs::DIM),
                (4, Attrs::UNDERLINE),
                (8, Attrs::REVERSE),
            ] {
                if s.attrs & bit != 0 {
                    a |= attr;
                }
            }
            g = g.attrs(a);
            l.glyph(
                Point::new((i % usize::from(w)) as i32, (i / usize::from(w)) as i32),
                g,
            );
        }
    }
    CellBuffer::rasterize(&f)
}

fn pass_for(gpu: &Gpu, px: f32) -> CellPass {
    CellPass::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), px)
}

fn render(gpu: &Gpu, pass: &mut CellPass, buf: &CellBuffer, layout: Layout) -> Vec<u8> {
    let target = Offscreen::new(gpu, layout.target.0, layout.target.1);
    pass.render_to(gpu, buf, layout, &target.view);
    target.read(gpu)
}

fn check(gpu: &Gpu, pass: &mut CellPass, buf: &CellBuffer, layout: Layout) {
    let got = render(gpu, pass, buf, layout);
    let want = reference::render(buf, layout, pass.glyphs());
    let d = reference::compare(&got, &want, 2);
    assert!(
        d.within(0.005),
        "GPU vs reference: {d:?} for {:?} {layout:?}",
        buf.size()
    );
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn gpu_matches_the_reference(
        w in 1u16..24, h in 1u16..12,
        cw in 3u32..18, ch in 5u32..30,
        pad in (0u32..9, 0u32..9),
        specs in prop::collection::vec(cell_spec(), 1..288),
    ) {
        let Some(gpu) = device::shared() else { return Ok(()) };
        let mut pass = pass_for(gpu, ch as f32 * 0.75);
        let buf = build(w, h, &specs);
        let target = (u32::from(w) * cw + pad.0, u32::from(h) * ch + pad.1);
        check(gpu, &mut pass, &buf, Layout::centred(buf.size(), (cw, ch), target));
    }

    #[test]
    fn row_diff_uploads_match_full_uploads(
        frames in prop::collection::vec(
            (prop::collection::vec(cell_spec(), 0..80), 0u16..6),
            1..8,
        ),
    ) {
        let Some(gpu) = device::shared() else { return Ok(()) };
        let mut incremental = pass_for(gpu, 12.0);
        let mut full = pass_for(gpu, 12.0);
        let mut prev: Option<CellBuffer> = None;
        for (specs, shrink) in frames {
            // occasionally change the grid size too
            let (w, h) = (16 - shrink, 5);
            let buf = build(w, h, &specs);
            let layout = Layout::centred(buf.size(), (5, 9), (16 * 5, 5 * 9));
            full.invalidate();
            let a = render(gpu, &mut incremental, &buf, layout);
            let b = render(gpu, &mut full, &buf, layout);
            prop_assert_eq!(&a, &b, "incremental and full uploads differ");
            let stats = incremental.last_upload();
            match &prev {
                Some(p) if p.size() == buf.size() => {
                    let changed = (0..h).filter(|&y| p.row(y) != buf.row(y)).count();
                    prop_assert_eq!(stats.rows, changed, "only changed rows are uploaded");
                    prop_assert!(!stats.full);
                }
                _ => prop_assert!(stats.full, "a new size uploads everything"),
            }
            prev = Some(buf);
        }
    }
}

#[test]
fn an_unchanged_frame_uploads_nothing() {
    let Some(gpu) = device::shared() else { return };
    let mut pass = pass_for(gpu, 12.0);
    let mut f = Frame::new(Size::new(30, 10));
    f.layer(0)
        .text(Point::new(1, 1), "hello", Default::default());
    let buf = CellBuffer::rasterize(&f);
    let layout = Layout::centred(buf.size(), (8, 16), (240, 160));
    render(gpu, &mut pass, &buf, layout);
    assert!(pass.last_upload().full);
    assert_eq!(pass.last_upload().bytes, 30 * 10 * 16);
    render(gpu, &mut pass, &buf, layout);
    assert_eq!(pass.last_upload().rows, 0);
    assert_eq!(pass.last_upload().bytes, 0);
    pass.invalidate();
    render(gpu, &mut pass, &buf, layout);
    assert!(pass.last_upload().full);
}

#[test]
fn a_big_grid_grows_the_buffer_and_still_matches() {
    let Some(gpu) = device::shared() else { return };
    let mut pass = pass_for(gpu, 12.0);
    for (w, h) in [(4, 2), (200, 60), (3, 3)] {
        let specs: Vec<CellSpec> = (0..usize::from(w) * usize::from(h))
            .map(|i| CellSpec {
                ch: 'x',
                fg: Some(((i * 7) as u8, (i * 13) as u8, (i * 29) as u8)),
                bg: Some(((i * 3) as u8, (i * 5) as u8, (i * 11) as u8)),
                attrs: (i % 16) as u8,
            })
            .collect();
        let buf = build(w, h, &specs);
        check(
            gpu,
            &mut pass,
            &buf,
            Layout::centred(buf.size(), (4, 8), (u32::from(w) * 4, u32::from(h) * 8)),
        );
    }
}

#[test]
fn reference_compare_counts_differences() {
    let a = [10, 10, 10, 255, 0, 0, 0, 255];
    let b = [12, 10, 10, 255, 0, 9, 0, 255];
    let d = reference::compare(&a, &b, 2);
    assert_eq!((d.max, d.over, d.pixels), (9, 1, 2));
    assert!(!d.within(0.0));
    assert!(d.within(0.5));
    let _ = device::srgb_to_linear(0.0);
}
