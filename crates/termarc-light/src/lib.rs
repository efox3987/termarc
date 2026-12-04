//! Ray-traced 2D lighting.
//!
//! A [`LightScene`] is a grid of [`Occluders`] plus [`Light`]s. The light reaching a point
//! is traced, not approximated: for every light within range, rays go from the point to
//! sample points on the light's disc and walk the occluder grid exactly (Amanatides–Woo DDA);
//! the fraction that get through is the visibility, so lights with a size cast soft shadows.
//!
//! This crate is the CPU tracer. The GPU backend runs the same algorithm in a compute
//! shader (same traversal, same sample pattern, same per-texel rotation hash), and its tests
//! compare the two.
//!
//! Units: one occluder cell is one unit; cell (x, y) spans `[x, x+1) × [y, y+1)`.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use termarc_core::{Color, Point, Vec2};

/// The soft-shadow sample pattern: 16 well-spread points in the unit disc (Mitchell's
/// best-candidate, fixed so results are deterministic and identical on the GPU).
pub const DISC: [[f32; 2]; 16] = [
    [0.3320, 0.4622],
    [-0.5448, -0.8267],
    [-0.8262, 0.3734],
    [0.7022, -0.5714],
    [-0.2130, -0.0962],
    [-0.2493, 0.9536],
    [0.9733, 0.2119],
    [-0.9470, -0.2823],
    [0.1307, -0.9767],
    [0.4096, -0.0897],
    [-0.3165, 0.4256],
    [0.2318, 0.9574],
    [0.1422, -0.4901],
    [0.9720, -0.2346],
    [0.7394, 0.6643],
    [-0.6256, -0.0145],
];

/// Samples traced before deciding whether a texel is in a penumbra (see [`visibility`]).
/// `DISC[0]` and `DISC[1]` lie on opposite sides of the disc. (The GPU shaders `light.wgsl`
/// and `gridview.wgsl` have the same constant.)
pub const EARLY: usize = 2;

/// What changed in an occluder grid since a version (see [`Occluders::changes_since`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GridChange {
    /// Nothing.
    None,
    /// Only this region: x, y, width, height.
    Region(u32, u32, u32, u32),
    /// Possibly everything.
    All,
}

/// The cells of an occluder grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OccluderData {
    width: u32,
    height: u32,
    cells: Vec<u8>,
    version: u64,
    log: Vec<(u64, (u32, u32, u32, u32))>,
}

impl OccluderData {
    /// Width in cells.
    pub fn width(&self) -> u32 {
        self.width
    }
    /// Height in cells.
    pub fn height(&self) -> u32 {
        self.height
    }
    /// One byte per cell, row-major: non-zero blocks light.
    pub fn cells(&self) -> &[u8] {
        &self.cells
    }
    /// Whether cell (x, y) blocks light (outside the grid: no).
    pub fn blocks(&self, x: i32, y: i32) -> bool {
        x >= 0
            && y >= 0
            && (x as u32) < self.width
            && (y as u32) < self.height
            && self.cells[(y as u32 * self.width + x as u32) as usize] != 0
    }
    /// The version.
    pub fn version(&self) -> u64 {
        self.version
    }
}

struct Inner {
    id: u64,
    data: RwLock<OccluderData>,
}

/// A shared, versioned grid of light-blocking cells. Clones share the grid; edits bump the
/// version and log the region they touched, so a GPU uploads only what changed.
#[derive(Clone)]
pub struct Occluders(Arc<Inner>);

impl std::fmt::Debug for Occluders {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (w, h, v) = self.read(|d| (d.width, d.height, d.version));
        write!(f, "Occluders(#{} {w}x{h} v{v})", self.0.id)
    }
}

impl PartialEq for Occluders {
    fn eq(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }
}

const LOG_LEN: usize = 32;

impl Occluders {
    /// An empty `width`×`height` grid.
    pub fn new(width: u32, height: u32) -> Occluders {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Occluders(Arc::new(Inner {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            data: RwLock::new(OccluderData {
                width,
                height,
                cells: vec![0; (width * height) as usize],
                version: 1,
                log: Vec::new(),
            }),
        }))
    }

    /// A process-unique id.
    pub fn id(&self) -> u64 {
        self.0.id
    }

    /// (width, height).
    pub fn size(&self) -> (u32, u32) {
        self.read(|d| (d.width, d.height))
    }

    /// The current version.
    pub fn version(&self) -> u64 {
        self.read(|d| d.version)
    }

    /// Read the grid.
    pub fn read<R>(&self, f: impl FnOnce(&OccluderData) -> R) -> R {
        f(&self.0.data.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// Change cells: `f` gets a setter `(x, y, blocked)`, and all its changes become one new
    /// version (none if nothing changed).
    pub fn edit<R>(&self, f: impl FnOnce(&mut dyn FnMut(u32, u32, bool)) -> R) -> R {
        let mut d = self.0.data.write().unwrap_or_else(|e| e.into_inner());
        let mut dirty: Option<(u32, u32, u32, u32)> = None;
        let r = {
            let d = &mut *d;
            let mut set = |x: u32, y: u32, on: bool| {
                if x >= d.width || y >= d.height {
                    return;
                }
                let i = (y * d.width + x) as usize;
                let v = u8::from(on);
                if d.cells[i] != v {
                    d.cells[i] = v;
                    dirty = Some(match dirty {
                        None => (x, y, x + 1, y + 1),
                        Some((a, b, c, e)) => (a.min(x), b.min(y), c.max(x + 1), e.max(y + 1)),
                    });
                }
            };
            f(&mut set)
        };
        if let Some((x0, y0, x1, y1)) = dirty {
            d.version += 1;
            let v = d.version;
            d.log.push((v, (x0, y0, x1 - x0, y1 - y0)));
            if d.log.len() > LOG_LEN {
                d.log.remove(0);
            }
        }
        r
    }

    /// Set one cell.
    pub fn set(&self, x: u32, y: u32, blocked: bool) {
        self.edit(|s| s(x, y, blocked));
    }

    /// What changed after `version` (0 means "never seen": everything).
    pub fn changes_since(&self, version: u64) -> GridChange {
        self.read(|d| {
            if version >= d.version {
                return GridChange::None;
            }
            if version == 0 || d.log.first().is_none_or(|(v, _)| *v > version + 1) {
                return GridChange::All;
            }
            let mut u: Option<(u32, u32, u32, u32)> = None;
            for &(v, (x, y, w, h)) in &d.log {
                if v > version {
                    let r = (x, y, x + w, y + h);
                    u = Some(match u {
                        None => r,
                        Some((a, b, c, e)) => (a.min(r.0), b.min(r.1), c.max(r.2), e.max(r.3)),
                    });
                }
            }
            match u {
                Some((a, b, c, e)) => GridChange::Region(a, b, c - a, e - b),
                None => GridChange::None,
            }
        })
    }
}

/// A spotlight cone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cone {
    /// Direction the cone points (radians, 0 = +x, y down).
    pub direction: f32,
    /// Half the opening angle (radians).
    pub half_angle: f32,
    /// Width of the soft edge outside `half_angle` (radians).
    pub softness: f32,
}

/// A light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
    /// Position (grid units).
    pub pos: Vec2,
    /// Colour.
    pub color: Color,
    /// Brightness multiplier (1 = the colour at the centre).
    pub intensity: f32,
    /// Range: no light reaches beyond it.
    pub radius: f32,
    /// Radius of the light's disc: 0 for hard shadows, larger for softer penumbras.
    pub size: f32,
    /// A spotlight cone, or `None` for all directions.
    pub cone: Option<Cone>,
}

impl Light {
    /// A white point light of `radius` at `pos`.
    pub fn point(pos: Vec2, radius: f32) -> Light {
        Light {
            pos,
            color: Color::WHITE,
            intensity: 1.0,
            radius,
            size: 0.0,
            cone: None,
        }
    }
    /// With a colour.
    pub fn color(mut self, c: Color) -> Light {
        self.color = c;
        self
    }
    /// With an intensity.
    pub fn intensity(mut self, i: f32) -> Light {
        self.intensity = i;
        self
    }
    /// With a disc size (soft shadows).
    pub fn size(mut self, s: f32) -> Light {
        self.size = s;
        self
    }
    /// As a cone.
    pub fn cone(mut self, c: Cone) -> Light {
        self.cone = Some(c);
        self
    }
}

/// How light combines with what's beneath it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LightMode {
    /// Darkness with lit areas: the scene is multiplied by the light (0–2, so lights can
    /// also brighten).
    #[default]
    Multiply,
    /// Glow: the light is added on top.
    Add,
}

/// Lights, occluders and ambient light: everything needed to light a scene.
#[derive(Clone, Debug, PartialEq)]
pub struct LightScene {
    /// What blocks light.
    pub occluders: Occluders,
    /// The lights.
    pub lights: Vec<Light>,
    /// Light everywhere, before any light source.
    pub ambient: Color,
    /// How light is applied.
    pub mode: LightMode,
    /// Shadow rays per light for lights with a size (1–16).
    pub samples: u32,
}

impl LightScene {
    /// A scene over `occluders` with no lights and black ambient.
    pub fn new(occluders: Occluders) -> LightScene {
        LightScene {
            occluders,
            lights: Vec::new(),
            ambient: Color::BLACK,
            mode: LightMode::Multiply,
            samples: 16,
        }
    }
}

/// The sRGB transfer function, inverted (0..=1).
pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// A colour in linear RGB (`Reset` is black).
pub fn linear(c: Color) -> [f32; 3] {
    let (r, g, b) = c.to_rgb().unwrap_or((0, 0, 0));
    [r, g, b].map(|v| srgb_to_linear(f32::from(v) / 255.0))
}

/// Whether the segment from `a` to `b` is blocked by an occluder, walking the grid exactly.
/// The cells containing `a` and `b` themselves don't count (so a wall face is lit by a
/// light in front of it, and a light inside a wall still shines out of it). Where the segment
/// passes exactly through a grid corner, it is blocked only if *both* cells beside the corner
/// block: a lone corner is grazed, but a diagonal wall has no gap.
pub fn blocked(occ: &OccluderData, a: Vec2, b: Vec2) -> bool {
    let mut walk = Walk::new(a, b);
    for _ in 0..walk.max_steps() {
        if walk.at_end() {
            return false;
        }
        if let Some((sx, sy)) = walk.step() {
            // exactly through a corner: blocked only between two blocking cells
            if occ.blocks(sx.0, sx.1) && occ.blocks(sy.0, sy.1) {
                return true;
            }
        }
        if walk.at_end() {
            return false;
        }
        if occ.blocks(walk.x, walk.y) {
            return true;
        }
    }
    false
}

/// An exact grid walk from `a` to `b`. Which boundary comes next is decided by comparing
/// the distances to the next x and y boundaries cross-multiplied by the direction
/// (`|nx - a.x|·|d.y|` against `|ny - a.y|·|d.x|`), recomputed from `a` at every step rather
/// than accumulated, so both directions of a segment see the same ties (for cell centres the
/// products are exact) and the GPU, which has the same formula, agrees.
struct Walk {
    a: Vec2,
    x: i32,
    y: i32,
    ex: i32,
    ey: i32,
    step_x: i32,
    step_y: i32,
    adx: f32,
    ady: f32,
}

impl Walk {
    fn new(a: Vec2, b: Vec2) -> Walk {
        let d = b - a;
        Walk {
            a,
            x: a.x.floor() as i32,
            y: a.y.floor() as i32,
            ex: b.x.floor() as i32,
            ey: b.y.floor() as i32,
            step_x: if d.x > 0.0 { 1 } else { -1 },
            step_y: if d.y > 0.0 { 1 } else { -1 },
            adx: d.x.abs(),
            ady: d.y.abs(),
        }
    }

    fn max_steps(&self) -> i32 {
        (self.ex - self.x).abs() + (self.ey - self.y).abs() + 2
    }

    fn at_end(&self) -> bool {
        self.x == self.ex && self.y == self.ey
    }

    /// Move to the next cell. Through a corner it moves diagonally and returns the two
    /// cells beside the corner.
    fn step(&mut self) -> Option<((i32, i32), (i32, i32))> {
        let inf = f32::INFINITY;
        let nx = if self.step_x > 0 { self.x + 1 } else { self.x } as f32;
        let ny = if self.step_y > 0 { self.y + 1 } else { self.y } as f32;
        let cx = if self.adx > 0.0 {
            (nx - self.a.x).abs() * self.ady
        } else {
            inf
        };
        let cy = if self.ady > 0.0 {
            (ny - self.a.y).abs() * self.adx
        } else {
            inf
        };
        if cx < cy {
            self.x += self.step_x;
            None
        } else if cy < cx {
            self.y += self.step_y;
            None
        } else {
            let sides = (
                (self.x + self.step_x, self.y),
                (self.x, self.y + self.step_y),
            );
            self.x += self.step_x;
            self.y += self.step_y;
            Some(sides)
        }
    }
}

/// A per-texel hash (the same 32-bit integer maths as the GPU), turned into a rotation of
/// the sample pattern, so neighbouring texels sample different points and penumbras are
/// smooth instead of banded.
pub fn texel_rotation(tx: u32, ty: u32) -> f32 {
    let mut h = tx.wrapping_mul(0x8da6_b343) ^ ty.wrapping_mul(0xd816_3841);
    h ^= h >> 16;
    h = h.wrapping_mul(0x7feb_352d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    (h & 0xffff) as f32 / 65536.0 * std::f32::consts::TAU
}

/// How strongly `light` reaches `p` ignoring shadows: smooth distance falloff to zero at the
/// radius, times the cone.
pub fn attenuation(light: &Light, p: Vec2) -> f32 {
    let d = p.distance(light.pos);
    if d >= light.radius || light.radius <= 0.0 {
        return 0.0;
    }
    let x = d / light.radius;
    let w = (1.0 - x * x) * (1.0 - x * x);
    let mut a = light.intensity.max(0.0) * w;
    if let Some(c) = light.cone
        && d > 1e-6
    {
        let dir = Vec2::new(c.direction.cos(), c.direction.sin());
        let cos = (p - light.pos).dot(dir) / d;
        let inner = c.half_angle.cos();
        let outer = (c.half_angle + c.softness.max(1e-4)).cos();
        let t = ((cos - outer) / (inner - outer)).clamp(0.0, 1.0);
        a *= t * t * (3.0 - 2.0 * t);
    }
    a
}

/// The fraction of `light`'s disc visible from `p` (texel (`tx`, `ty`) picks the pattern's
/// rotation).
pub fn visibility(
    occ: &OccluderData,
    light: &Light,
    samples: u32,
    p: Vec2,
    tx: u32,
    ty: u32,
) -> f32 {
    if light.size <= 0.0 {
        return if blocked(occ, p, light.pos) { 0.0 } else { 1.0 };
    }
    let n = samples.clamp(1, 16) as usize;
    let angle = texel_rotation(tx, ty);
    let (s, c) = angle.sin_cos();
    let ray = |k: usize| {
        let [ox, oy] = DISC[k];
        let off = Vec2::new(ox * c - oy * s, ox * s + oy * c) * light.size;
        !blocked(occ, p, light.pos + off)
    };
    // adaptive: the first EARLY samples are spread around the disc; if they all agree the
    // texel is fully lit or fully shadowed and the rest are skipped (most texels), else every
    // sample is traced (the penumbra)
    let early = EARLY.min(n);
    let first = (0..early).filter(|&k| ray(k)).count();
    if n > early && (first == 0 || first == early) {
        return if first == 0 { 0.0 } else { 1.0 };
    }
    let open = first + (early..n).filter(|&k| ray(k)).count();
    open as f32 / n as f32
}

/// The light (linear RGB) arriving at `p`, the centre of texel (`tx`, `ty`).
pub fn light_at(scene: &LightScene, occ: &OccluderData, p: Vec2, tx: u32, ty: u32) -> [f32; 3] {
    let mut out = linear(scene.ambient);
    for light in &scene.lights {
        let a = attenuation(light, p);
        if a <= 0.0 {
            continue;
        }
        let v = visibility(occ, light, scene.samples, p, tx, ty);
        if v <= 0.0 {
            continue;
        }
        let c = linear(light.color);
        for i in 0..3 {
            out[i] += c[i] * a * v;
        }
    }
    out
}

/// A `width`×`height` light map: texel (x, y) is lit at `at(x, y)` (grid units). Rows are
/// traced in parallel.
pub fn light_map(
    scene: &LightScene,
    width: u32,
    height: u32,
    at: impl Fn(u32, u32) -> Vec2 + Sync,
) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0; 3]; (width * height) as usize];
    if out.is_empty() {
        return out;
    }
    scene.occluders.read(|occ| {
        let threads = std::thread::available_parallelism()
            .map_or(1, |n| n.get())
            .min(16);
        // rows are dealt out round-robin: lights cluster, so contiguous bands of rows
        // would leave most threads idle while one traces the busy band
        type Row<'a> = (u32, &'a mut [[f32; 3]]);
        let mut buckets: Vec<Vec<Row<'_>>> = (0..threads).map(|_| Vec::new()).collect();
        for (y, row) in out.chunks_mut(width as usize).enumerate() {
            buckets[y % threads].push((y as u32, row));
        }
        std::thread::scope(|s| {
            for bucket in buckets {
                let at = &at;
                s.spawn(move || {
                    for (y, row) in bucket {
                        for (x, texel) in row.iter_mut().enumerate() {
                            let x = x as u32;
                            *texel = light_at(scene, occ, at(x, y), x, y);
                        }
                    }
                });
            }
        });
    });
    out
}

/// Every cell crossed by the segment from `a` to `b` (both endpoints' cells included), in
/// order, with the same traversal as [`blocked`]. Useful for line of sight in game logic.
pub fn cells_on_segment(a: Vec2, b: Vec2) -> Vec<Point> {
    let mut out = vec![a.floor_point()];
    let mut walk = Walk::new(a, b);
    for _ in 0..walk.max_steps() {
        if walk.at_end() {
            break;
        }
        walk.step();
        out.push(Point::new(walk.x, walk.y));
    }
    out
}
