//! Mesh scenes on the GPU (`DrawCmd::Scene3D`).
//!
//! Each scene renders into its own linear colour target and depth target, in a pass
//! recorded before the frame's main pass. The colour target is `Rgba16Float`, with depth
//! `Depth32Float`, a less-than test, and back faces culled. The scene's pixels are then
//! copied into the frame at their place in the draw order.
//!
//! Meshes and textures are uploaded once and cached by id. A cache entry is freed after 120
//! frames unused.
//!
//! The pixel grid is the scene's destination box: pixel centres inside it, unclamped by
//! the screen. The CPU twin in `reference.rs` uses the same grid, so the two agree.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use termarc_core::Vec2;
use termarc_render::mesh::{Mesh, MeshTexture, Scene3D, Shading};

use crate::device::Gpu;
use crate::shapes::Placement;

const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Globals {
    view_proj: [f32; 16],
    eye: [f32; 4],
    to_sun: [f32; 4],
    sun: [f32; 4],
    ambient: [f32; 4],
    fog: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct GVertex {
    pos: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct GInstance {
    model: [f32; 16],
    normal: [f32; 12],
    color: [f32; 4],
    flags: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Comp {
    grid: [f32; 4],
    clip: [f32; 4],
    dest: [f32; 4],
}

/// The scene's pixel grid in target pixels: pixel centres inside the destination box, not
/// clamped to the target. Returns (x0, y0, width, height), or `None` if empty.
pub fn scene_grid(at: &Placement, dest: (Vec2, Vec2)) -> Option<(i32, i32, u32, u32)> {
    let (lo, hi) = crate::gridview::dest_px(at, dest);
    let x0 = (lo.x - 0.5).ceil();
    let x1 = (hi.x - 0.5).ceil();
    let y0 = (lo.y - 0.5).ceil();
    let y1 = (hi.y - 0.5).ceil();
    let (w, h) = (x1 - x0, y1 - y0);
    if !(w >= 1.0 && h >= 1.0) || w > 8192.0 || h > 8192.0 {
        return None;
    }
    Some((x0 as i32, y0 as i32, w as u32, h as u32))
}

struct GpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    count: u32,
    used: u64,
}

struct GpuTex {
    group: wgpu::BindGroup,
    used: u64,
}

struct Draw {
    mesh: u64,
    tex: u64,
    first: u32,
    count: u32,
}

struct Slot {
    size: (u32, u32),
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    comp: wgpu::Buffer,
    comp_group: wgpu::BindGroup,
    instances: wgpu::Buffer,
    instance_cap: usize,
    draws: Vec<Draw>,
    clear: wgpu::Color,
    live: bool,
}

/// What the last frame did for mesh scenes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MeshUploads {
    /// Scenes drawn.
    pub scenes: usize,
    /// Instances drawn.
    pub instances: usize,
    /// Triangles submitted.
    pub triangles: usize,
    /// Mesh bytes uploaded.
    pub mesh_bytes: usize,
    /// Texture bytes uploaded.
    pub texture_bytes: usize,
}

/// GPU resources of the mesh pass.
pub struct MeshPass {
    pipeline: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    globals_layout: wgpu::BindGroupLayout,
    tex_layout: wgpu::BindGroupLayout,
    comp_layout: wgpu::BindGroupLayout,
    meshes: HashMap<u64, GpuMesh>,
    textures: HashMap<u64, GpuTex>,
    /// Id 0: the 1×1 white texture for untextured materials.
    slots: Vec<Slot>,
    frame: u64,
}

fn uniform_entry(binding: u32, vis: wgpu::ShaderStages) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: vis,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: false },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn vertex_attrs(base: u32, n: u32, offset: u64) -> Vec<wgpu::VertexAttribute> {
    (0..n)
        .map(|i| wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x4,
            offset: offset + u64::from(i) * 16,
            shader_location: base + i,
        })
        .collect()
}

impl MeshPass {
    /// The pass, compositing into targets of `format`.
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> MeshPass {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mesh"),
            source: wgpu::ShaderSource::Wgsl(include_str!("mesh.wgsl").into()),
        });
        let comp_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mesh composite"),
            source: wgpu::ShaderSource::Wgsl(include_str!("mesh_composite.wgsl").into()),
        });
        let vf = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let globals_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mesh globals"),
            entries: &[uniform_entry(0, vf)],
        });
        let tex_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mesh texture"),
            entries: &[texture_entry(0)],
        });
        let comp_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("mesh composite"),
            entries: &[
                uniform_entry(0, wgpu::ShaderStages::FRAGMENT),
                texture_entry(1),
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mesh"),
            bind_group_layouts: &[Some(&globals_layout), Some(&tex_layout)],
            immediate_size: 0,
        });
        let vattrs = [
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 0,
                shader_location: 0,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x3,
                offset: 12,
                shader_location: 1,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x2,
                offset: 24,
                shader_location: 2,
            },
        ];
        let mut iattrs = vertex_attrs(3, 4, 0);
        iattrs.extend(vertex_attrs(7, 3, 64));
        iattrs.extend(vertex_attrs(10, 2, 112));
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mesh"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_mesh"),
                compilation_options: Default::default(),
                buffers: &[
                    Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<GVertex>() as u64,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &vattrs,
                    }),
                    Some(wgpu::VertexBufferLayout {
                        array_stride: std::mem::size_of::<GInstance>() as u64,
                        step_mode: wgpu::VertexStepMode::Instance,
                        attributes: &iattrs,
                    }),
                ],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                front_face: wgpu::FrontFace::Ccw,
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_mesh"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: COLOR,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        let cpl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mesh composite"),
            bind_group_layouts: &[Some(&comp_layout)],
            immediate_size: 0,
        });
        let composite = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mesh composite"),
            layout: Some(&cpl),
            vertex: wgpu::VertexState {
                module: &comp_shader,
                entry_point: Some("vs_full"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &comp_shader,
                entry_point: Some("fs_composite"),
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
        let mut pass = MeshPass {
            pipeline,
            composite,
            globals_layout,
            tex_layout,
            comp_layout,
            meshes: HashMap::new(),
            textures: HashMap::new(),
            slots: Vec::new(),
            frame: 0,
        };
        let white = MeshTexture::new(1, 1, vec![255, 255, 255, 255]);
        let mut sink = 0;
        pass.sync_texture(gpu, &white, &mut sink);
        let g = pass.textures.remove(&white.id()).expect("white");
        pass.textures.insert(0, g);
        pass
    }

    /// Start a frame: drop meshes and textures unused for 120 frames.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        let f = self.frame;
        self.meshes.retain(|_, m| f - m.used < 120);
        self.textures.retain(|id, t| *id == 0 || f - t.used < 120);
        for s in &mut self.slots {
            s.live = false;
        }
    }

    /// Meshes and textures held on the GPU.
    pub fn cached(&self) -> (usize, usize) {
        (self.meshes.len(), self.textures.len() - 1)
    }

    fn sync_mesh(&mut self, gpu: &Gpu, mesh: &Mesh, bytes: &mut usize) {
        let f = self.frame;
        if let Some(m) = self.meshes.get_mut(&mesh.id()) {
            m.used = f;
            return;
        }
        let verts: Vec<GVertex> = mesh
            .vertices
            .iter()
            .map(|v| GVertex {
                pos: v.pos.to_array(),
                normal: v.normal.to_array(),
                uv: v.uv,
            })
            .collect();
        let mk = |label, data: &[u8], usage| {
            let b = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: (data.len() as u64).max(16).next_multiple_of(4),
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            if !data.is_empty() {
                gpu.queue.write_buffer(&b, 0, data);
            }
            b
        };
        let vb = bytemuck::cast_slice(&verts);
        let ib = bytemuck::cast_slice(&mesh.indices);
        *bytes += vb.len() + ib.len();
        self.meshes.insert(
            mesh.id(),
            GpuMesh {
                vertices: mk("mesh vertices", vb, wgpu::BufferUsages::VERTEX),
                indices: mk("mesh indices", ib, wgpu::BufferUsages::INDEX),
                count: mesh.indices.len() as u32,
                used: f,
            },
        );
    }

    fn sync_texture(&mut self, gpu: &Gpu, tex: &MeshTexture, bytes: &mut usize) {
        let f = self.frame;
        if let Some(t) = self.textures.get_mut(&tex.id()) {
            t.used = f;
            return;
        }
        let size = wgpu::Extent3d {
            width: tex.width,
            height: tex.height,
            depth_or_array_layers: 1,
        };
        let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mesh texture"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        gpu.queue.write_texture(
            wgpu::TexelCopyTextureInfo {
                texture: &t,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            &tex.rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(tex.width * 4),
                rows_per_image: Some(tex.height),
            },
            size,
        );
        *bytes += tex.rgba.len();
        let view = t.create_view(&Default::default());
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mesh texture"),
            layout: &self.tex_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        self.textures.insert(tex.id(), GpuTex { group, used: f });
    }

    fn make_slot(&self, gpu: &Gpu, size: (u32, u32)) -> Slot {
        let device = &gpu.device;
        let extent = wgpu::Extent3d {
            width: size.0,
            height: size.1,
            depth_or_array_layers: 1,
        };
        let tex = |label, format, usage| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: extent,
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage,
                    view_formats: &[],
                })
                .create_view(&Default::default())
        };
        let color = tex(
            "mesh colour",
            COLOR,
            wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        );
        let depth = tex("mesh depth", DEPTH, wgpu::TextureUsages::RENDER_ATTACHMENT);
        let buf = |label, size: u64, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: usage | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let globals = buf(
            "mesh globals",
            std::mem::size_of::<Globals>() as u64,
            wgpu::BufferUsages::UNIFORM,
        );
        let comp = buf(
            "mesh composite",
            std::mem::size_of::<Comp>() as u64,
            wgpu::BufferUsages::UNIFORM,
        );
        let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mesh globals"),
            layout: &self.globals_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: globals.as_entire_binding(),
            }],
        });
        let comp_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mesh composite"),
            layout: &self.comp_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: comp.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&color),
                },
            ],
        });
        let cap = 64;
        Slot {
            size,
            color,
            depth,
            globals,
            globals_group,
            comp,
            comp_group,
            instances: buf(
                "mesh instances",
                (cap * std::mem::size_of::<GInstance>()) as u64,
                wgpu::BufferUsages::VERTEX,
            ),
            instance_cap: cap,
            draws: Vec::new(),
            clear: wgpu::Color::BLACK,
            live: false,
        }
    }

    /// Prepare scene command `k` of this frame. Returns whether it will draw.
    pub fn prepare(
        &mut self,
        gpu: &Gpu,
        k: usize,
        scene: &Scene3D,
        dest: (Vec2, Vec2),
        at: &Placement,
        stats: &mut MeshUploads,
    ) -> bool {
        let Some((x0, y0, w, h)) = scene_grid(at, dest) else {
            return false;
        };
        for inst in &scene.instances {
            self.sync_mesh(gpu, &inst.mesh, &mut stats.mesh_bytes);
            if let Some(t) = &inst.material.texture {
                self.sync_texture(gpu, t, &mut stats.texture_bytes);
            }
        }
        while self.slots.len() <= k {
            let s = self.make_slot(gpu, (w, h));
            self.slots.push(s);
        }
        if self.slots[k].size != (w, h) {
            let instances = self.slots[k].instance_cap;
            let mut s = self.make_slot(gpu, (w, h));
            if instances > s.instance_cap {
                s.instance_cap = instances;
                s.instances = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("mesh instances"),
                    size: (instances * std::mem::size_of::<GInstance>()) as u64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
            }
            self.slots[k] = s;
        }
        // instances grouped by (mesh, texture), in first-seen order
        let mut order: Vec<(u64, u64, usize)> = Vec::with_capacity(scene.instances.len());
        let mut keys: HashMap<(u64, u64), usize> = HashMap::new();
        let frustum =
            termarc_render::mesh::Frustum::of(&scene.camera.view_projection(w as f32 / h as f32));
        for (i, inst) in scene.instances.iter().enumerate() {
            if !frustum.instance_visible(inst) {
                continue;
            }
            let key = (
                inst.mesh.id(),
                inst.material.texture.as_ref().map_or(0, |t| t.id()),
            );
            let n = keys.len();
            let g = *keys.entry(key).or_insert(n);
            order.push((g as u64, i as u64, 0));
        }
        order.sort_by_key(|o| (o.0, o.1));
        let mut data: Vec<GInstance> = Vec::with_capacity(order.len());
        let mut draws: Vec<Draw> = Vec::new();
        for &(_, i, _) in &order {
            let inst = &scene.instances[i as usize];
            let mesh = inst.mesh.id();
            let tex = inst.material.texture.as_ref().map_or(0, |t| t.id());
            let nm = inst.transform.normal_matrix().to_cols_array();
            let c = termarc_render::light::linear(inst.material.color);
            data.push(GInstance {
                model: inst.transform.to_cols_array(),
                normal: [
                    nm[0], nm[1], nm[2], 0.0, nm[4], nm[5], nm[6], 0.0, nm[8], nm[9], nm[10], 0.0,
                ],
                color: [c[0], c[1], c[2], 1.0],
                flags: [
                    f32::from(u8::from(inst.material.unlit)),
                    f32::from(u8::from(tex != 0)),
                    0.0,
                    0.0,
                ],
            });
            match draws.last_mut() {
                Some(d) if d.mesh == mesh && d.tex == tex => d.count += 1,
                _ => draws.push(Draw {
                    mesh,
                    tex,
                    first: (data.len() - 1) as u32,
                    count: 1,
                }),
            }
        }
        let slot = &mut self.slots[k];
        if data.len() > slot.instance_cap {
            slot.instance_cap = data.len().next_power_of_two();
            slot.instances = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("mesh instances"),
                size: (slot.instance_cap * std::mem::size_of::<GInstance>()) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !data.is_empty() {
            gpu.queue
                .write_buffer(&slot.instances, 0, bytemuck::cast_slice(&data));
        }
        let sh = Shading::of(scene);
        let vp = scene.camera.view_projection(w as f32 / h as f32);
        let g = Globals {
            view_proj: vp.to_cols_array(),
            eye: sh.eye.extend(1.0).to_array(),
            to_sun: sh.to_sun.extend(0.0).to_array(),
            sun: [sh.sun[0], sh.sun[1], sh.sun[2], sh.fog_density],
            ambient: [sh.ambient[0], sh.ambient[1], sh.ambient[2], 0.0],
            fog: [sh.fog[0], sh.fog[1], sh.fog[2], 0.0],
        };
        gpu.queue
            .write_buffer(&slot.globals, 0, bytemuck::bytes_of(&g));
        let (lo, hi) = crate::gridview::dest_px(at, dest);
        let c = Comp {
            grid: [x0 as f32, y0 as f32, w as f32, h as f32],
            clip: [at.clip.0.x, at.clip.0.y, at.clip.1.x, at.clip.1.y],
            dest: [lo.x, lo.y, hi.x, hi.y],
        };
        gpu.queue
            .write_buffer(&slot.comp, 0, bytemuck::bytes_of(&c));
        let sky = termarc_render::light::linear(scene.sky);
        slot.clear = wgpu::Color {
            r: f64::from(sky[0]),
            g: f64::from(sky[1]),
            b: f64::from(sky[2]),
            a: 1.0,
        };
        stats.scenes += 1;
        stats.instances += data.len();
        stats.triangles += order
            .iter()
            .map(|o| scene.instances[o.1 as usize].mesh.triangles())
            .sum::<usize>();
        slot.draws = draws;
        slot.live = true;
        true
    }

    /// Record the offscreen passes of the first `n` scenes (before the frame's render pass).
    pub fn encode(&self, enc: &mut wgpu::CommandEncoder, n: usize) {
        for slot in self.slots.iter().take(n).filter(|s| s.live) {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("mesh scene"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &slot.color,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(slot.clear),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &slot.depth,
                    depth_ops: Some(wgpu::Operations {
                        load: wgpu::LoadOp::Clear(1.0),
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                ..Default::default()
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &slot.globals_group, &[]);
            pass.set_vertex_buffer(1, slot.instances.slice(..));
            for d in &slot.draws {
                let (Some(m), Some(t)) = (self.meshes.get(&d.mesh), self.textures.get(&d.tex))
                else {
                    continue;
                };
                if m.count == 0 {
                    continue;
                }
                pass.set_bind_group(1, &t.group, &[]);
                pass.set_vertex_buffer(0, m.vertices.slice(..));
                pass.set_index_buffer(m.indices.slice(..), wgpu::IndexFormat::Uint32);
                pass.draw_indexed(0..m.count, 0, d.first..d.first + d.count);
            }
        }
    }

    /// Composite scene `k` into the frame's render pass.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, k: usize) {
        let Some(s) = self.slots.get(k).filter(|s| s.live) else {
            return;
        };
        pass.set_pipeline(&self.composite);
        pass.set_bind_group(0, &s.comp_group, &[]);
        pass.draw(0..3, 0..1);
    }
}
