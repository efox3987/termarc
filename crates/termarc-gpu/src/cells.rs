//! The cell pass: the frame's cell grid drawn by one full-screen shader.
//!
//! Each frame is rasterised to a [`CellBuffer`] by the shared rasteriser, diffed against the
//! previous one row by row, and only changed rows are uploaded (16 bytes per cell). One draw
//! call then shades every pixel from its cell, so the cost doesn't depend on how much is on
//! screen, and a frame that didn't change uploads nothing. Glyphs come from the atlases in
//! [`crate::atlas`], rasterised the first time a frame uses them.

use bytemuck::{Pod, Zeroable};
use termarc_core::{Attrs, Color, Glyph};
use termarc_render::{CONTINUATION, CellBuffer};

use crate::atlas::{AtlasTextures, GlyphKey, Glyphs};
use crate::device::{Gpu, Offscreen};
use crate::font::{FaceStyle, Fonts};

/// Default foreground for `Color::Reset` (same as the SVG exporter's).
pub const DEFAULT_FG: (u8, u8, u8) = (204, 204, 204);
/// Default background for `Color::Reset` (same as the SVG exporter's).
pub const DEFAULT_BG: (u8, u8, u8) = (12, 12, 16);

/// Swap foreground and background.
pub const FLAG_REVERSE: u32 = 1;
/// Draw the foreground faded toward the background.
pub const FLAG_DIM: u32 = 2;
/// Underline.
pub const FLAG_UNDERLINE: u32 = 4;
/// First cell of a double-width glyph.
pub const FLAG_WIDE_LEFT: u32 = 8;
/// Second cell of a double-width glyph (it shows the right half of the left cell's glyph).
pub const FLAG_WIDE_RIGHT: u32 = 16;
/// The cell has no background of its own (`None` or `Color::Reset`): see-through in
/// transparent bands.
pub const FLAG_NO_BG: u32 = 32;

/// Exponent of the coverage curve `1 - (1 - a)^k`: blending in linear space makes thin
/// strokes look washed out, so coverage is lifted slightly.
pub const TEXT_CONTRAST: f32 = 1.3;

/// One cell as the shader sees it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct CellGpu {
    /// What to draw: 0 for nothing, otherwise a glyph code (see [`crate::atlas`]).
    pub glyph: u32,
    /// Foreground, 0xRRGGBB sRGB.
    pub fg: u32,
    /// Background, 0xRRGGBB sRGB.
    pub bg: u32,
    /// `FLAG_*` bits.
    pub flags: u32,
}

fn rgb_u32((r, g, b): (u8, u8, u8)) -> u32 {
    (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)
}

/// A colour as 0xRRGGBB, with `Reset` meaning `default`.
pub fn resolve(c: Color, default: (u8, u8, u8)) -> u32 {
    rgb_u32(c.to_rgb().unwrap_or(default))
}

/// Pack one row, resolving glyphs through `glyphs`.
pub fn pack_row(row: &[Glyph], glyphs: &mut Glyphs, out: &mut Vec<CellGpu>) {
    let mut left = CellGpu::default();
    for (i, g) in row.iter().enumerate() {
        let mut flags = 0;
        if g.attrs.contains(Attrs::REVERSE) {
            flags |= FLAG_REVERSE;
        }
        // bold wins over dim, as on the terminal backend
        if g.attrs.contains(Attrs::DIM) && !g.attrs.contains(Attrs::BOLD) {
            flags |= FLAG_DIM;
        }
        if g.attrs.contains(Attrs::UNDERLINE) {
            flags |= FLAG_UNDERLINE;
        }
        let glyph = match g.ch {
            CONTINUATION => {
                if left.flags & FLAG_WIDE_LEFT != 0 {
                    flags |= FLAG_WIDE_RIGHT;
                    left.glyph
                } else {
                    0
                }
            }
            ch => {
                let wide = row.get(i + 1).is_some_and(|n| n.ch == CONTINUATION);
                if wide {
                    flags |= FLAG_WIDE_LEFT;
                }
                glyphs.code(GlyphKey {
                    ch,
                    style: FaceStyle {
                        bold: g.attrs.contains(Attrs::BOLD),
                        italic: g.attrs.contains(Attrs::ITALIC),
                    },
                    wide,
                })
            }
        };
        // the default background (cleared cells) shows whatever is beneath in a
        // transparent band; an explicit colour stays opaque
        if matches!(g.bg, None | Some(Color::Reset)) {
            flags |= FLAG_NO_BG;
        }
        let cell = CellGpu {
            glyph,
            fg: resolve(g.fg, DEFAULT_FG),
            bg: g.bg.map_or(rgb_u32(DEFAULT_BG), |c| resolve(c, DEFAULT_BG)),
            flags,
        };
        out.push(cell);
        left = cell;
    }
}

/// Where and how big the grid is in the target.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    /// Cell size in physical pixels.
    pub cell: (u32, u32),
    /// Top-left of the grid in pixels.
    pub origin: (u32, u32),
    /// Target size in pixels.
    pub target: (u32, u32),
}

impl Layout {
    /// The grid centred in a `target`-sized area.
    pub fn centred(cells: termarc_core::Size, cell: (u32, u32), target: (u32, u32)) -> Layout {
        let gw = u32::from(cells.w) * cell.0;
        let gh = u32::from(cells.h) * cell.1;
        Layout {
            cell,
            origin: (
                target.0.saturating_sub(gw) / 2,
                target.1.saturating_sub(gh) / 2,
            ),
            target,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Uniforms {
    cell: [f32; 2],
    origin: [f32; 2],
    grid: [u32; 2],
    margin: u32,
    contrast: f32,
    /// 1: cells without a background are transparent (bands above the bottom one).
    transparent: u32,
    _pad: [u32; 3],
}

/// Upload statistics of the last [`CellPass::prepare`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UploadStats {
    /// Rows written.
    pub rows: usize,
    /// Bytes written to the cell buffer.
    pub bytes: usize,
    /// Bytes written to the glyph atlases.
    pub atlas_bytes: usize,
    /// Whether everything was re-uploaded (first frame, resize, invalidate, atlas flush).
    pub full: bool,
}

/// One band's cell buffer on the GPU, and its previous frame for diffing.
struct Band {
    uniforms: wgpu::Buffer,
    storage: Option<wgpu::Buffer>,
    bind_group: Option<wgpu::BindGroup>,
    bound_generation: u64,
    capacity: usize,
    prev: Option<CellBuffer>,
    last: UploadStats,
}

impl Band {
    fn new(gpu: &Gpu) -> Band {
        Band {
            uniforms: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("cells uniforms"),
                size: std::mem::size_of::<Uniforms>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            storage: None,
            bind_group: None,
            bound_generation: u64::MAX,
            capacity: 0,
            prev: None,
            last: UploadStats::default(),
        }
    }
}

/// The cell renderer: pipeline, glyph cache and atlases, shared by any number of cell
/// *bands* (runs of cell layers between pixel layers, see [`crate::frame`]); each band keeps
/// its own GPU buffer and diff state. The single-band methods (`prepare`, `draw`,
/// `render_to`) use band 0.
pub struct CellPass {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    bands: Vec<Band>,
    glyphs: Glyphs,
    textures: AtlasTextures,
    font_px: f32,
    scratch: Vec<CellGpu>,
}

fn entry(binding: u32, ty: wgpu::BindingType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty,
        count: None,
    }
}

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    entry(
        binding,
        wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
    )
}

/// Premultiplied-alpha blending (every pass writes premultiplied colour).
pub const PREMULTIPLIED: wgpu::BlendState = wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING;

impl CellPass {
    /// A pass for targets of `format`, drawing glyphs from `fonts` at `font_px` pixels per em.
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat, fonts: Fonts, font_px: f32) -> CellPass {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cells"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("cells.wgsl"), include_str!("procedural.wgsl")).into(),
            ),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cells"),
            entries: &[
                entry(
                    0,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                entry(
                    1,
                    wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                ),
                texture_entry(2),
                texture_entry(3),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("cells"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("cells"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(PREMULTIPLIED),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let max = device.limits().max_texture_dimension_2d;
        let glyphs = Glyphs::new(fonts, font_px, (1, 1), max);
        let textures = AtlasTextures::new(gpu, &glyphs);
        CellPass {
            pipeline,
            layout,
            bands: vec![Band::new(gpu)],
            glyphs,
            textures,
            font_px,
            scratch: Vec::new(),
        }
    }

    /// Change the glyph size (pixels per em). Glyphs are re-rasterised on demand.
    pub fn set_font_px(&mut self, px: f32) {
        self.font_px = px;
    }

    /// The glyph cache (the CPU reference samples the same atlases).
    pub fn glyphs(&mut self) -> &mut Glyphs {
        &mut self.glyphs
    }

    /// Forget every band's previous frame: the next `prepare` uploads everything.
    pub fn invalidate(&mut self) {
        for b in &mut self.bands {
            b.prev = None;
        }
    }

    /// What the last `prepare` of band 0 uploaded.
    pub fn last_upload(&self) -> UploadStats {
        self.bands[0].last
    }

    fn ensure_band(&mut self, gpu: &Gpu, band: usize) {
        while self.bands.len() <= band {
            self.bands.push(Band::new(gpu));
        }
    }

    fn ensure_capacity(&mut self, gpu: &Gpu, band: usize, cells: usize) {
        let b = &mut self.bands[band];
        if cells > b.capacity {
            let capacity = cells.next_power_of_two();
            b.storage = Some(gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("cells"),
                size: (capacity * std::mem::size_of::<CellGpu>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }));
            b.capacity = capacity;
            b.prev = None;
            b.bind_group = None;
        }
    }

    fn ensure_bind_group(&mut self, gpu: &Gpu, band: usize) {
        let generation = self.textures.generation;
        let b = &mut self.bands[band];
        if b.bind_group.is_some() && b.bound_generation == generation {
            return;
        }
        let storage = b.storage.as_ref().expect("allocated before binding");
        b.bind_group = Some(gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cells"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: b.uniforms.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: storage.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&self.textures.mask),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&self.textures.colour),
                },
            ],
        }));
        b.bound_generation = generation;
    }

    /// Upload rows of `band` that changed since its last frame (all of them if `full`).
    fn upload_rows(&mut self, gpu: &Gpu, band: usize, buf: &CellBuffer, full: bool) -> UploadStats {
        let size = buf.size();
        let b = &self.bands[band];
        let storage = b.storage.as_ref().expect("allocated above");
        let row_bytes = usize::from(size.w) * std::mem::size_of::<CellGpu>();
        let mut stats = UploadStats {
            full,
            ..Default::default()
        };
        let prev = b.prev.as_ref();
        let changed = |y: u16| full || prev.is_some_and(|p| p.row(y) != buf.row(y));
        // runs of consecutive changed rows go up in one write
        let mut y = 0;
        while y < size.h {
            if !changed(y) {
                y += 1;
                continue;
            }
            let start = y;
            while y < size.h && changed(y) {
                y += 1;
            }
            self.scratch.clear();
            for r in start..y {
                pack_row(buf.row(r), &mut self.glyphs, &mut self.scratch);
            }
            gpu.queue.write_buffer(
                storage,
                (usize::from(start) * row_bytes) as u64,
                bytemuck::cast_slice(&self.scratch),
            );
            stats.rows += usize::from(y - start);
            stats.bytes += self.scratch.len() * std::mem::size_of::<CellGpu>();
        }
        stats
    }

    /// Glyph-cache flushes so far. If this changes while a frame's bands are being prepared,
    /// bands prepared earlier hold stale glyph codes and must be prepared again.
    pub fn flushes(&self) -> u64 {
        self.glyphs.flushes()
    }

    /// Prepare `band` to show `buf`: upload changed rows, new glyphs and the layout.
    /// `transparent` makes cells without a background see-through (for bands drawn over
    /// pixel graphics).
    pub fn prepare_band(
        &mut self,
        gpu: &Gpu,
        band: usize,
        buf: &CellBuffer,
        layout: Layout,
        transparent: bool,
    ) {
        let size = buf.size();
        self.ensure_band(gpu, band);
        self.ensure_capacity(gpu, band, size.area().max(1));
        self.glyphs.configure(self.font_px, layout.cell);
        if self.glyphs.take_flushed() {
            self.invalidate();
        }
        let b = &self.bands[band];
        let mut full = b.prev.as_ref().is_none_or(|p| p.size() != size);
        let mut stats = self.upload_rows(gpu, band, buf, full);
        if self.glyphs.take_flushed() {
            // the atlas filled up mid-band: codes packed earlier are stale, so repack it all
            self.invalidate();
            full = true;
            stats = self.upload_rows(gpu, band, buf, full);
        }
        stats.full = full;
        stats.atlas_bytes = self.textures.sync(gpu, &mut self.glyphs);
        self.ensure_bind_group(gpu, band);
        let u = Uniforms {
            cell: [layout.cell.0 as f32, layout.cell.1 as f32],
            origin: [layout.origin.0 as f32, layout.origin.1 as f32],
            grid: [u32::from(size.w), u32::from(size.h)],
            margin: rgb_u32(DEFAULT_BG),
            contrast: TEXT_CONTRAST,
            transparent: u32::from(transparent),
            _pad: [0; 3],
        };
        let b = &mut self.bands[band];
        gpu.queue
            .write_buffer(&b.uniforms, 0, bytemuck::bytes_of(&u));
        match &mut b.prev {
            Some(p) if p.size() == size => p.clone_from(buf),
            _ => b.prev = Some(buf.clone()),
        }
        b.last = stats;
    }

    /// Record `band`'s draw.
    pub fn draw_band(&self, band: usize, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(bg) = self.bands.get(band).and_then(|b| b.bind_group.as_ref()) {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, bg, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    /// Upload what changed since the last frame, new glyphs, and the layout (band 0, opaque).
    pub fn prepare(&mut self, gpu: &Gpu, buf: &CellBuffer, layout: Layout) {
        self.prepare_band(gpu, 0, buf, layout, false);
    }

    /// Record the draw (band 0).
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        self.draw_band(0, pass);
    }

    /// Render `buf` into `target` (a whole frame: prepare, draw, submit).
    pub fn render_to(
        &mut self,
        gpu: &Gpu,
        buf: &CellBuffer,
        layout: Layout,
        target: &wgpu::TextureView,
    ) {
        self.prepare(gpu, buf, layout);
        let mut enc = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("cells"),
            });
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("cells"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            self.draw(&mut pass);
        }
        gpu.queue.submit([enc.finish()]);
    }
}

/// Render a cell buffer offscreen, filling the target exactly, and read the pixels back
/// (tests and screenshots).
pub fn render_offscreen(
    gpu: &Gpu,
    pass: &mut CellPass,
    buf: &CellBuffer,
    cell: (u32, u32),
) -> Vec<u8> {
    let size = buf.size();
    let target = Offscreen::new(gpu, u32::from(size.w) * cell.0, u32::from(size.h) * cell.1);
    let layout = Layout::centred(size, cell, (target.width, target.height));
    pass.render_to(gpu, buf, layout, &target.view);
    target.read(gpu)
}
