//! Post-processing of a scene's HDR colour: bloom (a bright pass and a chain of 2×2 box
//! downsamples, read back bilinearly and averaged), exposure, filmic tone mapping (Narkowicz's
//! ACES fit), saturation and a tint. The GPU's compute and composite passes do the same
//! arithmetic.

use crate::Post;

/// Bloom levels at most.
pub const BLOOM_LEVELS: usize = 5;

/// One bloom level.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Level {
    /// Width.
    pub width: u32,
    /// Height.
    pub height: u32,
    /// Linear RGB.
    pub data: Vec<[f32; 3]>,
}

/// The sizes of the bloom chain for a `w` × `h` image: halving until a side would drop below 2.
pub fn level_sizes(w: u32, h: u32) -> Vec<(u32, u32)> {
    let mut out = Vec::new();
    let (mut cw, mut ch) = (w, h);
    while out.len() < BLOOM_LEVELS && cw >= 4 && ch >= 4 {
        cw /= 2;
        ch /= 2;
        out.push((cw, ch));
    }
    out
}

/// The bloom chain of `hdr` (`w` × `h`) for `post`.
pub fn bloom_chain(hdr: &[[f32; 3]], w: u32, h: u32, post: &Post) -> Vec<Level> {
    let sizes = level_sizes(w, h);
    let mut out: Vec<Level> = Vec::with_capacity(sizes.len());
    for (k, &(lw, lh)) in sizes.iter().enumerate() {
        let mut data = Vec::with_capacity((lw * lh) as usize);
        for y in 0..lh {
            for x in 0..lw {
                let mut acc = [0.0f32; 3];
                for (dx, dy) in [(0u32, 0u32), (1, 0), (0, 1), (1, 1)] {
                    let p = if k == 0 {
                        let sx = (x * 2 + dx).min(w - 1);
                        let sy = (y * 2 + dy).min(h - 1);
                        let c = hdr[(sy * w + sx) as usize];
                        c.map(|v| (v * post.exposure - post.bloom_threshold).max(0.0))
                    } else {
                        let prev = &out[k - 1];
                        let sx = (x * 2 + dx).min(prev.width - 1);
                        let sy = (y * 2 + dy).min(prev.height - 1);
                        prev.data[(sy * prev.width + sx) as usize]
                    };
                    for c in 0..3 {
                        acc[c] += p[c];
                    }
                }
                data.push(acc.map(|v| v * 0.25));
            }
        }
        out.push(Level {
            width: lw,
            height: lh,
            data,
        });
    }
    out
}

/// The bloom at output pixel (`x`, `y`) of a `w` × `h` image: the levels sampled bilinearly
/// at the pixel centre (edges clamped) and averaged.
pub fn bloom_at(levels: &[Level], x: u32, y: u32, w: u32, h: u32) -> [f32; 3] {
    if levels.is_empty() {
        return [0.0; 3];
    }
    let mut acc = [0.0f32; 3];
    for l in levels {
        let u = (x as f32 + 0.5) * l.width as f32 / w as f32 - 0.5;
        let v = (y as f32 + 0.5) * l.height as f32 / h as f32 - 0.5;
        let (x0, y0) = (u.floor(), v.floor());
        let (fx, fy) = (u - x0, v - y0);
        let (x0, y0) = (x0 as i32, y0 as i32);
        let at = |x: i32, y: i32| {
            let x = x.clamp(0, l.width as i32 - 1) as u32;
            let y = y.clamp(0, l.height as i32 - 1) as u32;
            l.data[(y * l.width + x) as usize]
        };
        let (a, b, c, d) = (
            at(x0, y0),
            at(x0 + 1, y0),
            at(x0, y0 + 1),
            at(x0 + 1, y0 + 1),
        );
        for i in 0..3 {
            let top = a[i] + (b[i] - a[i]) * fx;
            let bot = c[i] + (d[i] - c[i]) * fx;
            acc[i] += top + (bot - top) * fy;
        }
    }
    let k = 1.0 / levels.len() as f32;
    acc.map(|v| v * k)
}

/// Narkowicz's ACES filmic curve.
pub fn aces(x: f32) -> f32 {
    ((x * (2.51 * x + 0.03)) / (x * (2.43 * x + 0.59) + 0.14)).clamp(0.0, 1.0)
}

/// Exposure, bloom, tone mapping, saturation and tint: HDR in, display-ready linear out.
pub fn finish(c: [f32; 3], bloom: [f32; 3], post: &Post, tint: [f32; 3]) -> [f32; 3] {
    let mut v: [f32; 3] = std::array::from_fn(|i| c[i] * post.exposure + bloom[i] * post.bloom);
    v = if post.tonemap {
        v.map(aces)
    } else {
        v.map(|x| x.clamp(0.0, 1.0))
    };
    if post.saturation != 1.0 {
        let luma = 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2];
        v = v.map(|x| luma + (x - luma) * post.saturation);
    }
    std::array::from_fn(|i| (v[i] * tint[i]).clamp(0.0, 1.0))
}

/// Whether `post` changes anything.
pub fn is_identity(post: &Post) -> bool {
    *post == Post::default()
}
