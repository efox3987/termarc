//! Grid-world 3D on the GPU: one fragment pass per view, casting a ray per pixel (the
//! shader twin of `termarc-raycast`). Worlds live in storage buffers updated by changed
//! rows; texture sets in 2D array textures, rebuilt when their version changes.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use termarc_core::Vec2;
use termarc_render::light::linear;
use termarc_render::raycast::{Change, GridView, TEX};

use crate::device::Gpu;
use crate::shapes::Placement;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Params {
    dest: [f32; 4],
    clip: [f32; 4],
    cam: [f32; 3],
    k: f32,
    fwd: [f32; 3],
    sprites: u32,
    right: [f32; 3],
    lights: u32,
    up: [f32; 3],
    samples: u32,
    ambient: [f32; 3],
    fog_density: f32,
    fog: [f32; 3],
    shadows: u32,
    world: [u32; 2],
    tex_count: u32,
    _pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct GCell {
    floor: f32,
    ceil: f32,
    closed: f32,
    tex: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct GSprite {
    a: [f32; 4],
    b: [f32; 4],
    tint: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct GLight {
    a: [f32; 4],
    b: [f32; 4],
    c: [f32; 4],
}

/// The view's rectangle in target pixels: (min, max).
pub fn dest_px(at: &Placement, dest: (Vec2, Vec2)) -> (Vec2, Vec2) {
    let a = at.to_px(dest.0);
    let b = at.to_px(dest.0 + dest.1);
    (
        Vec2::new(a.x.min(b.x), a.y.min(b.y)),
        Vec2::new(a.x.max(b.x), a.y.max(b.y)),
    )
}

struct WorldBuf {
    buffer: wgpu::Buffer,
    size: (u32, u32),
    version: u64,
    used: u64,
}

struct TexArray {
    view: wgpu::TextureView,
    count: u32,
    version: u64,
    used: u64,
}

struct Slot {
    params: wgpu::Buffer,
    sprites: wgpu::Buffer,
    sprite_cap: usize,
    lights: wgpu::Buffer,
    light_cap: usize,
    group: Option<wgpu::BindGroup>,
}

/// Bytes the last frame uploaded for grid views.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ViewUploads {
    /// World cell bytes.
    pub world_bytes: usize,
    /// Texture bytes.
    pub texture_bytes: usize,
    /// Views drawn.
    pub views: usize,
}

/// GPU resources of the grid-view pass.
pub struct GridViewPass {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    slots: Vec<Slot>,
    worlds: HashMap<u64, WorldBuf>,
    textures: HashMap<u64, TexArray>,
    frame: u64,
}

fn storage(device: &wgpu::Device, label: &str, bytes: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: bytes.max(16),
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl GridViewPass {
    /// The pass, for targets of `format`.
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> GridViewPass {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("grid view"),
            source: wgpu::ShaderSource::Wgsl(include_str!("gridview.wgsl").into()),
        });
        let fs = wgpu::ShaderStages::FRAGMENT;
        let storage_entry = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: fs,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("grid view"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: fs,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                storage_entry(1),
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: fs,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                storage_entry(3),
                storage_entry(4),
            ],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("grid view"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("grid view"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_full"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_view"),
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
        GridViewPass {
            pipeline,
            layout,
            slots: Vec::new(),
            worlds: HashMap::new(),
            textures: HashMap::new(),
            frame: 0,
        }
    }

    /// Start a frame (frees worlds and texture sets unused for 120 frames).
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        let f = self.frame;
        self.worlds.retain(|_, w| f - w.used < 120);
        self.textures.retain(|_, t| f - t.used < 120);
    }

    fn sync_world(&mut self, gpu: &Gpu, view: &GridView, stats: &mut ViewUploads) {
        let world = &view.world;
        let size = world.size();
        let frame = self.frame;
        if self.worlds.get(&world.id()).is_none_or(|w| w.size != size) {
            let bytes = u64::from(size.0) * u64::from(size.1) * 16;
            self.worlds.insert(
                world.id(),
                WorldBuf {
                    buffer: storage(&gpu.device, "grid world", bytes),
                    size,
                    version: 0,
                    used: frame,
                },
            );
        }
        let w = self.worlds.get_mut(&world.id()).expect("inserted above");
        w.used = frame;
        let (r0, r1) = match world.changes_since(w.version) {
            Change::None => return,
            Change::All => (0, size.1),
            Change::Rows(a, b) => (a, b),
        };
        world.read(|d| {
            let start = (r0 * d.width()) as usize;
            let end = (r1 * d.width()) as usize;
            let packed: Vec<GCell> = d.cells()[start..end]
                .iter()
                .map(|c| GCell {
                    floor: c.floor,
                    ceil: c.ceil,
                    closed: c.closed,
                    tex: u32::from(c.wall)
                        | u32::from(c.floor_tex) << 8
                        | u32::from(c.ceil_tex) << 16
                        | u32::from(c.flags) << 24,
                })
                .collect();
            if !packed.is_empty() {
                gpu.queue
                    .write_buffer(&w.buffer, start as u64 * 16, bytemuck::cast_slice(&packed));
                stats.world_bytes += packed.len() * 16;
            }
            w.version = d.version();
        });
    }

    fn sync_textures(&mut self, gpu: &Gpu, view: &GridView, stats: &mut ViewUploads) {
        let set = &view.textures;
        let frame = self.frame;
        if let Some(t) = self.textures.get_mut(&set.id())
            && t.version == set.version()
        {
            t.used = frame;
            return;
        }
        let version = set.version();
        let (view_, count) = set.read(|texs| {
            let layers = (texs.len() as u32).max(1);
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("grid textures"),
                size: wgpu::Extent3d {
                    width: TEX,
                    height: TEX,
                    depth_or_array_layers: layers,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            for (i, t) in texs.iter().enumerate() {
                gpu.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture: &texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d {
                            x: 0,
                            y: 0,
                            z: i as u32,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    bytemuck::cast_slice(&t.0),
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(TEX * 4),
                        rows_per_image: Some(TEX),
                    },
                    wgpu::Extent3d {
                        width: TEX,
                        height: TEX,
                        depth_or_array_layers: 1,
                    },
                );
                stats.texture_bytes += (TEX * TEX * 4) as usize;
            }
            let view = texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            });
            (view, texs.len() as u32)
        });
        self.textures.insert(
            set.id(),
            TexArray {
                view: view_,
                count,
                version,
                used: frame,
            },
        );
    }

    /// Prepare view command `k` of this frame.
    pub fn prepare(
        &mut self,
        gpu: &Gpu,
        k: usize,
        view: &GridView,
        dest: (Vec2, Vec2),
        at: &Placement,
        stats: &mut ViewUploads,
    ) {
        self.sync_world(gpu, view, stats);
        self.sync_textures(gpu, view, stats);
        while self.slots.len() <= k {
            self.slots.push(Slot {
                params: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("grid view params"),
                    size: std::mem::size_of::<Params>() as u64,
                    usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                sprites: storage(&gpu.device, "sprites", 64 * 48),
                sprite_cap: 64,
                lights: storage(&gpu.device, "grid lights", 32 * 48),
                light_cap: 32,
                group: None,
            });
        }
        let slot = &mut self.slots[k];
        if view.sprites.len() > slot.sprite_cap {
            slot.sprite_cap = view.sprites.len().next_power_of_two();
            slot.sprites = storage(&gpu.device, "sprites", (slot.sprite_cap * 48) as u64);
        }
        if view.lights.len() > slot.light_cap {
            slot.light_cap = view.lights.len().next_power_of_two();
            slot.lights = storage(&gpu.device, "grid lights", (slot.light_cap * 48) as u64);
        }
        let sprites: Vec<GSprite> = view
            .sprites
            .iter()
            .map(|s| {
                let t = linear(s.tint);
                GSprite {
                    a: [s.pos.x, s.pos.y, s.pos.z, s.width],
                    b: [
                        s.height,
                        f32::from(s.tex),
                        if s.bright { 1.0 } else { 0.0 },
                        0.0,
                    ],
                    tint: [t[0], t[1], t[2], 1.0],
                }
            })
            .collect();
        let lights: Vec<GLight> = view
            .lights
            .iter()
            .map(|l| {
                let c = linear(l.color);
                GLight {
                    a: [l.pos.x, l.pos.y, l.pos.z, l.radius],
                    b: [c[0], c[1], c[2], l.intensity],
                    c: [l.size, 0.0, 0.0, 0.0],
                }
            })
            .collect();
        if !sprites.is_empty() {
            gpu.queue
                .write_buffer(&slot.sprites, 0, bytemuck::cast_slice(&sprites));
        }
        if !lights.is_empty() {
            gpu.queue
                .write_buffer(&slot.lights, 0, bytemuck::cast_slice(&lights));
        }
        let (lo, hi) = dest_px(at, dest);
        let (f, r, u) = view.camera.basis();
        let c = view.camera.pos;
        let (ww, wh) = view.world.size();
        let tex = &self.textures[&view.textures.id()];
        let p = Params {
            dest: [lo.x, lo.y, hi.x, hi.y],
            clip: [at.clip.0.x, at.clip.0.y, at.clip.1.x, at.clip.1.y],
            cam: [c.x, c.y, c.z],
            k: (view.camera.fov * 0.5).tan(),
            fwd: [f.x, f.y, f.z],
            sprites: sprites.len() as u32,
            right: [r.x, r.y, r.z],
            lights: lights.len() as u32,
            up: [u.x, u.y, u.z],
            samples: view.samples.clamp(1, 16),
            ambient: linear(view.ambient),
            fog_density: view.fog.density,
            fog: linear(view.fog.color),
            shadows: u32::from(view.shadows),
            world: [ww, wh],
            tex_count: tex.count,
            _pad: 0,
        };
        gpu.queue
            .write_buffer(&slot.params, 0, bytemuck::bytes_of(&p));
        let world = &self.worlds[&view.world.id()];
        slot.group = Some(gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("grid view"),
            layout: &self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: slot.params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: world.buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&tex.view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: slot.sprites.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: slot.lights.as_entire_binding(),
                },
            ],
        }));
        stats.views += 1;
    }

    /// Draw view `k`.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, k: usize) {
        let Some(g) = self.slots.get(k).and_then(|s| s.group.as_ref()) else {
            return;
        };
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, g, &[]);
        pass.draw(0..3, 0..1);
    }
}
