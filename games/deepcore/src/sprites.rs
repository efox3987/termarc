//! Sprite textures, painted in code with signed-distance shapes (discs, ellipses, capsules)
//! and simple top-left lighting. Each creature has two walk frames, an attack frame and a
//! corpse. Alpha below 128 is transparent.

use termarc::render::raycast::{TEX, Texture};

use crate::textures::{FIRST_SPRITE, hash};

/// Sprite texture ids, in the order [`all`] produces them.
pub mod id {
    use super::FIRST_SPRITE as F;
    /// Crawler: walk A, walk B, attack, dead.
    pub const CRAWLER: [u8; 4] = [F, F + 1, F + 2, F + 3];
    /// Spitter frames.
    pub const SPITTER: [u8; 4] = [F + 4, F + 5, F + 6, F + 7];
    /// Brute frames.
    pub const BRUTE: [u8; 4] = [F + 8, F + 9, F + 10, F + 11];
    /// The Warden's frames.
    pub const WARDEN: [u8; 4] = [F + 12, F + 13, F + 14, F + 15];
    /// A glob of acid.
    pub const ACID: u8 = F + 16;
    /// An arc bolt.
    pub const ARC: u8 = F + 17;
    /// A seismic charge in flight.
    pub const CHARGE: u8 = F + 18;
    /// A blast.
    pub const BLAST: u8 = F + 19;
    /// Pickups: health, armour, rivets, shells, cells, charges.
    pub const HEALTH: u8 = F + 20;
    /// Armour.
    pub const ARMOUR: u8 = F + 21;
    /// Rivets.
    pub const RIVETS: u8 = F + 22;
    /// Shells.
    pub const SHELLS: u8 = F + 23;
    /// Cells.
    pub const CELLS: u8 = F + 24;
    /// Charges.
    pub const CHARGES: u8 = F + 25;
    /// Weapons on the floor: scattergun, arc cutter, launcher.
    pub const SCATTERGUN: u8 = F + 26;
    /// The arc cutter.
    pub const ARC_CUTTER: u8 = F + 27;
    /// The launcher.
    pub const LAUNCHER: u8 = F + 28;
    /// Keycards: red, blue, yellow.
    pub const KEYCARD: [u8; 3] = [F + 29, F + 30, F + 31];
}

/// A painting surface: straight RGBA in 0..1, painted back to front.
struct Canvas {
    px: Vec<[f32; 4]>,
}

/// A colour (0..255 RGB).
type Rgb = [u8; 3];

impl Canvas {
    fn new() -> Canvas {
        Canvas {
            px: vec![[0.0; 4]; (TEX * TEX) as usize],
        }
    }

    /// Paint everything where `sdf(x, y) < 0` (texel centres, in 0..64 units) with `color`,
    /// lit from the top-left by `shade(x, y)` (a multiplier).
    fn fill(&mut self, sdf: impl Fn(f32, f32) -> f32, color: Rgb, shade: impl Fn(f32, f32) -> f32) {
        for y in 0..TEX {
            for x in 0..TEX {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let d = sdf(fx, fy);
                if d < 0.0 {
                    // a dark rim near the edge reads as an outline at any distance
                    let rim = if d > -1.2 { 0.45 } else { 1.0 };
                    let k = shade(fx, fy) * rim;
                    let c = color.map(|v| (f32::from(v) / 255.0 * k).clamp(0.0, 1.0));
                    self.px[(y * TEX + x) as usize] = [c[0], c[1], c[2], 1.0];
                }
            }
        }
    }

    fn texture(&self) -> Texture {
        Texture(
            self.px
                .iter()
                .map(|p| {
                    let b = |v: f32| (v * 255.0).round() as u8;
                    [b(p[0]), b(p[1]), b(p[2]), if p[3] > 0.5 { 255 } else { 0 }]
                })
                .collect(),
        )
    }
}

fn ellipse(cx: f32, cy: f32, rx: f32, ry: f32) -> impl Fn(f32, f32) -> f32 {
    move |x, y| {
        let (dx, dy) = ((x - cx) / rx, (y - cy) / ry);
        ((dx * dx + dy * dy).sqrt() - 1.0) * rx.min(ry)
    }
}

fn capsule(ax: f32, ay: f32, bx: f32, by: f32, r: f32) -> impl Fn(f32, f32) -> f32 {
    move |x, y| {
        let (abx, aby) = (bx - ax, by - ay);
        let t =
            (((x - ax) * abx + (y - ay) * aby) / (abx * abx + aby * aby).max(1e-6)).clamp(0.0, 1.0);
        let (px, py) = (ax + abx * t - x, ay + aby * t - y);
        (px * px + py * py).sqrt() - r
    }
}

/// Light from the top-left of a blob centred at (cx, cy) with radius r.
fn lit(cx: f32, cy: f32, r: f32) -> impl Fn(f32, f32) -> f32 {
    move |x, y| {
        let (dx, dy) = ((x - cx) / r, (y - cy) / r);
        (1.05 - 0.45 * (dx * 0.7 + dy * 0.7)).clamp(0.4, 1.4) - 0.25 * (dx * dx + dy * dy).min(1.0)
    }
}

fn flat(k: f32) -> impl Fn(f32, f32) -> f32 {
    move |_, _| k
}

/// Speckles: a hash-noise multiplier for chitin and rock skin.
fn speckle(seed: u32, base: impl Fn(f32, f32) -> f32) -> impl Fn(f32, f32) -> f32 {
    move |x, y| base(x, y) * (0.85 + 0.3 * ((hash(x as u32, y as u32, seed) & 0xff) as f32 / 255.0))
}

fn crawler(frame: u32) -> Texture {
    let mut c = Canvas::new();
    let dead = frame == 3;
    let attack = frame == 2;
    let base_y = if dead { 58.0 } else { 44.0 };
    // legs: four a side, alternating with the walk frame
    if !dead {
        for i in 0..4 {
            let x = 18.0 + i as f32 * 9.5;
            let swing = if (i + frame).is_multiple_of(2) {
                3.0
            } else {
                -3.0
            };
            let knee_y = 36.0 - 4.0;
            c.fill(
                capsule(x, base_y - 2.0, x + swing - 6.0, knee_y, 1.6),
                [70, 30, 24],
                flat(0.8),
            );
            c.fill(
                capsule(x + swing - 6.0, knee_y, x + swing - 9.0, 62.0, 1.4),
                [60, 26, 20],
                flat(0.7),
            );
        }
    }
    let (rx, ry) = if dead { (24.0, 6.0) } else { (22.0, 13.0) };
    c.fill(
        ellipse(32.0, base_y - ry * 0.6, rx, ry),
        [150, 60, 40],
        speckle(7, lit(32.0, base_y - 8.0, 22.0)),
    );
    // carapace ridges
    if !dead {
        for i in 0..3 {
            let x = 22.0 + i as f32 * 10.0;
            c.fill(
                capsule(x, base_y - 18.0, x + 4.0, base_y - 10.0, 1.3),
                [90, 30, 22],
                flat(0.9),
            );
        }
        // mandibles open when attacking
        let open = if attack { 7.0 } else { 3.0 };
        c.fill(
            capsule(26.0, base_y - 4.0, 22.0, base_y + open, 1.8),
            [230, 200, 170],
            flat(0.9),
        );
        c.fill(
            capsule(38.0, base_y - 4.0, 42.0, base_y + open, 1.8),
            [230, 200, 170],
            flat(0.9),
        );
        // glowing eyes
        for x in [27.0, 37.0] {
            c.fill(
                ellipse(x, base_y - 9.0, 2.6, 2.2),
                [255, 170, 40],
                flat(1.2),
            );
        }
    } else {
        c.fill(
            ellipse(40.0, base_y + 1.0, 8.0, 2.5),
            [120, 170, 40],
            flat(0.8),
        );
    }
    c.texture()
}

fn spitter(frame: u32) -> Texture {
    let mut c = Canvas::new();
    let dead = frame == 3;
    if dead {
        c.fill(
            ellipse(32.0, 56.0, 26.0, 7.0),
            [70, 110, 60],
            speckle(3, lit(32.0, 54.0, 26.0)),
        );
        c.fill(ellipse(24.0, 54.0, 5.0, 3.0), [160, 255, 90], flat(0.9));
        return c.texture();
    }
    let sway = if frame == 1 { 2.0 } else { -2.0 };
    // a stalk on a root ball
    c.fill(
        ellipse(32.0, 58.0, 16.0, 6.0),
        [60, 70, 50],
        speckle(5, flat(0.8)),
    );
    c.fill(
        capsule(32.0, 56.0, 32.0 + sway, 30.0, 5.0),
        [80, 110, 70],
        speckle(6, lit(32.0, 40.0, 10.0)),
    );
    // the bulb
    let swell = if frame == 2 { 2.0 } else { 0.0 };
    c.fill(
        ellipse(32.0 + sway, 22.0, 17.0 + swell, 17.0 + swell),
        [90, 140, 80],
        speckle(8, lit(32.0, 22.0, 17.0)),
    );
    // glowing acid sacs
    for (x, y, r) in [
        (24.0, 18.0, 4.0),
        (40.0, 16.0, 3.5),
        (30.0, 30.0, 3.0),
        (41.0, 27.0, 2.6),
    ] {
        c.fill(ellipse(x + sway, y, r, r), [170, 255, 90], flat(1.15));
    }
    // the mouth
    let mouth = if frame == 2 { 5.0 } else { 2.0 };
    c.fill(
        ellipse(32.0 + sway, 9.0, 6.0, mouth),
        [30, 40, 20],
        flat(1.0),
    );
    c.texture()
}

fn brute(frame: u32) -> Texture {
    let mut c = Canvas::new();
    if frame == 3 {
        c.fill(
            ellipse(32.0, 55.0, 28.0, 9.0),
            [80, 84, 100],
            speckle(9, lit(32.0, 52.0, 28.0)),
        );
        c.fill(ellipse(22.0, 50.0, 5.0, 4.0), [120, 200, 255], flat(0.9));
        return c.texture();
    }
    let step = if frame == 1 { 3.0 } else { 0.0 };
    // legs
    c.fill(
        capsule(24.0, 44.0, 22.0 - step, 62.0, 5.5),
        [60, 62, 76],
        speckle(10, flat(0.75)),
    );
    c.fill(
        capsule(40.0, 44.0, 42.0 + step, 62.0, 5.5),
        [60, 62, 76],
        speckle(10, flat(0.75)),
    );
    // torso
    c.fill(
        ellipse(32.0, 32.0, 19.0, 17.0),
        [96, 100, 118],
        speckle(11, lit(32.0, 30.0, 19.0)),
    );
    // arms: raised to smash when attacking
    let (ay, hy) = if frame == 2 {
        (22.0, 6.0)
    } else {
        (28.0, 50.0)
    };
    c.fill(
        capsule(13.0, ay, 8.0, hy, 6.5),
        [84, 88, 104],
        speckle(12, lit(10.0, 36.0, 10.0)),
    );
    c.fill(
        capsule(51.0, ay, 56.0, hy, 6.5),
        [84, 88, 104],
        speckle(12, lit(54.0, 36.0, 10.0)),
    );
    // crystal growths on the shoulders
    for (x, y) in [(20.0, 16.0), (44.0, 14.0), (32.0, 12.0)] {
        c.fill(
            capsule(x, y + 6.0, x + 2.0, y - 4.0, 2.6),
            [120, 200, 255],
            flat(1.2),
        );
    }
    // a small head sunk between the shoulders, one bright eye
    c.fill(ellipse(32.0, 22.0, 6.0, 5.0), [70, 72, 86], flat(0.9));
    c.fill(ellipse(32.0, 22.0, 2.4, 1.8), [140, 220, 255], flat(1.3));
    c.texture()
}

fn warden(frame: u32) -> Texture {
    let mut c = Canvas::new();
    if frame == 3 {
        c.fill(
            ellipse(32.0, 54.0, 30.0, 10.0),
            [60, 30, 50],
            speckle(13, lit(32.0, 52.0, 30.0)),
        );
        c.fill(ellipse(32.0, 50.0, 6.0, 3.0), [255, 80, 60], flat(0.6));
        return c.texture();
    }
    let pulse = if frame == 1 { 2.0 } else { 0.0 };
    // tendrils
    for i in 0..6 {
        let a = i as f32 * 1.05 + frame as f32 * 0.3;
        let (x, y) = (32.0 + a.cos() * 28.0, 34.0 + a.sin() * 26.0);
        c.fill(
            capsule(32.0, 34.0, x, y, 3.0),
            [90, 40, 70],
            speckle(14, flat(0.8)),
        );
    }
    // the core body
    c.fill(
        ellipse(32.0, 32.0, 21.0 + pulse, 21.0 + pulse),
        [120, 50, 90],
        speckle(15, lit(32.0, 30.0, 21.0)),
    );
    // a ring of eyes around a burning centre
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::TAU / 8.0;
        c.fill(
            ellipse(32.0 + a.cos() * 13.0, 32.0 + a.sin() * 13.0, 2.4, 2.4),
            [255, 220, 120],
            flat(1.2),
        );
    }
    let core = if frame == 2 { 9.0 } else { 6.0 };
    c.fill(ellipse(32.0, 32.0, core, core), [255, 90, 50], flat(1.3));
    c.texture()
}

fn orb(color: Rgb, r: f32) -> Texture {
    let mut c = Canvas::new();
    c.fill(ellipse(32.0, 32.0, r, r), color, |x, y| {
        let d = ((x - 32.0).powi(2) + (y - 32.0).powi(2)).sqrt() / r;
        1.4 - 0.6 * d
    });
    c.texture()
}

fn blast() -> Texture {
    let mut c = Canvas::new();
    c.fill(
        |x, y| {
            let (dx, dy) = (x - 32.0, y - 32.0);
            let a = dy.atan2(dx);
            let r = 24.0 + 6.0 * (a * 7.0).sin();
            (dx * dx + dy * dy).sqrt() - r
        },
        [255, 170, 60],
        |x, y| 1.4 - 0.7 * (((x - 32.0).powi(2) + (y - 32.0).powi(2)).sqrt() / 30.0),
    );
    c.fill(ellipse(32.0, 32.0, 11.0, 11.0), [255, 245, 200], flat(1.0));
    c.texture()
}

fn crate_box(color: Rgb, mark: Rgb) -> Texture {
    let mut c = Canvas::new();
    c.fill(
        |x, y| {
            let (dx, dy) = ((x - 32.0).abs() - 22.0, (y - 46.0).abs() - 14.0);
            dx.max(dy)
        },
        color,
        lit(32.0, 40.0, 24.0),
    );
    c.fill(
        |x, y| {
            let (dx, dy) = ((x - 32.0).abs() - 10.0, (y - 46.0).abs() - 3.0);
            dx.max(dy)
        },
        mark,
        flat(1.1),
    );
    c.fill(
        |x, y| {
            let (dx, dy) = ((x - 32.0).abs() - 3.0, (y - 46.0).abs() - 10.0);
            dx.max(dy)
        },
        mark,
        flat(1.1),
    );
    c.texture()
}

fn shells_box(color: Rgb, tip: Rgb, round: bool) -> Texture {
    let mut c = Canvas::new();
    for i in 0..4 {
        let x = 17.0 + i as f32 * 10.0;
        let r = if round { 4.0 } else { 3.2 };
        c.fill(capsule(x, 58.0, x, 36.0, r), color, lit(x, 46.0, 6.0));
        c.fill(ellipse(x, 35.0, r, r), tip, flat(1.1));
    }
    c.texture()
}

fn gun(body: Rgb, accent: Rgb, length: f32) -> Texture {
    let mut c = Canvas::new();
    c.fill(
        capsule(32.0 - length / 2.0, 46.0, 32.0 + length / 2.0, 46.0, 4.5),
        body,
        lit(32.0, 44.0, length),
    );
    c.fill(
        capsule(
            32.0 - length / 4.0,
            48.0,
            32.0 - length / 4.0 - 4.0,
            58.0,
            3.5,
        ),
        body,
        flat(0.8),
    );
    c.fill(
        capsule(32.0, 43.0, 32.0 + length / 3.0, 43.0, 1.8),
        accent,
        flat(1.2),
    );
    c.texture()
}

fn keycard(color: Rgb) -> Texture {
    let mut c = Canvas::new();
    c.fill(
        |x, y| {
            let (dx, dy) = ((x - 32.0).abs() - 18.0, (y - 44.0).abs() - 12.0);
            dx.max(dy)
        },
        color,
        lit(32.0, 44.0, 20.0),
    );
    c.fill(ellipse(22.0, 44.0, 5.0, 5.0), [240, 240, 240], flat(1.0));
    c.texture()
}

/// Every sprite texture, in id order (starting at `FIRST_SPRITE`).
pub fn all() -> Vec<Texture> {
    let mut v = Vec::new();
    for f in 0..4 {
        v.push(crawler(f));
    }
    for f in 0..4 {
        v.push(spitter(f));
    }
    for f in 0..4 {
        v.push(brute(f));
    }
    for f in 0..4 {
        v.push(warden(f));
    }
    v.push(orb([150, 255, 80], 12.0));
    v.push(orb([140, 200, 255], 9.0));
    v.push(orb([200, 160, 120], 8.0));
    v.push(blast());
    v.push(crate_box([220, 220, 220], [230, 40, 40]));
    v.push(crate_box([60, 90, 140], [140, 200, 255]));
    v.push(shells_box([170, 140, 90], [200, 200, 210], false));
    v.push(shells_box([160, 40, 30], [210, 180, 60], true));
    v.push(shells_box([40, 60, 90], [120, 220, 255], true));
    v.push(orb([200, 150, 90], 10.0));
    v.push(gun([80, 80, 90], [200, 120, 60], 40.0));
    v.push(gun([70, 80, 100], [120, 200, 255], 36.0));
    v.push(gun([90, 80, 70], [255, 200, 60], 44.0));
    v.push(keycard([255, 70, 60]));
    v.push(keycard([70, 140, 255]));
    v.push(keycard([255, 220, 50]));
    v
}
