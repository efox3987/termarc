//! The device and offscreen readback: the foundation every GPU test stands on.
#![allow(missing_docs)]

use termarc_gpu::{Offscreen, device};

#[test]
fn clear_colour_reads_back_exactly() {
    let Some(gpu) = device::shared() else { return };
    for (w, h) in [(1, 1), (7, 3), (64, 64), (100, 37)] {
        let target = Offscreen::new(gpu, w, h);
        for colour in [
            [0, 0, 0, 255],
            [255, 255, 255, 255],
            [12, 200, 77, 255],
            [128, 64, 32, 255],
        ] {
            target.clear(gpu, colour);
            let px = target.read(gpu);
            assert_eq!(px.len(), (w * h * 4) as usize, "rows unpadded for {w}x{h}");
            for (i, p) in px.chunks(4).enumerate() {
                for c in 0..3 {
                    let d = (i32::from(p[c]) - i32::from(colour[c])).abs();
                    assert!(d <= 1, "{w}x{h} pixel {i}: {p:?} vs {colour:?}");
                }
            }
        }
    }
}

#[test]
fn adapter_is_described() {
    let Some(gpu) = device::shared() else { return };
    assert!(!gpu.describe().is_empty());
}

#[test]
fn srgb_transfer_endpoints() {
    assert_eq!(device::srgb_to_linear(0.0), 0.0);
    assert!((device::srgb_to_linear(1.0) - 1.0).abs() < 1e-6);
    assert!((device::srgb_to_linear(0.5) - 0.214).abs() < 1e-3);
}
