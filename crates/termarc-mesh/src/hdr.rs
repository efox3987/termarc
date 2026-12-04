//! Radiance `.hdr` (RGBE) images: the format of most HDRI environment maps.

/// A decoded HDR image: linear RGB per pixel, row-major from the top.
#[derive(Clone, Debug, PartialEq)]
pub struct HdrImage {
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
    /// Pixels.
    pub pixels: Vec<[f32; 3]>,
}

fn rgbe(p: [u8; 4]) -> [f32; 3] {
    if p[3] == 0 {
        return [0.0; 3];
    }
    let f = 2f32.powi(i32::from(p[3]) - 136);
    [
        f32::from(p[0]) * f,
        f32::from(p[1]) * f,
        f32::from(p[2]) * f,
    ]
}

/// Decode a Radiance HDR file (flat or run-length encoded scanlines, `-Y h +X w` layout).
pub fn decode(bytes: &[u8]) -> Result<HdrImage, String> {
    let mut i = 0;
    let mut line = || -> Result<String, String> {
        let start = i;
        while i < bytes.len() && bytes[i] != b'\n' {
            i += 1;
        }
        if i >= bytes.len() {
            return Err("truncated header".into());
        }
        let s = String::from_utf8_lossy(&bytes[start..i]).trim().to_string();
        i += 1;
        Ok(s)
    };
    let magic = line()?;
    if !magic.starts_with("#?") {
        return Err("not a Radiance HDR file".into());
    }
    loop {
        let l = line()?;
        if l.is_empty() {
            break;
        }
        if let Some(f) = l.strip_prefix("FORMAT=")
            && f != "32-bit_rle_rgbe"
        {
            return Err(format!("unsupported format {f}"));
        }
    }
    let res = line()?;
    let parts: Vec<&str> = res.split_whitespace().collect();
    if parts.len() != 4 || parts[0] != "-Y" || parts[2] != "+X" {
        return Err(format!("unsupported layout {res:?}"));
    }
    let h: u32 = parts[1].parse().map_err(|_| "bad height")?;
    let w: u32 = parts[3].parse().map_err(|_| "bad width")?;
    if w == 0 || h == 0 || w > 32768 || h > 32768 {
        return Err("bad size".into());
    }
    let mut data = &bytes[i..];
    let mut pixels = Vec::with_capacity((w * h) as usize);
    let mut scan = vec![[0u8; 4]; w as usize];
    for _ in 0..h {
        let rle = (8..32768).contains(&w)
            && data.len() >= 4
            && data[0] == 2
            && data[1] == 2
            && data[2] & 0x80 == 0;
        if rle {
            if (u32::from(data[2]) << 8 | u32::from(data[3])) != w {
                return Err("scanline width mismatch".into());
            }
            data = &data[4..];
            for c in 0..4 {
                let mut x = 0usize;
                while x < w as usize {
                    let (&n, rest) = data.split_first().ok_or("truncated scanline")?;
                    data = rest;
                    if n > 128 {
                        let run = usize::from(n - 128);
                        let (&v, rest) = data.split_first().ok_or("truncated run")?;
                        data = rest;
                        if x + run > w as usize {
                            return Err("run overflows the scanline".into());
                        }
                        for s in &mut scan[x..x + run] {
                            s[c] = v;
                        }
                        x += run;
                    } else {
                        let run = usize::from(n);
                        if run == 0 || x + run > w as usize || data.len() < run {
                            return Err("bad literal run".into());
                        }
                        for (k, s) in scan[x..x + run].iter_mut().enumerate() {
                            s[c] = data[k];
                        }
                        data = &data[run..];
                        x += run;
                    }
                }
            }
        } else {
            // flat RGBE (old-style RLE isn't supported)
            if data.len() < w as usize * 4 {
                return Err("truncated pixels".into());
            }
            for (x, s) in scan.iter_mut().enumerate() {
                s.copy_from_slice(&data[x * 4..x * 4 + 4]);
            }
            data = &data[w as usize * 4..];
        }
        pixels.extend(scan.iter().map(|p| rgbe(*p)));
    }
    Ok(HdrImage {
        width: w,
        height: h,
        pixels,
    })
}

/// Encode linear RGB as a flat (uncompressed) Radiance HDR file. For tests and tools.
pub fn encode(width: u32, height: u32, pixels: &[[f32; 3]]) -> Vec<u8> {
    let mut out =
        format!("#?RADIANCE\nFORMAT=32-bit_rle_rgbe\n\n-Y {height} +X {width}\n").into_bytes();
    for p in pixels {
        let m = p[0].max(p[1]).max(p[2]);
        if m < 1e-32 {
            out.extend_from_slice(&[0, 0, 0, 0]);
            continue;
        }
        let e = m.log2().floor() as i32 + 1;
        let scale = 256.0 / 2f32.powi(e);
        out.extend_from_slice(&[
            (p[0] * scale).clamp(0.0, 255.0) as u8,
            (p[1] * scale).clamp(0.0, 255.0) as u8,
            (p[2] * scale).clamp(0.0, 255.0) as u8,
            (e + 128) as u8,
        ]);
    }
    out
}
