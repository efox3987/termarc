//! Splitting a frame into z-ordered *bands*: runs of cell commands (drawn by one cell pass)
//! and runs of pixel commands (shapes, points, images), in draw order.
//!
//! A frame with no pixel commands is one cell band, the frame itself: no copying, so the
//! common case costs exactly what it did before pixel graphics existed. Otherwise each cell
//! run becomes a sub-frame holding only those commands; bands after the first are drawn with
//! see-through default backgrounds so the pixels beneath show.

use termarc_render::{DrawCmd, Frame, Layer};

/// A pixel command and the layer it belongs to (for its clip, offset and pixel space).
#[derive(Clone, Copy, Debug)]
pub struct PixelItem<'a> {
    /// The layer.
    pub layer: &'a Layer,
    /// The command (a shape, point batch or image).
    pub cmd: &'a DrawCmd,
}

/// The cells of a cell band.
#[derive(Debug)]
pub enum Cells<'a> {
    /// The whole frame (it has no pixel commands).
    Whole(&'a Frame),
    /// A frame holding just this band's cell commands.
    Part(Frame),
}

impl Cells<'_> {
    /// The frame to rasterise.
    pub fn frame(&self) -> &Frame {
        match self {
            Cells::Whole(f) => f,
            Cells::Part(f) => f,
        }
    }
}

/// One band.
#[derive(Debug)]
pub enum Band<'a> {
    /// Cell commands, drawn by the cell pass.
    Cells(Cells<'a>),
    /// Pixel commands, drawn in order.
    Pixels(Vec<PixelItem<'a>>),
}

/// Split `frame` into bands in draw order (layers by z, equal z in insertion order).
pub fn bands(frame: &Frame) -> Vec<Band<'_>> {
    let any_pixels = frame
        .layers()
        .iter()
        .any(|l| l.cmds.iter().any(DrawCmd::is_pixels));
    if !any_pixels {
        return vec![Band::Cells(Cells::Whole(frame))];
    }
    let mut order: Vec<&Layer> = frame.layers().iter().collect();
    order.sort_by_key(|l| l.z);
    let mut out: Vec<Band<'_>> = Vec::new();
    for layer in order {
        // the sub-frame layer this layer's current cell run goes into, if open
        let mut open = false;
        for cmd in &layer.cmds {
            if cmd.is_pixels() {
                open = false;
                match out.last_mut() {
                    Some(Band::Pixels(items)) => items.push(PixelItem { layer, cmd }),
                    _ => out.push(Band::Pixels(vec![PixelItem { layer, cmd }])),
                }
                continue;
            }
            if !matches!(out.last(), Some(Band::Cells(_))) {
                out.push(Band::Cells(Cells::Part(Frame::new(frame.size()))));
                open = false;
            }
            let Some(Band::Cells(Cells::Part(sub))) = out.last_mut() else {
                unreachable!("a cell band was just ensured");
            };
            if !open {
                sub.add_layer(layer.clone_settings());
                open = true;
            }
            sub.last_layer()
                .expect("a layer was just opened")
                .push(cmd.clone());
        }
    }
    out
}
