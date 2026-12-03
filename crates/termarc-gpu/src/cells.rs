//! The cell pass: the frame's cell grid drawn by one full-screen shader.
//!
//! Each frame is rasterised to a [`CellBuffer`] by the shared rasteriser, diffed against the
//! previous one row by row, and only changed rows are uploaded (16 bytes per cell). One draw
//! call then shades every pixel from its cell, so the cost doesn't depend on how much is on
//! screen, and a frame that didn't change uploads nothing.

use bytemuck::{Pod, Zeroable};
use termarc_core::{Attrs, Color, Glyph};
use termarc_render::{CONTINUATION, CellBuffer};

use crate::device::{Gpu, Offscreen};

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
/// Second cell of a double-width glyph.
pub const FLAG_WIDE_RIGHT: u32 = 16;

/// One cell as the shader sees it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Pod, Zeroable)]
pub struct CellGpu {
    /// What to draw: 0 for nothing; otherwise a glyph code (see later phases).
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

/// Pack one cell. `next` is the cell to its right (for double-width glyphs).
pub fn pack(g: &Glyph, next: Option<&Glyph>) -> CellGpu {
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
        ' ' => 0,
        CONTINUATION => {
            flags |= FLAG_WIDE_RIGHT;
            0
        }
        c => {
            if next.is_some_and(|n| n.ch == CONTINUATION) {
                flags |= FLAG_WIDE_LEFT;
            }
            c as u32
        }
    };
    CellGpu {
        glyph,
        fg: resolve(g.fg, DEFAULT_FG),
        bg: g.bg.map_or(rgb_u32(DEFAULT_BG), |c| resolve(c, DEFAULT_BG)),
        flags,
    }
}

/// Pack a whole row.
pub fn pack_row(row: &[Glyph], out: &mut Vec<CellGpu>) {
    for (i, g) in row.iter().enumerate() {
        out.push(pack(g, row.get(i + 1)));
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
    _pad: u32,
}

/// Upload statistics of the last [`CellPass::prepare`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UploadStats {
    /// Rows written.
    pub rows: usize,
    /// Bytes written to the cell buffer.
    pub bytes: usize,
    /// Whether everything was re-uploaded (first frame, resize, invalidate).
    pub full: bool,
}

/// GPU resources of the cell pass, and the previous frame for diffing.
pub struct CellPass {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniforms: wgpu::Buffer,
    storage: Option<wgpu::Buffer>,
    bind_group: Option<wgpu::BindGroup>,
    capacity: usize,
    prev: Option<CellBuffer>,
    scratch: Vec<CellGpu>,
    last: UploadStats,
}

impl CellPass {
    /// Build the pipeline for targets of `format`.
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> CellPass {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("cells"),
            source: wgpu::ShaderSource::Wgsl(include_str!("cells.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("cells"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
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
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cells uniforms"),
            size: std::mem::size_of::<Uniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        CellPass {
            pipeline,
            layout,
            uniforms,
            storage: None,
            bind_group: None,
            capacity: 0,
            prev: None,
            scratch: Vec::new(),
            last: UploadStats::default(),
        }
    }

    /// Forget the previous frame: the next `prepare` uploads everything.
    pub fn invalidate(&mut self) {
        self.prev = None;
    }

    /// What the last `prepare` uploaded.
    pub fn last_upload(&self) -> UploadStats {
        self.last
    }

    /// Upload what changed since the last frame, and the layout.
    pub fn prepare(&mut self, gpu: &Gpu, buf: &CellBuffer, layout: Layout) {
        let size = buf.size();
        let cells = size.area().max(1);
        if cells > self.capacity {
            let capacity = cells.next_power_of_two();
            let storage = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("cells"),
                size: (capacity * std::mem::size_of::<CellGpu>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            self.bind_group = Some(gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cells"),
                layout: &self.layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: self.uniforms.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: storage.as_entire_binding(),
                    },
                ],
            }));
            self.storage = Some(storage);
            self.capacity = capacity;
            self.prev = None;
        }
        let storage = self.storage.as_ref().expect("allocated above");
        let full = self.prev.as_ref().is_none_or(|p| p.size() != size);
        let row_bytes = usize::from(size.w) * std::mem::size_of::<CellGpu>();
        let mut stats = UploadStats {
            full,
            ..Default::default()
        };
        // runs of consecutive changed rows go up in one write
        let mut y = 0;
        while y < size.h {
            let changed =
                |y: u16| full || self.prev.as_ref().is_some_and(|p| p.row(y) != buf.row(y));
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
                pack_row(buf.row(r), &mut self.scratch);
            }
            gpu.queue.write_buffer(
                storage,
                (usize::from(start) * row_bytes) as u64,
                bytemuck::cast_slice(&self.scratch),
            );
            stats.rows += usize::from(y - start);
            stats.bytes += self.scratch.len() * std::mem::size_of::<CellGpu>();
        }
        let u = Uniforms {
            cell: [layout.cell.0 as f32, layout.cell.1 as f32],
            origin: [layout.origin.0 as f32, layout.origin.1 as f32],
            grid: [u32::from(size.w), u32::from(size.h)],
            margin: rgb_u32(DEFAULT_BG),
            _pad: 0,
        };
        gpu.queue
            .write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&u));
        match &mut self.prev {
            Some(p) if p.size() == size => p.clone_from(buf),
            _ => self.prev = Some(buf.clone()),
        }
        self.last = stats;
    }

    /// Record the draw.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        if let Some(bg) = &self.bind_group {
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, bg, &[]);
            pass.draw(0..3, 0..1);
        }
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

/// Render a cell buffer offscreen and read the pixels back (tests and screenshots).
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
