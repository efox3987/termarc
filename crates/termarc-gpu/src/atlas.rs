//! Glyph atlases and the glyph cache.
//!
//! Glyphs are rasterised lazily, the first time a frame uses them, into cell-sized boxes
//! packed into two atlases: R8 coverage for ordinary glyphs and sRGB RGBA for colour glyphs
//! (emoji). Each atlas keeps a CPU copy, which the GPU texture mirrors (only the changed
//! region is uploaded) and the CPU reference renderer samples.
//!
//! A cell refers to its glyph by a 32-bit code holding the slot's atlas position, so the
//! shader needs no lookup table:
//!
//! | bits  | meaning                                  |
//! |-------|------------------------------------------|
//! | 0–12  | slot x in the atlas                      |
//! | 13–25 | slot y in the atlas                      |
//! | 29    | [`GLYPH_ATLAS`]: an atlas glyph          |
//! | 30    | [`GLYPH_COLOUR`]: in the colour atlas    |
//! | 31    | [`GLYPH_PROCEDURAL`]: drawn by the shader |
//!
//! Code 0 draws nothing. When an atlas fills it doubles (up to the device limit); when it
//! can't grow, the cache is flushed and the frame repacked from scratch, so a flush is only
//! ever seen by the frame that caused it.

use std::collections::HashMap;

use etagere::{BucketedAtlasAllocator, size2};

use crate::device::Gpu;
use crate::font::{FaceStyle, Fonts, Raster};

/// Code bit: the glyph lives in an atlas.
pub const GLYPH_ATLAS: u32 = 1 << 29;
/// Code bit: the glyph lives in the colour atlas.
pub const GLYPH_COLOUR: u32 = 1 << 30;
/// Code bit: the glyph is drawn procedurally by the shader.
pub const GLYPH_PROCEDURAL: u32 = 1 << 31;
/// Largest atlas coordinate a code can hold.
pub const MAX_ATLAS: u32 = 1 << 13;

/// The atlas position of an atlas code.
pub fn slot(code: u32) -> (u32, u32) {
    (code & 0x1fff, (code >> 13) & 0x1fff)
}

/// One atlas: an allocator plus the CPU copy of its pixels.
pub struct Atlas {
    alloc: BucketedAtlasAllocator,
    size: u32,
    bpp: u32,
    pixels: Vec<u8>,
    /// Region changed since the last upload: x0, y0, x1, y1 (exclusive).
    dirty: Option<(u32, u32, u32, u32)>,
    /// The texture must be recreated (first use, growth, clear).
    resized: bool,
}

impl std::fmt::Debug for Atlas {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Atlas({0}x{0}, {1} bpp)", self.size, self.bpp)
    }
}

impl Atlas {
    /// An empty `size`×`size` atlas with `bpp` bytes per pixel.
    pub fn new(size: u32, bpp: u32) -> Atlas {
        Atlas {
            alloc: BucketedAtlasAllocator::new(size2(size as i32, size as i32)),
            size,
            bpp,
            pixels: vec![0; (size * size * bpp) as usize],
            dirty: None,
            resized: true,
        }
    }

    /// Side length in pixels.
    pub fn size(&self) -> u32 {
        self.size
    }

    /// Bytes per pixel.
    pub fn bpp(&self) -> u32 {
        self.bpp
    }

    /// One pixel's bytes.
    pub fn pixel(&self, x: u32, y: u32) -> &[u8] {
        let i = ((y * self.size + x) * self.bpp) as usize;
        &self.pixels[i..i + self.bpp as usize]
    }

    /// Copy `r` into a free slot, returning its top-left.
    pub fn insert(&mut self, r: &Raster) -> Option<(u32, u32)> {
        let a = self.alloc.allocate(size2(r.w as i32, r.h as i32))?;
        let (x0, y0) = (a.rectangle.min.x as u32, a.rectangle.min.y as u32);
        let row = (r.w * self.bpp) as usize;
        for y in 0..r.h {
            let d = (((y0 + y) * self.size + x0) * self.bpp) as usize;
            let s = y as usize * row;
            self.pixels[d..d + row].copy_from_slice(&r.data[s..s + row]);
        }
        let (x1, y1) = (x0 + r.w, y0 + r.h);
        self.dirty = Some(match self.dirty {
            None => (x0, y0, x1, y1),
            Some((a, b, c, d)) => (a.min(x0), b.min(y0), c.max(x1), d.max(y1)),
        });
        Some((x0, y0))
    }

    /// Double the side length (keeping every slot where it is), if that stays within `max`.
    pub fn grow(&mut self, max: u32) -> bool {
        let new = self.size * 2;
        if new > max {
            return false;
        }
        let mut pixels = vec![0; (new * new * self.bpp) as usize];
        let row = (self.size * self.bpp) as usize;
        for y in 0..self.size as usize {
            let d = y * (new * self.bpp) as usize;
            pixels[d..d + row].copy_from_slice(&self.pixels[y * row..(y + 1) * row]);
        }
        self.alloc.grow(size2(new as i32, new as i32));
        self.pixels = pixels;
        self.size = new;
        self.resized = true;
        true
    }

    /// Free every slot.
    pub fn clear(&mut self) {
        self.alloc.clear();
        self.pixels.fill(0);
        self.dirty = None;
        self.resized = true;
    }

    /// Take the region to upload: `None` if nothing changed, the whole atlas if resized.
    pub fn take_dirty(&mut self) -> Option<(u32, u32, u32, u32)> {
        if std::mem::take(&mut self.resized) {
            self.dirty = None;
            return Some((0, 0, self.size, self.size));
        }
        self.dirty.take()
    }
}

/// What a glyph is: a character, its face, and whether it spans two cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct GlyphKey {
    /// The character.
    pub ch: char,
    /// Bold / italic.
    pub style: FaceStyle,
    /// Double width.
    pub wide: bool,
}

/// Fonts, both atlases and the cache of rasterised glyphs, for one cell size.
pub struct Glyphs {
    /// The fonts glyphs are rasterised from.
    pub fonts: Fonts,
    /// Coverage atlas (R8).
    pub mask: Atlas,
    /// Colour atlas (sRGB RGBA8).
    pub colour: Atlas,
    map: HashMap<GlyphKey, u32>,
    px: f32,
    cell: (u32, u32),
    max: u32,
    flushed: bool,
    flushes: u64,
}

impl std::fmt::Debug for Glyphs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Glyphs")
            .field("cached", &self.map.len())
            .field("mask", &self.mask)
            .field("colour", &self.colour)
            .finish()
    }
}

impl Glyphs {
    /// A cache drawing `px`-pixel glyphs into `cell`-sized boxes, with atlases at most `max`
    /// pixels on a side.
    pub fn new(fonts: Fonts, px: f32, cell: (u32, u32), max: u32) -> Glyphs {
        let max = max.min(MAX_ATLAS);
        Glyphs {
            fonts,
            mask: Atlas::new(512.min(max), 1),
            colour: Atlas::new(256.min(max), 4),
            map: HashMap::new(),
            px,
            cell,
            max,
            flushed: false,
            flushes: 0,
        }
    }

    /// Change the glyph size or cell box. Everything is re-rasterised on demand.
    pub fn configure(&mut self, px: f32, cell: (u32, u32)) {
        if (px, cell) != (self.px, self.cell) {
            self.px = px;
            self.cell = cell;
            self.flush();
        }
    }

    /// Cap the atlases' side length (tests use this to force growth and flushes). Atlases
    /// already bigger than the cap are rebuilt at the cap, which flushes the cache.
    pub fn set_atlas_limit(&mut self, max: u32) {
        self.max = max.min(MAX_ATLAS);
        if self.mask.size() > self.max || self.colour.size() > self.max {
            self.mask = Atlas::new(self.mask.size().min(self.max), 1);
            self.colour = Atlas::new(self.colour.size().min(self.max), 4);
            self.flush();
        }
    }

    /// The current cell box.
    pub fn cell(&self) -> (u32, u32) {
        self.cell
    }

    /// Glyphs currently cached.
    pub fn len(&self) -> usize {
        self.map.len()
    }

    /// Whether nothing is cached.
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    /// How many times the cache has been flushed.
    pub fn flushes(&self) -> u64 {
        self.flushes
    }

    fn flush(&mut self) {
        self.map.clear();
        self.mask.clear();
        self.colour.clear();
        self.flushed = true;
        self.flushes += 1;
    }

    /// Whether the cache was flushed since the last call: codes handed out before then are
    /// stale, so the caller must repack everything.
    pub fn take_flushed(&mut self) -> bool {
        std::mem::take(&mut self.flushed)
    }

    /// The code for `key`, rasterising it on first use.
    pub fn code(&mut self, key: GlyphKey) -> u32 {
        if key.ch == ' ' {
            return 0;
        }
        if crate::procedural::is_procedural(key.ch) {
            return GLYPH_PROCEDURAL | key.ch as u32;
        }
        if let Some(&c) = self.map.get(&key) {
            return c;
        }
        let w = self.cell.0 * if key.wide { 2 } else { 1 };
        let r = self
            .fonts
            .rasterize(key.ch, key.style, self.px, w, self.cell.1);
        let code = if r.data.iter().all(|&b| b == 0) {
            0 // no ink (e.g. a blank glyph clipped away): nothing to store
        } else {
            self.store(&r)
        };
        self.map.insert(key, code);
        code
    }

    fn store(&mut self, r: &Raster) -> u32 {
        for _ in 0..2 {
            let max = self.max;
            let atlas = if r.colour {
                &mut self.colour
            } else {
                &mut self.mask
            };
            loop {
                if let Some((x, y)) = atlas.insert(r) {
                    let colour = if r.colour { GLYPH_COLOUR } else { 0 };
                    return GLYPH_ATLAS | colour | x | (y << 13);
                }
                if !atlas.grow(max) {
                    break;
                }
            }
            self.flush();
        }
        0 // bigger than the largest atlas
    }
}

/// The GPU side of both atlases.
pub struct AtlasTextures {
    /// Coverage atlas view.
    pub mask: wgpu::TextureView,
    /// Colour atlas view.
    pub colour: wgpu::TextureView,
    mask_tex: wgpu::Texture,
    colour_tex: wgpu::Texture,
    /// Bumped whenever a texture is recreated (bind groups must be rebuilt).
    pub generation: u64,
}

fn make(gpu: &Gpu, size: u32, format: wgpu::TextureFormat, label: &str) -> wgpu::Texture {
    gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    })
}

const MASK_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;
const COLOUR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

impl AtlasTextures {
    /// Textures matching the atlases' current sizes (contents uploaded by `sync`).
    pub fn new(gpu: &Gpu, glyphs: &Glyphs) -> AtlasTextures {
        let mask_tex = make(gpu, glyphs.mask.size(), MASK_FORMAT, "glyph mask atlas");
        let colour_tex = make(
            gpu,
            glyphs.colour.size(),
            COLOUR_FORMAT,
            "glyph colour atlas",
        );
        AtlasTextures {
            mask: mask_tex.create_view(&Default::default()),
            colour: colour_tex.create_view(&Default::default()),
            mask_tex,
            colour_tex,
            generation: 0,
        }
    }

    /// Upload whatever changed in the atlases, recreating textures that grew.
    /// Returns the number of bytes uploaded.
    pub fn sync(&mut self, gpu: &Gpu, glyphs: &mut Glyphs) -> usize {
        let mut bytes = 0;
        for colour in [false, true] {
            let (atlas, tex, view, format) = if colour {
                (
                    &mut glyphs.colour,
                    &mut self.colour_tex,
                    &mut self.colour,
                    COLOUR_FORMAT,
                )
            } else {
                (
                    &mut glyphs.mask,
                    &mut self.mask_tex,
                    &mut self.mask,
                    MASK_FORMAT,
                )
            };
            let Some((x0, y0, x1, y1)) = atlas.take_dirty() else {
                continue;
            };
            if tex.width() != atlas.size() {
                *tex = make(gpu, atlas.size(), format, "glyph atlas");
                *view = tex.create_view(&Default::default());
                self.generation += 1;
            }
            let bpp = atlas.bpp();
            let offset = ((y0 * atlas.size() + x0) * bpp) as usize;
            let end = (((y1 - 1) * atlas.size() + x1) * bpp) as usize;
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: tex,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x: x0, y: y0, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &atlas.pixels[offset..end],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(atlas.size() * bpp),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: x1 - x0,
                    height: y1 - y0,
                    depth_or_array_layers: 1,
                },
            );
            bytes += ((x1 - x0) * (y1 - y0) * bpp) as usize;
        }
        bytes
    }
}
