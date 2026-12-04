//! Every texture is generated here from seeded hash noise: no image files, nothing borrowed.
//! Alpha on surfaces marks glow (255 = lit by lights, lower = emissive); on sprites it cuts
//! out (below 128 is transparent).

use termarc::render::raycast::{TEX, Texture};

/// Raw rock.
pub const ROCK: u8 = 0;
/// Station panels.
pub const PANEL: u8 = 1;
/// Grating wall.
pub const GRATE: u8 = 2;
/// Pipes.
pub const PIPES: u8 = 3;
/// Hazard stripes.
pub const HAZARD: u8 = 4;
/// Cracked rock.
pub const CRACKED: u8 = 5;
/// Floor plates.
pub const FLOOR: u8 = 6;
/// Grated floor.
pub const FLOOR_GRATE: u8 = 7;
/// Ceiling.
pub const CEILING: u8 = 8;
/// A plain door.
pub const DOOR: u8 = 9;
/// Keycard doors: red, blue, yellow.
pub const DOOR_KEY: [u8; 3] = [10, 11, 12];
/// The exit pad (glowing).
pub const EXIT: u8 = 13;
/// A ceiling lamp (glowing).
pub const LAMP: u8 = 14;
/// Riser of a raised floor.
pub const STEP_SIDE: u8 = 15;
/// The first sprite texture (sprites are appended after the surfaces).
pub const FIRST_SPRITE: u8 = 16;

/// A 32-bit integer hash.
pub fn hash(x: u32, y: u32, seed: u32) -> u32 {
    let mut h =
        x.wrapping_mul(0x8da6_b343) ^ y.wrapping_mul(0xd816_3841) ^ seed.wrapping_mul(0xcb1a_b31f);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    h
}

/// Value noise in 0..1 at (x, y) with cells `scale` texels wide, tiling every `TEX` texels.
pub fn noise(x: u32, y: u32, scale: u32, seed: u32) -> f32 {
    let n = TEX / scale;
    let (cx, cy) = (x / scale, y / scale);
    let (fx, fy) = (
        (x % scale) as f32 / scale as f32,
        (y % scale) as f32 / scale as f32,
    );
    let v = |i: u32, j: u32| (hash(i % n, j % n, seed) & 0xffff) as f32 / 65535.0;
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let (sx, sy) = (s(fx), s(fy));
    let top = v(cx, cy) + (v(cx + 1, cy) - v(cx, cy)) * sx;
    let bot = v(cx, cy + 1) + (v(cx + 1, cy + 1) - v(cx, cy + 1)) * sx;
    top + (bot - top) * sy
}

fn fbm(x: u32, y: u32, seed: u32) -> f32 {
    0.5 * noise(x, y, 16, seed) + 0.3 * noise(x, y, 8, seed + 1) + 0.2 * noise(x, y, 4, seed + 2)
}

fn shade(c: [u8; 3], k: f32) -> [u8; 4] {
    let f = |v: u8| (f32::from(v) * k).round().clamp(0.0, 255.0) as u8;
    [f(c[0]), f(c[1]), f(c[2]), 255]
}

fn rock(seed: u32, base: [u8; 3]) -> Texture {
    Texture::from_fn(|x, y| {
        let n = fbm(x, y, seed);
        // dark veins where the noise crosses a band
        let vein = (noise(x, y, 32, seed + 9) - 0.5).abs() < 0.03;
        shade(base, if vein { 0.45 } else { 0.6 + 0.7 * n })
    })
}

fn panel() -> Texture {
    Texture::from_fn(|x, y| {
        let (px, py) = (x % 32, y % 32);
        let seam = px == 0 || py == 0;
        let bevel = px == 1 || py == 1;
        let rivet = (px == 4 || px == 27) && (py == 4 || py == 27);
        let grime = fbm(x, y, 21);
        let k = if seam {
            0.35
        } else if rivet {
            1.35
        } else if bevel {
            1.2
        } else {
            0.75 + 0.35 * grime
        };
        shade([118, 126, 138], k)
    })
}

fn grate(base: [u8; 3]) -> Texture {
    Texture::from_fn(|x, y| {
        let bar = x % 8 < 2 || y % 8 < 2;
        let k = if bar {
            1.0 + 0.2 * noise(x, y, 8, 5)
        } else {
            0.22
        };
        shade(base, k)
    })
}

fn pipes() -> Texture {
    Texture::from_fn(|x, _| {
        // three pipes across the wall, each shaded like a cylinder
        let lane = x % 22;
        let r = 9.0;
        let d = (lane as f32 - 10.5).abs();
        if d < r {
            let k = (1.0 - (d / r) * (d / r)).sqrt();
            shade([150, 110, 80], 0.45 + 0.8 * k)
        } else {
            shade([60, 60, 66], 0.8)
        }
    })
}

fn hazard() -> Texture {
    Texture::from_fn(|x, y| {
        let band = ((x + y) / 8) % 2 == 0;
        let wear = noise(x, y, 4, 33);
        if band {
            shade([230, 180, 30], 0.75 + 0.3 * wear)
        } else {
            shade([30, 30, 34], 0.8 + 0.3 * wear)
        }
    })
}

fn cracked() -> Texture {
    Texture::from_fn(|x, y| {
        let n = fbm(x, y, 41);
        let crack =
            (noise(x, y, 16, 77) - 0.5).abs() < 0.035 || (noise(x, y, 8, 78) - 0.5).abs() < 0.02;
        if crack {
            // a faint glow inside the cracks: something lives behind this rock
            [255, 120, 40, 150]
        } else {
            shade([125, 100, 80], 0.6 + 0.6 * n)
        }
    })
}

fn floor_plates() -> Texture {
    Texture::from_fn(|x, y| {
        let seam = x % 32 == 0 || y % 32 == 0;
        let tread = (x % 8 == 3 || x % 8 == 4) && (y % 32) > 4 && (y % 32) < 28 && (x / 8) % 2 == 0;
        let k = if seam {
            0.4
        } else if tread {
            1.15
        } else {
            0.7 + 0.3 * fbm(x, y, 51)
        };
        shade([92, 94, 100], k)
    })
}

fn ceiling() -> Texture {
    Texture::from_fn(|x, y| {
        let beam = y % 32 < 4;
        let k = if beam {
            1.1
        } else {
            0.55 + 0.25 * fbm(x, y, 61)
        };
        shade([70, 72, 80], k)
    })
}

fn door(stripe: [u8; 3]) -> Texture {
    Texture::from_fn(|x, y| {
        let frame = !(4..TEX - 4).contains(&x);
        let band = (28..36).contains(&y);
        let chevron = band && ((x + y) / 4) % 2 == 0;
        if frame {
            shade([70, 70, 78], 1.0)
        } else if band {
            if chevron {
                [stripe[0], stripe[1], stripe[2], 170]
            } else {
                shade([40, 40, 44], 1.0)
            }
        } else {
            shade([120, 118, 112], 0.75 + 0.3 * noise(x, y, 8, 71))
        }
    })
}

fn exit_pad() -> Texture {
    Texture::from_fn(|x, y| {
        let (dx, dy) = (x as f32 - 31.5, y as f32 - 31.5);
        let ring = (((dx * dx + dy * dy).sqrt() / 6.0) as u32).is_multiple_of(2);
        if ring {
            [70, 255, 150, 40]
        } else {
            shade([30, 70, 50], 1.0)
        }
    })
}

fn lamp() -> Texture {
    Texture::from_fn(|x, y| {
        let inside = (12..52).contains(&x) && (12..52).contains(&y);
        if inside {
            [255, 236, 200, 0]
        } else {
            shade([70, 72, 80], 0.9)
        }
    })
}

/// All surface textures, in id order (sprites are appended by the game).
pub fn surfaces() -> Vec<Texture> {
    vec![
        rock(11, [120, 98, 82]),
        panel(),
        grate([140, 140, 150]),
        pipes(),
        hazard(),
        cracked(),
        floor_plates(),
        grate([96, 96, 104]),
        ceiling(),
        door([200, 200, 200]),
        door([255, 60, 50]),
        door([60, 120, 255]),
        door([255, 220, 40]),
        exit_pad(),
        lamp(),
        rock(13, [96, 90, 86]),
    ]
}
