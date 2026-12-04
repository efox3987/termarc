//! Shapes and point batches on the GPU: every primitive is one instance of a quad whose
//! fragment shader evaluates its signed distance (see `shapes.wgsl`), so circles, lines and
//! rounded rects get exact anti-aliased edges at any zoom with no tessellation. Polygons and
//! polylines read their vertices from a shared buffer. One draw call per run of shapes.

use bytemuck::{Pod, Zeroable};
use termarc_core::{Color, Vec2};
use termarc_render::{Cap, DrawCmd, Layer, Shape};

use crate::cells::{Layout, PREMULTIPLIED};
use crate::device::Gpu;

/// Primitive kinds (`Prim::kind`).
pub mod kind {
    /// A segment with round ends (also discs and points).
    pub const CAPSULE: u32 = 0;
    /// A segment with square ends.
    pub const SQUARE_LINE: u32 = 1;
    /// A circle outline.
    pub const RING: u32 = 2;
    /// A (rounded) rectangle, filled or stroked.
    pub const RECT: u32 = 3;
    /// Joined segments from the vertex buffer.
    pub const POLYLINE: u32 = 4;
    /// A filled polygon from the vertex buffer.
    pub const POLYGON: u32 = 5;
}

/// One primitive as the shader sees it (112 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct Prim {
    /// Quad bounds in layer units: min.xy, max.xy.
    pub bounds: [f32; 4],
    /// Units → pixels: scale.xy, offset.zw.
    pub xf: [f32; 4],
    /// Clip rect in pixels: min.xy, max.xy.
    pub clip: [f32; 4],
    /// Kind-specific parameters.
    pub a: [f32; 4],
    /// Kind-specific parameters.
    pub b: [f32; 4],
    /// sRGB colour (0..1) and alpha.
    pub color: [f32; 4],
    /// `kind::*`.
    pub kind: u32,
    /// First vertex (polylines, polygons).
    pub vstart: u32,
    /// Vertex count.
    pub vcount: u32,
    /// Bit 0: closed polyline.
    pub flags: u32,
}

/// How a layer's units land on the target: `pixel = unit * scale + offset`, plus its clip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Pixels per unit.
    pub scale: Vec2,
    /// Pixel position of unit (0, 0).
    pub offset: Vec2,
    /// Clip rect in pixels: min, max.
    pub clip: (Vec2, Vec2),
}

impl Placement {
    /// Where `layer` draws in a frame laid out by `layout` (`grid` is the frame size).
    pub fn of(layer: &Layer, layout: &Layout, grid: termarc_core::Size) -> Placement {
        let cell = Vec2::new(layout.cell.0 as f32, layout.cell.1 as f32);
        let origin = Vec2::new(layout.origin.0 as f32, layout.origin.1 as f32);
        let s = layer.space;
        let scale = Vec2::new(cell.x / s.units_per_cell.x, cell.y / s.units_per_cell.y);
        let base = Vec2::new(
            layer.offset.x as f32 + s.origin.x,
            layer.offset.y as f32 + s.origin.y,
        );
        let offset = Vec2::new(origin.x + base.x * cell.x, origin.y + base.y * cell.y);
        let full = termarc_core::Rect::new(0, 0, i32::from(grid.w), i32::from(grid.h));
        let r = layer.clip.map_or(full, |c| c.intersect(&full));
        let clip = (
            Vec2::new(
                origin.x + r.x as f32 * cell.x,
                origin.y + r.y as f32 * cell.y,
            ),
            Vec2::new(
                origin.x + (r.x + r.w.max(0)) as f32 * cell.x,
                origin.y + (r.y + r.h.max(0)) as f32 * cell.y,
            ),
        );
        Placement {
            scale,
            offset,
            clip,
        }
    }

    /// One pixel in layer units (the anti-aliasing width), as the shader computes it.
    pub fn aa(&self) -> f32 {
        0.5 * (1.0 / self.scale.x + 1.0 / self.scale.y)
    }

    /// Layer units → pixels.
    pub fn to_px(&self, u: Vec2) -> Vec2 {
        Vec2::new(
            u.x * self.scale.x + self.offset.x,
            u.y * self.scale.y + self.offset.y,
        )
    }

    /// Pixels → layer units.
    pub fn to_units(&self, p: Vec2) -> Vec2 {
        Vec2::new(
            (p.x - self.offset.x) / self.scale.x,
            (p.y - self.offset.y) / self.scale.y,
        )
    }
}

fn srgb(c: Color, alpha: f32) -> [f32; 4] {
    let (r, g, b) = c.to_rgb().unwrap_or(crate::cells::DEFAULT_FG);
    [
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
        alpha,
    ]
}

/// The radius a point of diameter `size` is drawn with: at least half a pixel, so every
/// particle stays visible.
pub fn point_radius(size: f32, aa: f32) -> f32 {
    (size / 2.0).max(aa / 2.0)
}

/// Turn one shape into a primitive (vertices of polylines and polygons go to `verts`).
/// Returns `None` for shapes that can't draw anything (non-finite, empty).
pub fn shape_prim(
    shape: &Shape,
    color: Color,
    alpha: u8,
    at: &Placement,
    verts: &mut Vec<[f32; 2]>,
) -> Option<Prim> {
    let (lo, hi) = shape.bounds();
    let m = at.aa();
    let bounds = [lo.x - m, lo.y - m, hi.x + m, hi.y + m];
    if !bounds.iter().all(|v| v.is_finite()) {
        return None;
    }
    let mut p = Prim {
        bounds,
        xf: [at.scale.x, at.scale.y, at.offset.x, at.offset.y],
        clip: [at.clip.0.x, at.clip.0.y, at.clip.1.x, at.clip.1.y],
        color: srgb(color, f32::from(alpha) / 255.0),
        ..Default::default()
    };
    let mut push = |pts: &[Vec2]| {
        let start = verts.len() as u32;
        verts.extend(pts.iter().map(|v| [v.x, v.y]));
        (start, pts.len() as u32)
    };
    match shape {
        Shape::Line { a, b, width, cap } => {
            p.kind = match cap {
                Cap::Round => kind::CAPSULE,
                Cap::Square => kind::SQUARE_LINE,
            };
            p.a = [a.x, a.y, b.x, b.y];
            p.b[0] = width / 2.0;
        }
        Shape::Polyline {
            points,
            width,
            closed,
        } => {
            if points.is_empty() {
                return None;
            }
            p.kind = kind::POLYLINE;
            (p.vstart, p.vcount) = push(points);
            p.b[0] = width / 2.0;
            p.flags = u32::from(*closed);
        }
        Shape::Circle {
            center,
            radius,
            width,
        } => {
            p.kind = kind::RING;
            p.a = [center.x, center.y, 0.0, 0.0];
            p.b = [*radius, width / 2.0, 0.0, 0.0];
        }
        Shape::Disc { center, radius } => {
            p.kind = kind::CAPSULE;
            p.a = [center.x, center.y, center.x, center.y];
            p.b[0] = *radius;
        }
        Shape::Rect {
            min,
            max,
            radius,
            stroke,
        } => {
            p.kind = kind::RECT;
            p.a = [min.x, min.y, max.x, max.y];
            p.b = [*radius, stroke.unwrap_or(0.0).max(0.0), 0.0, 0.0];
        }
        Shape::Polygon { points } => {
            if points.len() < 3 {
                return None;
            }
            p.kind = kind::POLYGON;
            (p.vstart, p.vcount) = push(points);
        }
    }
    Some(p)
}

/// One point of a batch as a primitive (a disc).
pub fn point_prim(pos: Vec2, size: f32, color: Color, at: &Placement) -> Option<Prim> {
    let r = point_radius(size, at.aa());
    let m = r + at.aa();
    let bounds = [pos.x - m, pos.y - m, pos.x + m, pos.y + m];
    if !bounds.iter().all(|v| v.is_finite()) {
        return None;
    }
    Some(Prim {
        bounds,
        xf: [at.scale.x, at.scale.y, at.offset.x, at.offset.y],
        clip: [at.clip.0.x, at.clip.0.y, at.clip.1.x, at.clip.1.y],
        a: [pos.x, pos.y, pos.x, pos.y],
        b: [r, 0.0, 0.0, 0.0],
        color: srgb(color, 1.0),
        kind: kind::CAPSULE,
        ..Default::default()
    })
}

/// Append the primitives for one pixel command (shapes and points; images are drawn by the
/// image pass). Returns how many were added.
pub fn push_cmd(
    cmd: &DrawCmd,
    at: &Placement,
    prims: &mut Vec<Prim>,
    verts: &mut Vec<[f32; 2]>,
) -> usize {
    let before = prims.len();
    match cmd {
        DrawCmd::Shape {
            shape,
            color,
            alpha,
        } => {
            if *alpha > 0 {
                prims.extend(shape_prim(shape, *color, *alpha, at, verts));
            }
        }
        DrawCmd::Points(points) => {
            for (i, &pos) in points.positions.iter().enumerate() {
                prims.extend(point_prim(pos, points.size, points.color(i), at));
            }
        }
        _ => {}
    }
    prims.len() - before
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct TargetUniform {
    size: [f32; 2],
    _pad: [f32; 2],
}

/// GPU resources of the shape pass.
pub struct ShapePass {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    prims: wgpu::Buffer,
    verts: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    prim_cap: usize,
    vert_cap: usize,
}

fn storage_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

impl ShapePass {
    /// The pass, for targets of `format`.
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> ShapePass {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("shapes"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shapes.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("shapes"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                storage_entry(1),
                storage_entry(2),
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("shapes"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("shapes"),
            layout: Some(&pl),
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
        let uniform = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shapes target"),
            size: std::mem::size_of::<TargetUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let (prims, verts) = (Self::buffer(gpu, 64 * 112), Self::buffer(gpu, 64 * 8));
        let bind_group = Self::bind(gpu, &layout, &uniform, &prims, &verts);
        ShapePass {
            pipeline,
            layout,
            uniform,
            prims,
            verts,
            bind_group,
            prim_cap: 64,
            vert_cap: 64,
        }
    }

    fn buffer(gpu: &Gpu, bytes: usize) -> wgpu::Buffer {
        gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("shapes data"),
            size: bytes as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn bind(
        gpu: &Gpu,
        layout: &wgpu::BindGroupLayout,
        uniform: &wgpu::Buffer,
        prims: &wgpu::Buffer,
        verts: &wgpu::Buffer,
    ) -> wgpu::BindGroup {
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shapes"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: prims.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: verts.as_entire_binding(),
                },
            ],
        })
    }

    /// Upload this frame's primitives and vertices for a `target`-sized target.
    pub fn prepare(&mut self, gpu: &Gpu, target: (u32, u32), prims: &[Prim], verts: &[[f32; 2]]) {
        let mut rebind = false;
        if prims.len() > self.prim_cap {
            self.prim_cap = prims.len().next_power_of_two();
            self.prims = Self::buffer(gpu, self.prim_cap * std::mem::size_of::<Prim>());
            rebind = true;
        }
        if verts.len() > self.vert_cap {
            self.vert_cap = verts.len().next_power_of_two();
            self.verts = Self::buffer(gpu, self.vert_cap * 8);
            rebind = true;
        }
        if rebind {
            self.bind_group =
                Self::bind(gpu, &self.layout, &self.uniform, &self.prims, &self.verts);
        }
        if !prims.is_empty() {
            gpu.queue
                .write_buffer(&self.prims, 0, bytemuck::cast_slice(prims));
        }
        if !verts.is_empty() {
            gpu.queue
                .write_buffer(&self.verts, 0, bytemuck::cast_slice(verts));
        }
        let u = TargetUniform {
            size: [target.0 as f32, target.1 as f32],
            _pad: [0.0; 2],
        };
        gpu.queue
            .write_buffer(&self.uniform, 0, bytemuck::bytes_of(&u));
    }

    /// Draw primitives `range` (indices into the uploaded list).
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, range: std::ops::Range<u32>) {
        if range.is_empty() {
            return;
        }
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw(0..6, range);
    }
}
