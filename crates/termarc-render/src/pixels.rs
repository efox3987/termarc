//! Pixel graphics: shapes, point batches and images, drawn in a layer's own units.
//!
//! These are backend-agnostic scene descriptions like every other [`DrawCmd`]. A backend
//! with real pixels (`Capabilities::pixels`, the GPU) draws them at full resolution; the
//! shared rasteriser falls back to Braille dots or half-block pixels in cells, so the same
//! game works on every backend.
//!
//! Shapes are defined by signed distance functions ([`Shape::sdf`]): negative inside, zero
//! on the edge. The cell fallback samples them at sub-cell centres, and the GPU uses the
//! same functions for anti-aliased edges, so both agree on what a shape covers.
//!
//! [`DrawCmd`]: crate::DrawCmd

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};

use termarc_core::{Color, Vec2};

/// How a layer's pixel units map to cells, and how backends without pixels show them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PixelSpace {
    /// Units per cell, horizontally and vertically (e.g. 2×4 for Braille dots).
    pub units_per_cell: Vec2,
    /// Where unit (0, 0) sits, in cells, relative to the layer's offset.
    pub origin: Vec2,
    /// How a backend without pixels draws them.
    pub fallback: PixelFallback,
}

impl Default for PixelSpace {
    fn default() -> Self {
        PixelSpace::cells(PixelFallback::Braille)
    }
}

impl PixelSpace {
    /// One unit per cell.
    pub fn cells(fallback: PixelFallback) -> PixelSpace {
        PixelSpace {
            units_per_cell: Vec2::new(1.0, 1.0),
            origin: Vec2::ZERO,
            fallback,
        }
    }

    /// Braille-dot units: 2×4 per cell, drawn as Braille without pixels.
    pub fn braille_dots() -> PixelSpace {
        PixelSpace {
            units_per_cell: Vec2::new(2.0, 4.0),
            origin: Vec2::ZERO,
            fallback: PixelFallback::Braille,
        }
    }

    /// Half-block units: 1×2 per cell (square-ish pixels), drawn as half blocks without pixels.
    pub fn half_blocks() -> PixelSpace {
        PixelSpace {
            units_per_cell: Vec2::new(1.0, 2.0),
            origin: Vec2::ZERO,
            fallback: PixelFallback::HalfBlock,
        }
    }

    /// The same space with unit (0, 0) at `origin` (cells).
    pub fn at(mut self, origin: Vec2) -> PixelSpace {
        self.origin = origin;
        self
    }

    /// Units → cells (fractional, relative to the layer's offset).
    pub fn to_cells(&self, u: Vec2) -> Vec2 {
        Vec2::new(
            self.origin.x + u.x / self.units_per_cell.x,
            self.origin.y + u.y / self.units_per_cell.y,
        )
    }

    /// Cells → units.
    pub fn to_units(&self, c: Vec2) -> Vec2 {
        Vec2::new(
            (c.x - self.origin.x) * self.units_per_cell.x,
            (c.y - self.origin.y) * self.units_per_cell.y,
        )
    }
}

/// How pixel commands look on a backend without pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum PixelFallback {
    /// 2×4 Braille dots per cell, one colour per cell.
    #[default]
    Braille,
    /// 1×2 half-block pixels per cell, each with its own colour.
    HalfBlock,
}

impl PixelFallback {
    /// Sub-cell resolution: (columns, rows) per cell.
    pub fn resolution(self) -> (i32, i32) {
        match self {
            PixelFallback::Braille => (2, 4),
            PixelFallback::HalfBlock => (1, 2),
        }
    }
}

/// How a line ends.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Cap {
    /// A half-disc past each end.
    #[default]
    Round,
    /// A half-square past each end.
    Square,
}

/// A vector shape, in layer units.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// A straight line of `width`.
    Line {
        /// Start.
        a: Vec2,
        /// End.
        b: Vec2,
        /// Thickness.
        width: f32,
        /// End caps.
        cap: Cap,
    },
    /// Connected segments of `width`, round-joined; `closed` joins the last point to the first.
    Polyline {
        /// The points.
        points: Vec<Vec2>,
        /// Thickness.
        width: f32,
        /// Whether to close the loop.
        closed: bool,
    },
    /// A circle outline.
    Circle {
        /// Centre.
        center: Vec2,
        /// Radius (to the middle of the stroke).
        radius: f32,
        /// Stroke thickness.
        width: f32,
    },
    /// A filled circle.
    Disc {
        /// Centre.
        center: Vec2,
        /// Radius.
        radius: f32,
    },
    /// A rectangle, optionally with rounded corners; filled, or outlined with `stroke`.
    Rect {
        /// Top-left corner.
        min: Vec2,
        /// Bottom-right corner.
        max: Vec2,
        /// Corner radius (0 for square corners).
        radius: f32,
        /// Outline thickness, or `None` to fill.
        stroke: Option<f32>,
    },
    /// A filled polygon (even-odd rule).
    Polygon {
        /// The vertices, in order.
        points: Vec<Vec2>,
    },
}

fn segment_distance(p: Vec2, a: Vec2, b: Vec2) -> f32 {
    let ab = b - a;
    let len2 = ab.length_sq();
    let t = if len2 > 0.0 {
        ((p - a).dot(ab) / len2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    p.distance(a + ab * t)
}

/// Signed distance to a box centred at the origin with half-size `half` and corner radius `r`.
fn rounded_box(p: Vec2, half: Vec2, r: f32) -> f32 {
    let r = r.min(half.x).min(half.y).max(0.0);
    let q = Vec2::new(p.x.abs() - half.x + r, p.y.abs() - half.y + r);
    let outside = Vec2::new(q.x.max(0.0), q.y.max(0.0)).length();
    outside + q.x.max(q.y).min(0.0) - r
}

impl Shape {
    /// Signed distance from `p` to the shape's edge: negative inside, positive outside.
    pub fn sdf(&self, p: Vec2) -> f32 {
        match self {
            Shape::Line { a, b, width, cap } => match cap {
                Cap::Round => segment_distance(p, *a, *b) - width / 2.0,
                Cap::Square => {
                    let d = *b - *a;
                    let len = d.length();
                    let dir = if len > 0.0 {
                        d / len
                    } else {
                        Vec2::new(1.0, 0.0)
                    };
                    let mid = (*a + *b) / 2.0;
                    let rel = p - mid;
                    let local = Vec2::new(rel.dot(dir), rel.dot(dir.perp()));
                    let half = Vec2::new(len / 2.0 + width / 2.0, width / 2.0);
                    rounded_box(local, half, 0.0)
                }
            },
            Shape::Polyline {
                points,
                width,
                closed,
            } => {
                let mut d = f32::INFINITY;
                for w in points.windows(2) {
                    d = d.min(segment_distance(p, w[0], w[1]));
                }
                if *closed && points.len() > 2 {
                    d = d.min(segment_distance(p, points[points.len() - 1], points[0]));
                }
                if points.len() == 1 {
                    d = p.distance(points[0]);
                }
                d - width / 2.0
            }
            Shape::Circle {
                center,
                radius,
                width,
            } => (p.distance(*center) - radius).abs() - width / 2.0,
            Shape::Disc { center, radius } => p.distance(*center) - radius,
            Shape::Rect {
                min,
                max,
                radius,
                stroke,
            } => {
                let c = (*min + *max) / 2.0;
                let half = (*max - *min) / 2.0;
                let half = Vec2::new(half.x.abs(), half.y.abs());
                let d = rounded_box(p - c, half, *radius);
                match stroke {
                    None => d,
                    Some(w) => (d + w / 2.0).abs() - w / 2.0,
                }
            }
            Shape::Polygon { points } => polygon_sdf(points, p),
        }
    }

    /// Half the stroke width, for outlines and lines; `None` for filled shapes.
    pub fn stroke_half_width(&self) -> Option<f32> {
        match self {
            Shape::Line { width, .. }
            | Shape::Polyline { width, .. }
            | Shape::Circle { width, .. } => Some(width / 2.0),
            Shape::Rect {
                stroke: Some(w), ..
            } => Some(w / 2.0),
            _ => None,
        }
    }

    /// Whether a pixel of size `pixel` (layer units, the larger side) centred at `p` should
    /// be lit when drawing the shape at that resolution: filled shapes cover the pixels whose
    /// centres they contain; strokes thinner than a pixel are widened to one pixel so they
    /// stay continuous instead of breaking into dashes.
    pub fn covers_pixel(&self, p: Vec2, pixel: f32) -> bool {
        let threshold = match self.stroke_half_width() {
            Some(hw) => (pixel / 2.0 - hw).max(0.0),
            None => 0.0,
        };
        self.sdf(p) <= threshold
    }

    /// An axis-aligned box (min, max) that contains everything the shape covers.
    pub fn bounds(&self) -> (Vec2, Vec2) {
        let grow = |(lo, hi): (Vec2, Vec2), r: f32| (lo - Vec2::new(r, r), hi + Vec2::new(r, r));
        let of = |pts: &[Vec2]| {
            let mut lo = Vec2::new(f32::INFINITY, f32::INFINITY);
            let mut hi = Vec2::new(f32::NEG_INFINITY, f32::NEG_INFINITY);
            for p in pts {
                lo = Vec2::new(lo.x.min(p.x), lo.y.min(p.y));
                hi = Vec2::new(hi.x.max(p.x), hi.y.max(p.y));
            }
            (lo, hi)
        };
        match self {
            // a square cap reaches width/2·√2 past an endpoint at worst
            Shape::Line { a, b, width, .. } => grow(of(&[*a, *b]), width * 0.75),
            Shape::Polyline { points, width, .. } => grow(of(points), width / 2.0),
            Shape::Circle {
                center,
                radius,
                width,
            } => grow((*center, *center), radius + width / 2.0),
            Shape::Disc { center, radius } => grow((*center, *center), *radius),
            Shape::Rect { min, max, .. } => of(&[*min, *max]),
            Shape::Polygon { points } => of(points),
        }
    }
}

/// Signed distance to a polygon (even-odd inside test).
fn polygon_sdf(points: &[Vec2], p: Vec2) -> f32 {
    let n = points.len();
    if n == 0 {
        return f32::INFINITY;
    }
    let mut d = (p - points[0]).length_sq();
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let (a, b) = (points[i], points[j]);
        let e = b - a;
        let w = p - a;
        let len2 = e.length_sq();
        let t = if len2 > 0.0 {
            (w.dot(e) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        d = d.min((w - e * t).length_sq());
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (b.x - a.x) * (p.y - a.y) / (b.y - a.y) {
            inside = !inside;
        }
        j = i;
    }
    let d = d.sqrt();
    if inside { -d } else { d }
}

/// A batch of small dots (particles): one draw however many there are.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Points {
    /// Centres, in layer units.
    pub positions: Vec<Vec2>,
    /// One colour for all, or one per point.
    pub colors: Vec<Color>,
    /// Diameter in layer units.
    pub size: f32,
}

impl Points {
    /// The colour of point `i`.
    pub fn color(&self, i: usize) -> Color {
        match self.colors.len() {
            0 => Color::Reset,
            1 => self.colors[0],
            _ => self.colors.get(i).copied().unwrap_or(Color::Reset),
        }
    }
}

/// How images are sampled when scaled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Sampling {
    /// Crisp pixels.
    #[default]
    Nearest,
    /// Smooth (bilinear) filtering.
    Linear,
}

/// A region of an image, in its pixels: x, y, width, height.
pub type ImageRect = (u32, u32, u32, u32);

/// What changed in an image since a given version (see [`Image::changes_since`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageChange {
    /// Nothing.
    None,
    /// Only this region.
    Region(ImageRect),
    /// Possibly everything (a new image, or the change log was trimmed).
    All,
}

/// The pixels of an [`Image`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImageData {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    version: u64,
    /// (version, region) of recent edits, oldest first.
    log: Vec<(u64, ImageRect)>,
}

const LOG_LEN: usize = 32;

impl ImageData {
    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }
    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }
    /// Tightly packed RGBA8 rows (straight alpha, sRGB).
    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }
    /// One pixel, or transparent outside the image.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        if x >= self.width || y >= self.height {
            return [0; 4];
        }
        let i = ((y * self.width + x) * 4) as usize;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }
    /// The current version.
    pub fn version(&self) -> u64 {
        self.version
    }
}

/// Edits to an image, applied by [`Image::edit`] as one new version.
pub struct ImageEdit<'a> {
    data: &'a mut ImageData,
    dirty: Option<(u32, u32, u32, u32)>,
}

impl ImageEdit<'_> {
    fn mark(&mut self, x0: u32, y0: u32, x1: u32, y1: u32) {
        self.dirty = Some(match self.dirty {
            None => (x0, y0, x1, y1),
            Some((a, b, c, d)) => (a.min(x0), b.min(y0), c.max(x1), d.max(y1)),
        });
    }

    /// Width in pixels.
    pub fn width(&self) -> u32 {
        self.data.width
    }
    /// Height in pixels.
    pub fn height(&self) -> u32 {
        self.data.height
    }
    /// Read a pixel.
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        self.data.pixel(x, y)
    }

    /// Set one pixel (ignored outside the image).
    pub fn set(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        if x >= self.data.width || y >= self.data.height {
            return;
        }
        let i = ((y * self.data.width + x) * 4) as usize;
        if self.data.rgba[i..i + 4] != rgba {
            self.data.rgba[i..i + 4].copy_from_slice(&rgba);
            self.mark(x, y, x + 1, y + 1);
        }
    }

    /// Fill a region (clipped to the image).
    pub fn fill(&mut self, (x, y, w, h): ImageRect, rgba: [u8; 4]) {
        let x1 = x.saturating_add(w).min(self.data.width);
        let y1 = y.saturating_add(h).min(self.data.height);
        for yy in y..y1 {
            for xx in x..x1 {
                self.set(xx, yy, rgba);
            }
        }
    }
}

struct ImageInner {
    id: u64,
    data: RwLock<ImageData>,
}

/// A shared, versioned RGBA image. Cloning shares the pixels. Every edit bumps the version
/// and records the region it touched, so a backend uploads only what changed since the
/// version it last saw (each backend tracks its own).
#[derive(Clone)]
pub struct Image(Arc<ImageInner>);

impl std::fmt::Debug for Image {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (w, h, v) = self.read(|d| (d.width, d.height, d.version));
        write!(f, "Image(#{} {w}x{h} v{v})", self.0.id)
    }
}

/// Images compare by identity: clones of one image are equal. (A drawn image's version is
/// recorded separately in `DrawCmd::Image`.)
impl PartialEq for Image {
    fn eq(&self, other: &Self) -> bool {
        self.0.id == other.0.id
    }
}

impl Image {
    /// A transparent `width`×`height` image.
    pub fn new(width: u32, height: u32) -> Image {
        Image::from_rgba(width, height, vec![0; (width * height * 4) as usize])
    }

    /// An image from tightly packed RGBA8 rows.
    ///
    /// # Panics
    /// If `rgba` isn't `width * height * 4` bytes.
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Image {
        assert_eq!(rgba.len(), (width * height * 4) as usize, "image data size");
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Image(Arc::new(ImageInner {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            data: RwLock::new(ImageData {
                width,
                height,
                rgba,
                version: 1,
                log: Vec::new(),
            }),
        }))
    }

    /// A process-unique id (backends key their textures on it).
    pub fn id(&self) -> u64 {
        self.0.id
    }

    /// (width, height).
    pub fn size(&self) -> (u32, u32) {
        self.read(|d| (d.width, d.height))
    }

    /// The current version (starts at 1; every edit that changes a pixel adds 1).
    pub fn version(&self) -> u64 {
        self.read(|d| d.version)
    }

    /// Read the pixels.
    pub fn read<R>(&self, f: impl FnOnce(&ImageData) -> R) -> R {
        f(&self.0.data.read().unwrap_or_else(|e| e.into_inner()))
    }

    /// Change pixels. All changes made in `f` become one new version (none if nothing
    /// changed).
    pub fn edit<R>(&self, f: impl FnOnce(&mut ImageEdit<'_>) -> R) -> R {
        let mut data = self.0.data.write().unwrap_or_else(|e| e.into_inner());
        let mut edit = ImageEdit {
            data: &mut data,
            dirty: None,
        };
        let r = f(&mut edit);
        if let Some((x0, y0, x1, y1)) = edit.dirty {
            data.version += 1;
            let v = data.version;
            data.log.push((v, (x0, y0, x1 - x0, y1 - y0)));
            if data.log.len() > LOG_LEN {
                data.log.remove(0);
            }
        }
        r
    }

    /// Set one pixel.
    pub fn set(&self, x: u32, y: u32, rgba: [u8; 4]) {
        self.edit(|e| e.set(x, y, rgba));
    }

    /// What changed after `version`: nothing, one region covering every edit since, or
    /// everything when the log no longer reaches back that far (or `version` is 0, meaning
    /// "never seen").
    pub fn changes_since(&self, version: u64) -> ImageChange {
        self.read(|d| {
            if version >= d.version {
                return ImageChange::None;
            }
            if version == 0 || d.log.first().is_none_or(|(v, _)| *v > version + 1) {
                return ImageChange::All;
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
                Some((a, b, c, e)) => ImageChange::Region((a, b, c - a, e - b)),
                None => ImageChange::None,
            }
        })
    }
}
