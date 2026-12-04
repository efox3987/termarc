//! Steady-state presents allocate (almost) nothing: buffers, pipelines and plans are reused.
#![allow(missing_docs)]

use std::alloc::{GlobalAlloc, Layout as AllocLayout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

use termarc_core::{Color, Point, Size, Vec2};
use termarc_gpu::cells::Layout;
use termarc_gpu::device::{self, Offscreen, TARGET_FORMAT};
use termarc_gpu::font::{Fonts, cell_metrics};
use termarc_gpu::renderer::FrameRenderer;
use termarc_render::{Frame, PixelSpace, Shape, Style};

// (a test binary of its own, so the counting allocator sees only this test)

struct Counting;
static ALLOCS: AtomicUsize = AtomicUsize::new(0);

unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, l: AllocLayout) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: forwarding to the system allocator with the caller's layout
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: AllocLayout) {
        // SAFETY: `p` came from `alloc` above with this layout
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: AllocLayout, n: usize) -> *mut u8 {
        ALLOCS.fetch_add(1, Ordering::Relaxed);
        // SAFETY: as above
        unsafe { System.realloc(p, l, n) }
    }
}

#[global_allocator]
static A: Counting = Counting;

fn frame(i: usize, pixels: bool, size: Size) -> Frame {
    let mut f = Frame::new(size);
    for y in 0..i32::from(size.h) {
        let pad = "-".repeat(usize::from(size.w).saturating_sub(24));
        f.layer(0).text(
            Point::new(0, y),
            format!("row {y:02} frame {i:06} {pad}"),
            Style::fg(Color::rgb(200, 200, 200)),
        );
    }
    if pixels {
        f.layer(1).pixel_space(PixelSpace::braille_dots()).shape(
            Shape::Disc {
                center: Vec2::new(40.0 + (i % 10) as f32, 40.0),
                radius: 8.0,
            },
            Color::rgb(255, 120, 40),
        );
        f.layer(2)
            .text(Point::new(2, 2), "HUD", Style::fg(Color::WHITE));
    }
    f
}

/// Allocations per present, after warming up, for 30 different frames.
fn per_present(gpu: &'static device::Gpu, size: Size, pixels: bool) -> usize {
    let m = cell_metrics(12.0);
    let target = (u32::from(size.w) * m.width, u32::from(size.h) * m.height);
    let layout = Layout::centred(size, (m.width, m.height), target);
    let t = Offscreen::new(gpu, target.0, target.1);
    let mut r = FrameRenderer::new(gpu, TARGET_FORMAT, Fonts::bundled_only(), 12.0);
    let frames: Vec<Frame> = (0..40).map(|i| frame(i, pixels, size)).collect();
    for f in &frames[..10] {
        r.render_to(gpu, f, layout, &t.view);
    }
    let _ = gpu.device.poll(wgpu::PollType::wait_indefinitely());
    let before = ALLOCS.load(Ordering::Relaxed);
    for f in &frames[10..] {
        r.render_to(gpu, f, layout, &t.view);
    }
    (ALLOCS.load(Ordering::Relaxed) - before) / 30
}

/// wgpu's own allocations for an empty pass and a submit (the floor we can't go under).
fn wgpu_floor(gpu: &'static device::Gpu) -> usize {
    let t = Offscreen::new(gpu, 64, 64);
    let before = ALLOCS.load(Ordering::Relaxed);
    for _ in 0..30 {
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        {
            let _pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: None,
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }
        gpu.queue.submit([enc.finish()]);
    }
    (ALLOCS.load(Ordering::Relaxed) - before) / 30
}

#[test]
fn presents_allocate_a_fixed_small_amount() {
    let Some(gpu) = device::shared() else { return };
    let floor = wgpu_floor(gpu);
    let small = per_present(gpu, Size::new(80, 24), false);
    let big = per_present(gpu, Size::new(200, 60), false);
    let pixels = per_present(gpu, Size::new(80, 24), true);
    eprintln!("wgpu floor {floor}; cells 80x24 {small}, 200x60 {big}; with pixel bands {pixels}");
    // independent of the grid: no allocation per cell or per row
    assert!(big.abs_diff(small) <= 2, "80x24: {small}, 200x60: {big}");
    // a fixed handful above what wgpu needs for any submit (debug builds of wgpu validate
    // every buffer write and allocate more for it)
    let (cells_budget, pixels_budget) = if cfg!(debug_assertions) {
        (60, 150)
    } else {
        (30, 100)
    };
    assert!(
        small <= floor + cells_budget,
        "{small} allocations per cell-only present (wgpu alone: {floor})"
    );
    assert!(
        pixels <= floor + pixels_budget,
        "{pixels} allocations per present with pixel bands (wgpu alone: {floor})"
    );
}
