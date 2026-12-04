//! Grid-world 3D: a heightfield [`GridWorld`] drawn by casting one ray per pixel.
//!
//! Each ray walks the 2D grid exactly (DDA). In every cell it checks the open span between
//! the floor and the (door-lowered) ceiling: entering a cell outside that span hits the
//! cell's wall face; leaving the span inside a cell hits its floor or ceiling. That gives
//! real pitch, steps, ledges, lintels and doors in one loop. Sprites are camera-facing
//! billboards intersected by the same ray (so depth is exact), and lights are shaded with
//! falloff, a Lambert term and shadow rays through the same traversal (soft for lights with a
//! size). Game logic uses [`cast`] and [`blocked`] for hitscan and line of sight, so you can
//! never shoot through what you can't see past.
//!
//! This crate is the CPU renderer and the reference for the GPU's shader twin (same maths,
//! same order of operations). Coordinates: x right, y down the map, z up; one cell = one unit.

pub mod world;

use termarc_core::{Color, Vec2};
use termarc_light::{DISC, EARLY, linear, texel_rotation};

pub use world::{Cell, Change, GridWorld, SKY, TEX, Texture, TextureSet, WorldData};

/// A 3D vector.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Vec3 {
    /// x.
    pub x: f32,
    /// y.
    pub y: f32,
    /// z.
    pub z: f32,
}

impl Vec3 {
    /// A vector.
    pub const fn new(x: f32, y: f32, z: f32) -> Vec3 {
        Vec3 { x, y, z }
    }
    /// From a map position and a height.
    pub fn at(p: Vec2, z: f32) -> Vec3 {
        Vec3::new(p.x, p.y, z)
    }
    /// The map position.
    pub fn xy(self) -> Vec2 {
        Vec2::new(self.x, self.y)
    }
    /// Dot product.
    pub fn dot(self, o: Vec3) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    /// Length.
    pub fn length(self) -> f32 {
        self.dot(self).sqrt()
    }
    /// Unit length (zero stays zero).
    pub fn normalize(self) -> Vec3 {
        let l = self.length();
        if l > 0.0 { self * (1.0 / l) } else { self }
    }
}

impl std::ops::Add for Vec3 {
    type Output = Vec3;
    fn add(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl std::ops::Sub for Vec3 {
    type Output = Vec3;
    fn sub(self, o: Vec3) -> Vec3 {
        Vec3::new(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl std::ops::Mul<f32> for Vec3 {
    type Output = Vec3;
    fn mul(self, k: f32) -> Vec3 {
        Vec3::new(self.x * k, self.y * k, self.z * k)
    }
}

/// What a ray hit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Surface {
    /// A wall face (or a door, or a step's riser).
    Wall,
    /// A floor.
    Floor,
    /// A ceiling (or a door's underside).
    Ceiling,
    /// Open sky.
    Sky,
}

/// A ray hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// Distance along the (unit) ray.
    pub t: f32,
    /// Where.
    pub pos: Vec3,
    /// Surface normal (zero for sky).
    pub normal: Vec3,
    /// What.
    pub surface: Surface,
    /// The cell hit (for walls, the cell whose face it is; may be outside the grid).
    pub cell: (i32, i32),
    /// Texture id.
    pub tex: u8,
    /// Texture coordinates, 0..1.
    pub uv: (f32, f32),
}

fn fract(v: f32) -> f32 {
    v - v.floor()
}

/// Where the ray from `o` along unit `d` first hits the world, within `max_t`.
pub fn cast(world: &WorldData, o: Vec3, d: Vec3, max_t: f32) -> Option<Hit> {
    let mut x = o.x.floor() as i32;
    let mut y = o.y.floor() as i32;
    let step_x = if d.x > 0.0 { 1 } else { -1 };
    let step_y = if d.y > 0.0 { 1 } else { -1 };
    let inf = f32::INFINITY;
    let t_delta_x = if d.x != 0.0 { (1.0 / d.x).abs() } else { inf };
    let t_delta_y = if d.y != 0.0 { (1.0 / d.y).abs() } else { inf };
    let mut t_max_x = if d.x > 0.0 {
        (x as f32 + 1.0 - o.x) / d.x
    } else if d.x < 0.0 {
        (x as f32 - o.x) / d.x
    } else {
        inf
    };
    let mut t_max_y = if d.y > 0.0 {
        (y as f32 + 1.0 - o.y) / d.y
    } else if d.y < 0.0 {
        (y as f32 - o.y) / d.y
    } else {
        inf
    };
    let mut t_enter = 0.0f32;
    // 0 = the start cell, 1 = entered across x, 2 = across y
    let mut side = 0;
    let max_steps = world.width() as i32 + world.height() as i32 + 4;
    for _ in 0..max_steps {
        if t_enter > max_t {
            return None;
        }
        let cell = world.get(x, y);
        let wall_hit = |tex: u8| {
            let pos = o + d * t_enter;
            let (normal, u) = if side == 1 {
                let n = Vec3::new(-step_x as f32, 0.0, 0.0);
                let u = fract(pos.y);
                (n, if n.x > 0.0 { 1.0 - u } else { u })
            } else {
                let n = Vec3::new(0.0, -step_y as f32, 0.0);
                let u = fract(pos.x);
                (n, if n.y < 0.0 { 1.0 - u } else { u })
            };
            Hit {
                t: t_enter,
                pos,
                normal,
                surface: Surface::Wall,
                cell: (x, y),
                tex,
                uv: (u, 1.0 - fract(pos.z)),
            }
        };
        let Some(cell) = cell else {
            return Some(wall_hit(0));
        };
        let (lo, hi) = (cell.floor, cell.top());
        let z_enter = o.z + d.z * t_enter;
        if side != 0 && (z_enter < lo || z_enter > hi) {
            return Some(wall_hit(cell.wall));
        }
        let t_exit = t_max_x.min(t_max_y);
        let z_exit = o.z + d.z * t_exit;
        if d.z < 0.0 && z_exit < lo {
            let t = ((lo - o.z) / d.z).max(t_enter);
            if t > max_t {
                return None;
            }
            let pos = o + d * t;
            return Some(Hit {
                t,
                pos,
                normal: Vec3::new(0.0, 0.0, 1.0),
                surface: Surface::Floor,
                cell: (x, y),
                tex: cell.floor_tex,
                uv: (fract(pos.x), fract(pos.y)),
            });
        }
        if d.z > 0.0 && z_exit > hi {
            let t = ((hi - o.z) / d.z).max(t_enter);
            if t > max_t {
                return None;
            }
            let pos = o + d * t;
            let door = cell.closed > 0.0;
            let sky = !door && cell.flags & world::SKY != 0;
            return Some(Hit {
                t,
                pos,
                normal: if sky {
                    Vec3::default()
                } else {
                    Vec3::new(0.0, 0.0, -1.0)
                },
                surface: if sky { Surface::Sky } else { Surface::Ceiling },
                cell: (x, y),
                tex: if door { cell.wall } else { cell.ceil_tex },
                uv: (fract(pos.x), fract(pos.y)),
            });
        }
        if t_max_x <= t_max_y {
            x += step_x;
            t_enter = t_max_x;
            t_max_x += t_delta_x;
            side = 1;
        } else {
            y += step_y;
            t_enter = t_max_y;
            t_max_y += t_delta_y;
            side = 2;
        }
    }
    None
}

/// Slack for [`blocked`]: a segment may graze a floor or ceiling by this much.
pub const EPS: f32 = 1e-4;

/// Whether anything solid lies on the segment from `a` to `b` (both in open space).
pub fn blocked(world: &WorldData, a: Vec3, b: Vec3) -> bool {
    let d = b - a;
    let mut x = a.x.floor() as i32;
    let mut y = a.y.floor() as i32;
    let ex = b.x.floor() as i32;
    let ey = b.y.floor() as i32;
    let step_x = if d.x > 0.0 { 1 } else { -1 };
    let step_y = if d.y > 0.0 { 1 } else { -1 };
    let inf = f32::INFINITY;
    let t_delta_x = if d.x != 0.0 { (1.0 / d.x).abs() } else { inf };
    let t_delta_y = if d.y != 0.0 { (1.0 / d.y).abs() } else { inf };
    let mut t_max_x = if d.x > 0.0 {
        (x as f32 + 1.0 - a.x) / d.x
    } else if d.x < 0.0 {
        (x as f32 - a.x) / d.x
    } else {
        inf
    };
    let mut t_max_y = if d.y > 0.0 {
        (y as f32 + 1.0 - a.y) / d.y
    } else if d.y < 0.0 {
        (y as f32 - a.y) / d.y
    } else {
        inf
    };
    let mut s_enter = 0.0f32;
    let max_steps = (ex - x).abs() + (ey - y).abs() + 2;
    for _ in 0..max_steps {
        let Some(cell) = world.get(x, y) else {
            return true;
        };
        let s_exit = t_max_x.min(t_max_y).min(1.0);
        let z0 = a.z + d.z * s_enter;
        let z1 = a.z + d.z * s_exit;
        if z0.min(z1) < cell.floor - EPS || z0.max(z1) > cell.top() + EPS {
            return true;
        }
        if x == ex && y == ey {
            return false;
        }
        if t_max_x <= t_max_y {
            x += step_x;
            s_enter = t_max_x;
            t_max_x += t_delta_x;
        } else {
            y += step_y;
            s_enter = t_max_y;
            t_max_y += t_delta_y;
        }
    }
    false
}

/// The viewer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ViewCamera {
    /// Eye position.
    pub pos: Vec3,
    /// Heading (radians; 0 = +x, increasing toward +y).
    pub yaw: f32,
    /// Looking up (positive) or down (radians).
    pub pitch: f32,
    /// Horizontal field of view (radians).
    pub fov: f32,
}

impl ViewCamera {
    /// Forward, right and up unit vectors.
    pub fn basis(&self) -> (Vec3, Vec3, Vec3) {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        (
            Vec3::new(cy * cp, sy * cp, sp),
            Vec3::new(-sy, cy, 0.0),
            Vec3::new(-cy * sp, -sy * sp, cp),
        )
    }

    /// The unit ray through screen point (`sx`, `sy`) in -1..1 (x right, y up) of a view
    /// `aspect` (width / height) wide.
    pub fn ray(&self, sx: f32, sy: f32, aspect: f32) -> Vec3 {
        let (f, r, u) = self.basis();
        let k = (self.fov * 0.5).tan();
        (f + r * (sx * k) + u * (sy * k / aspect)).normalize()
    }
}

/// A camera-facing billboard.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sprite {
    /// Bottom centre.
    pub pos: Vec3,
    /// Width (world units).
    pub width: f32,
    /// Height.
    pub height: f32,
    /// Texture id (alpha below 128 is transparent).
    pub tex: u8,
    /// Colour multiplier.
    pub tint: Color,
    /// Unaffected by lighting (projectiles, muzzle flashes).
    pub bright: bool,
}

/// A light in the world.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light3 {
    /// Position.
    pub pos: Vec3,
    /// Colour.
    pub color: Color,
    /// Brightness multiplier.
    pub intensity: f32,
    /// Range.
    pub radius: f32,
    /// Disc radius for soft shadows (0 = hard).
    pub size: f32,
}

impl Light3 {
    /// A white light.
    pub fn new(pos: Vec3, radius: f32) -> Light3 {
        Light3 {
            pos,
            color: Color::WHITE,
            intensity: 1.0,
            radius,
            size: 0.0,
        }
    }
    /// With a colour.
    pub fn color(mut self, c: Color) -> Light3 {
        self.color = c;
        self
    }
    /// With an intensity.
    pub fn intensity(mut self, i: f32) -> Light3 {
        self.intensity = i;
        self
    }
    /// With a size (soft shadows).
    pub fn size(mut self, s: f32) -> Light3 {
        self.size = s;
        self
    }
}

/// Distance fog.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Fog {
    /// Colour far away (and of the sky).
    pub color: Color,
    /// Density: the fraction of fog at distance t is `1 - exp(-density·t)`.
    pub density: f32,
}

/// A 3D view of a grid world: everything a renderer needs.
#[derive(Clone, Debug, PartialEq)]
pub struct GridView {
    /// The world.
    pub world: GridWorld,
    /// Its textures.
    pub textures: TextureSet,
    /// The viewer.
    pub camera: ViewCamera,
    /// Billboards.
    pub sprites: Vec<Sprite>,
    /// Lights.
    pub lights: Vec<Light3>,
    /// Light everywhere.
    pub ambient: Color,
    /// Distance fog.
    pub fog: Fog,
    /// Shadow rays per soft light (1–16).
    pub samples: u32,
    /// Shadows from lights (off: lights shine through walls; cheaper).
    pub shadows: bool,
}

impl GridView {
    /// A view of `world` with `textures` from `camera`: white ambient light, no fog.
    pub fn new(world: GridWorld, textures: TextureSet, camera: ViewCamera) -> GridView {
        GridView {
            world,
            textures,
            camera,
            sprites: Vec::new(),
            lights: Vec::new(),
            ambient: Color::WHITE,
            fog: Fog {
                color: Color::BLACK,
                density: 0.0,
            },
            samples: 8,
            shadows: true,
        }
    }
}

/// The window falloff used by every light: 1 at the centre, 0 at the radius.
pub fn falloff(d: f32, radius: f32) -> f32 {
    if d >= radius || radius <= 0.0 {
        return 0.0;
    }
    let x = d / radius;
    (1.0 - x * x) * (1.0 - x * x)
}

fn texel(textures: &[Texture], id: u8, u: f32, v: f32) -> [f32; 4] {
    if textures.is_empty() {
        return [0.5, 0.5, 0.5, 1.0];
    }
    let t = &textures[usize::from(id).min(textures.len() - 1)];
    let tx = ((u * TEX as f32).floor() as i32).clamp(0, TEX as i32 - 1) as u32;
    let ty = ((v * TEX as f32).floor() as i32).clamp(0, TEX as i32 - 1) as u32;
    let c = t.at(tx, ty);
    let l = linear(Color::rgb(c[0], c[1], c[2]));
    [l[0], l[1], l[2], f32::from(c[3]) / 255.0]
}

/// How much of `light` reaches `p` (with normal `n`), shadowed by the world when
/// `view.shadows`. Pixel (`hx`, `hy`) picks the soft-shadow rotation.
fn light_amount(
    view: &GridView,
    world: &WorldData,
    light: &Light3,
    p: Vec3,
    n: Vec3,
    hx: u32,
    hy: u32,
) -> f32 {
    let to = light.pos - p;
    let dist = to.length();
    let a = falloff(dist, light.radius) * light.intensity.max(0.0);
    if a <= 0.0 {
        return 0.0;
    }
    let lambert = if n == Vec3::default() {
        1.0
    } else {
        (n.dot(to) / dist.max(1e-6)).max(0.0)
    };
    if lambert <= 0.0 {
        return 0.0;
    }
    if !view.shadows {
        return a * lambert;
    }
    let from = p + n * 1e-3;
    let vis = if light.size <= 0.0 {
        if blocked(world, from, light.pos) {
            0.0
        } else {
            1.0
        }
    } else {
        let count = view.samples.clamp(1, 16) as usize;
        let (s, c) = texel_rotation(hx, hy).sin_cos();
        let ray = |k: usize| {
            let [ox, oy] = DISC[k];
            let off = Vec3::new(ox * c - oy * s, ox * s + oy * c, 0.0) * light.size;
            !blocked(world, from, light.pos + off)
        };
        let early = EARLY.min(count);
        let first = (0..early).filter(|&k| ray(k)).count();
        if count > early && (first == 0 || first == early) {
            if first == 0 { 0.0 } else { 1.0 }
        } else {
            let open = first + (early..count).filter(|&k| ray(k)).count();
            open as f32 / count as f32
        }
    };
    a * lambert * vis
}

fn apply_fog(view: &GridView, c: [f32; 3], t: f32) -> [f32; 3] {
    if view.fog.density <= 0.0 {
        return c;
    }
    let f = 1.0 - (-view.fog.density * t).exp();
    let fc = linear(view.fog.color);
    [0, 1, 2].map(|i| c[i] + (fc[i] - c[i]) * f)
}

/// The nearest opaque sprite on the ray before `max_t`: (t, sprite index, u, v).
pub fn sprite_hit(
    view: &GridView,
    textures: &[Texture],
    o: Vec3,
    d: Vec3,
    max_t: f32,
) -> Option<(f32, usize, f32, f32)> {
    let (f, r, _) = view.camera.basis();
    let fwd = Vec3::new(f.x, f.y, 0.0).normalize();
    let denom = d.dot(fwd);
    if denom <= 1e-6 {
        return None;
    }
    let mut best: Option<(f32, usize, f32, f32)> = None;
    for (i, s) in view.sprites.iter().enumerate() {
        let t = (s.pos - o).dot(fwd) / denom;
        if t <= 0.0 || t >= max_t || best.is_some_and(|b| t >= b.0) {
            continue;
        }
        let h = o + d * t;
        let u = (h - s.pos).dot(r) / s.width + 0.5;
        let v = (s.pos.z + s.height - h.z) / s.height;
        if !(0.0..1.0).contains(&u) || !(0.0..1.0).contains(&v) {
            continue;
        }
        if texel(textures, s.tex, u, v)[3] < 0.5 {
            continue;
        }
        best = Some((t, i, u, v));
    }
    best
}

/// The colour (linear RGB) of screen point (`sx`, `sy`) in -1..1, in a view `aspect` wide;
/// (`hx`, `hy`) is the pixel, for the soft-shadow pattern.
#[allow(clippy::too_many_arguments)]
pub fn trace_pixel(
    view: &GridView,
    world: &WorldData,
    textures: &[Texture],
    sx: f32,
    sy: f32,
    aspect: f32,
    hx: u32,
    hy: u32,
) -> [f32; 3] {
    let o = view.camera.pos;
    let d = view.camera.ray(sx, sy, aspect);
    let far = 1e6;
    let hit = cast(world, o, d, far);
    let t_hit = hit.map_or(far, |h| h.t);
    let ambient = linear(view.ambient);
    if let Some((t, i, u, v)) = sprite_hit(view, textures, o, d, t_hit) {
        let s = &view.sprites[i];
        let tx = texel(textures, s.tex, u, v);
        let tint = linear(s.tint);
        let albedo = [tx[0] * tint[0], tx[1] * tint[1], tx[2] * tint[2]];
        if s.bright {
            return apply_fog(view, albedo, t);
        }
        // sprites are lit without shadows (they'd shadow themselves), facing the viewer
        let p = o + d * t;
        let mut l = ambient;
        for light in &view.lights {
            let dist = (light.pos - p).length();
            let a = falloff(dist, light.radius) * light.intensity.max(0.0);
            if a > 0.0 {
                let c = linear(light.color);
                for k in 0..3 {
                    l[k] += c[k] * a;
                }
            }
        }
        return apply_fog(view, [0, 1, 2].map(|k| albedo[k] * l[k]), t);
    }
    let Some(hit) = hit else {
        return linear(view.fog.color);
    };
    if hit.surface == Surface::Sky {
        return linear(view.fog.color);
    }
    let tx = texel(textures, hit.tex, hit.uv.0, hit.uv.1);
    let glow = 1.0 - tx[3];
    let mut l = ambient;
    for light in &view.lights {
        let a = light_amount(view, world, light, hit.pos, hit.normal, hx, hy);
        if a > 0.0 {
            let c = linear(light.color);
            for k in 0..3 {
                l[k] += c[k] * a;
            }
        }
    }
    let c = [0, 1, 2].map(|k| tx[k] * (l[k] * (1.0 - glow) + glow));
    apply_fog(view, c, hit.t)
}

/// Render the view at `width`×`height` square pixels (linear RGB, row-major), rows in
/// parallel.
pub fn render(view: &GridView, width: u32, height: u32) -> Vec<[f32; 3]> {
    let mut out = vec![[0.0; 3]; (width * height) as usize];
    if out.is_empty() {
        return out;
    }
    let aspect = width as f32 / height as f32;
    view.world.read(|world| {
        view.textures.read(|textures| {
            let threads = std::thread::available_parallelism()
                .map_or(1, |n| n.get())
                .min(16);
            let rows_per = (height as usize).div_ceil(threads).max(1);
            std::thread::scope(|s| {
                for (chunk, rows) in out.chunks_mut(rows_per * width as usize).enumerate() {
                    s.spawn(move || {
                        for (i, px) in rows.iter_mut().enumerate() {
                            let y = (chunk * rows_per + i / width as usize) as u32;
                            let x = (i % width as usize) as u32;
                            let sx = 2.0 * (x as f32 + 0.5) / width as f32 - 1.0;
                            let sy = 1.0 - 2.0 * (y as f32 + 0.5) / height as f32;
                            *px = trace_pixel(view, world, textures, sx, sy, aspect, x, y);
                        }
                    });
                }
            });
        })
    });
    out
}

/// Every cell the segment from `a` to `b` crosses, in order (for line-of-sight in game
/// logic; the same walk as the light tracer).
pub fn traverse(a: Vec2, b: Vec2) -> Vec<termarc_core::Point> {
    termarc_light::cells_on_segment(a, b)
}

/// The colour of the target pixel whose centre is `px` when the view fills the pixel
/// rectangle `lo`..`hi` (as a GPU renderer computes it: aspect from the rectangle, the
/// soft-shadow pattern from the pixel's integer position).
pub fn view_pixel(
    view: &GridView,
    world: &WorldData,
    textures: &[Texture],
    lo: Vec2,
    hi: Vec2,
    px: Vec2,
) -> [f32; 3] {
    let w = hi.x - lo.x;
    let h = hi.y - lo.y;
    let sx = 2.0 * (px.x - lo.x) / w - 1.0;
    let sy = 1.0 - 2.0 * (px.y - lo.y) / h;
    trace_pixel(
        view,
        world,
        textures,
        sx,
        sy,
        w / h,
        px.x.floor() as u32,
        px.y.floor() as u32,
    )
}
