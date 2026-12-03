//! PNG files for screenshots and golden-image tests.

use std::path::Path;

use termarc_core::{Error, Result};

/// Write tightly packed RGBA8 pixels as a PNG.
pub fn save_png(path: impl AsRef<Path>, width: u32, height: u32, rgba: &[u8]) -> Result<()> {
    let file = std::fs::File::create(path)?;
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), width, height);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc
        .write_header()
        .map_err(|e| Error::backend(format!("png: {e}")))?;
    w.write_image_data(rgba)
        .map_err(|e| Error::backend(format!("png: {e}")))
}

/// Read a PNG as (width, height, RGBA8 pixels).
pub fn load_png(path: impl AsRef<Path>) -> Result<(u32, u32, Vec<u8>)> {
    let file = std::fs::File::open(path)?;
    let mut dec = png::Decoder::new(std::io::BufReader::new(file));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::ALPHA);
    let mut r = dec
        .read_info()
        .map_err(|e| Error::parse(format!("png: {e}")))?;
    let mut buf = vec![0; r.output_buffer_size().unwrap_or(0)];
    let info = r
        .next_frame(&mut buf)
        .map_err(|e| Error::parse(format!("png: {e}")))?;
    buf.truncate(info.buffer_size());
    if info.color_type != png::ColorType::Rgba {
        return Err(Error::parse(format!(
            "png: expected RGBA, got {:?}",
            info.color_type
        )));
    }
    Ok((info.width, info.height, buf))
}
