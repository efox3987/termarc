//! Mesh scenes on the GPU (`DrawCmd::Scene3D`).
//!
//! Each scene renders in passes recorded before the frame's main pass:
//! 1. **Shadows:** the sun's cascades, depth only, into a `Depth32Float` array.
//! 2. **Scene:** PBR shading into an `Rgba16Float` HDR target, with a `Depth32Float` depth
//!    buffer (less-than, back faces culled), then the environment where nothing was drawn.
//! 3. **Bloom:** a bright pass and box downsamples into `Rgba32Float` levels.
//!
//! The composite then post-processes the scene's pixels (bloom, exposure, tone mapping, a
//! colour grade) and copies them into the frame at the scene's place in the draw order.
//!
//! Meshes, textures (with their mip chains), material bind groups and environments are
//! uploaded once and cached by id, and freed after 120 frames unused.
//!
//! The pixel grid is the scene's destination box: pixel centres inside it, unclamped by the
//! screen. The CPU twin in `reference.rs` renders the same grid with `termarc_mesh`, whose
//! formulas `mesh.wgsl` follows line by line.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use termarc_core::Vec2;
use termarc_render::mesh::post::level_sizes;
use termarc_render::mesh::{
    BakedAnim, ColorSpace, Environment, Frustum, Instance, MAX_LIGHTS, Mat4, Mesh, MeshTexture,
    Quality, Scene3D, Shading, Skinning,
};

use crate::device::Gpu;
use crate::shapes::Placement;

const COLOR: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
const BLOOM: wgpu::TextureFormat = wgpu::TextureFormat::Rgba32Float;
const DEPTH: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;
const MAX_ENV_LEVELS: usize = 16;
const BLOOM_SLOTS: usize = termarc_render::mesh::post::BLOOM_LEVELS;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Lamp {
    pos_r: [f32; 4],
    color: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Globals {
    view_proj: [f32; 16],
    eye: [f32; 4],
    forward: [f32; 4],
    right: [f32; 4],
    up: [f32; 4],
    to_sun: [f32; 4],
    sun: [f32; 4],
    ambient: [f32; 4],
    fog: [f32; 4],
    fog2: [f32; 4],
    sky: [f32; 4],
    size: [f32; 4],
    cascades: [[f32; 16]; 3],
    splits: [f32; 4],
    texels: [f32; 4],
    lamps: [Lamp; MAX_LIGHTS],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct EnvMeta {
    levels: [[u32; 4]; MAX_ENV_LEVELS],
    count: [u32; 4],
    sh: [[f32; 4]; 9],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct GVertex {
    pos: [f32; 3],
    normal: [f32; 3],
    uv: [f32; 2],
    tangent: [f32; 4],
    density: f32,
    joints: [u16; 4],
    weights: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct GInstance {
    model: [f32; 16],
    normal: [f32; 12],
    color: [f32; 4],
    flags: [f32; 4],
    pbr: [f32; 4],
    emissive: [f32; 4],
    /// First matrix, source (0 rigid, 1 pose, 2 baked), joints.
    skin: [u32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Comp {
    grid: [f32; 4],
    clip: [f32; 4],
    dest: [f32; 4],
    post: [f32; 4],
    post2: [f32; 4],
    tint: [f32; 4],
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
    view: wgpu::TextureView,
    used: u64,
}

struct Cached<T> {
    value: T,
    used: u64,
}

/// A material's textures: base colour, normal map, ARM (0 = the white default).
type MatKey = (u64, u64, u64);

struct Draw {
    mesh: u64,
    mat: MatKey,
    cutout: bool,
    first: u32,
    count: u32,
}

struct BloomLevel {
    view: wgpu::TextureView,
    info: wgpu::Buffer,
    group: wgpu::BindGroup,
}

struct Slot {
    size: (u32, u32),
    shadow_res: u32,
    color: wgpu::TextureView,
    depth: wgpu::TextureView,
    shadow_layers: Vec<wgpu::TextureView>,
    shadow_globals: Vec<wgpu::Buffer>,
    shadow_groups: Vec<wgpu::BindGroup>,
    globals: wgpu::Buffer,
    globals_group: wgpu::BindGroup,
    bloom: Vec<BloomLevel>,
    comp: wgpu::Buffer,
    comp_group: wgpu::BindGroup,
    instances: wgpu::Buffer,
    instance_cap: usize,
    shadow_instances: wgpu::Buffer,
    shadow_cap: usize,
    poses: wgpu::Buffer,
    pose_cap: usize,
    skin_group: Option<wgpu::BindGroup>,
    shadow_skin_group: Option<wgpu::BindGroup>,
    draws: Vec<Draw>,
    /// Per cascade: (mesh, first instance, count).
    shadow_draws: Vec<Vec<(u64, u32, u32)>>,
    cascades: usize,
    bloom_levels: usize,
    env: u64,
    has_env: bool,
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
    cutout: wgpu::RenderPipeline,
    sky: wgpu::RenderPipeline,
    shadow: wgpu::RenderPipeline,
    bloom: wgpu::RenderPipeline,
    composite: wgpu::RenderPipeline,
    globals_layout: wgpu::BindGroupLayout,
    tex_layout: wgpu::BindGroupLayout,
    env_layout: wgpu::BindGroupLayout,
    shadow_layout: wgpu::BindGroupLayout,
    bloom_layout: wgpu::BindGroupLayout,
    comp_layout: wgpu::BindGroupLayout,
    skin_layout: wgpu::BindGroupLayout,
    meshes: HashMap<u64, GpuMesh>,
    /// Baked crowd animations, back to back in `baked_buf`: (bake, first matrix, last used).
    baked: HashMap<u64, (std::sync::Arc<BakedAnim>, u32, u64)>,
    baked_buf: wgpu::Buffer,
    baked_dirty: bool,
    /// Id 0: the 1×1 white texture.
    textures: HashMap<u64, GpuTex>,
    materials: HashMap<MatKey, Cached<wgpu::BindGroup>>,
    /// Id 0: an empty environment.
    envs: HashMap<u64, Cached<wgpu::BindGroup>>,
    dummy_bloom: wgpu::TextureView,
    /// Untextured: bound for the sky, which reads no material.
    plain: Option<wgpu::BindGroup>,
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

fn fullscreen(
    device: &wgpu::Device,
    label: &str,
    layout: &wgpu::PipelineLayout,
    module: &wgpu::ShaderModule,
    fs: &str,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some("vs_full"),
            compilation_options: Default::default(),
            buffers: &[],
        },
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fs),
            compilation_options: Default::default(),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })],
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn texture_2d(
    device: &wgpu::Device,
    label: &str,
    size: (u32, u32),
    layers: u32,
    format: wgpu::TextureFormat,
    usage: wgpu::TextureUsages,
) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size.0.max(1),
            height: size.1.max(1),
            depth_or_array_layers: layers,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage,
        view_formats: &[],
    })
}

fn buffer(
    device: &wgpu::Device,
    label: &str,
    size: u64,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(16),
        usage: usage | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

impl MeshPass {
    /// The pass, compositing into targets of `format`.
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> MeshPass {
        let device = &gpu.device;
        let module = |label, src: &str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(src.into()),
            })
        };
        let shader = module(
            "mesh",
            concat!(include_str!("mesh_skin.wgsl"), include_str!("mesh.wgsl")),
        );
        let shadow_shader = module(
            "mesh shadow",
            concat!(
                include_str!("mesh_skin.wgsl"),
                include_str!("mesh_shadow.wgsl")
            ),
        );
        let bloom_shader = module("mesh bloom", include_str!("mesh_bloom.wgsl"));
        let comp_shader = module("mesh composite", include_str!("mesh_composite.wgsl"));
        let vf = wgpu::ShaderStages::VERTEX_FRAGMENT;
        let frag = wgpu::ShaderStages::FRAGMENT;
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let globals_layout = layout(
            "mesh globals",
            &[
                uniform_entry(0, vf),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: frag,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        );
        let tex_layout = layout(
            "mesh material",
            &[texture_entry(0), texture_entry(1), texture_entry(2)],
        );
        let env_layout = layout(
            "mesh environment",
            &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: frag,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                uniform_entry(1, frag),
            ],
        );
        let shadow_layout = layout(
            "mesh shadow",
            &[uniform_entry(0, wgpu::ShaderStages::VERTEX)],
        );
        let storage = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let skin_layout = layout("mesh instances", &[storage(0), storage(1), storage(2)]);
        let bloom_layout = layout("mesh bloom", &[uniform_entry(0, frag), texture_entry(1)]);
        let mut comp_entries = vec![uniform_entry(0, frag), texture_entry(1)];
        comp_entries.extend((0..BLOOM_SLOTS as u32).map(|i| texture_entry(2 + i)));
        let comp_layout = layout("mesh composite", &comp_entries);
        let pipeline_layout = |label, groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let pl = pipeline_layout(
            "mesh",
            &[
                Some(&globals_layout),
                Some(&tex_layout),
                Some(&env_layout),
                Some(&skin_layout),
            ],
        );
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
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 32,
                shader_location: 3,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32,
                offset: 48,
                shader_location: 4,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Uint16x4,
                offset: 52,
                shader_location: 5,
            },
            wgpu::VertexAttribute {
                format: wgpu::VertexFormat::Float32x4,
                offset: 60,
                shader_location: 6,
            },
        ];
        let shadow_vattrs = [vattrs[0], vattrs[5], vattrs[6]];
        let layouts = |attributes| {
            [Some(wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<GVertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes,
            })]
        };
        let mesh_buffers = layouts(&vattrs[..]);
        let shadow_buffers = layouts(&shadow_vattrs[..]);
        let mesh_pipeline = |fs: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("mesh"),
                layout: Some(&pl),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_mesh"),
                    compilation_options: Default::default(),
                    buffers: &mesh_buffers,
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
                    entry_point: Some(fs),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: COLOR,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let pipeline = mesh_pipeline("fs_mesh");
        let cutout = mesh_pipeline("fs_mesh_cutout");
        let sky = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mesh sky"),
            layout: Some(&pl),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_sky"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_sky"),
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
        let spl = pipeline_layout(
            "mesh shadow",
            &[Some(&shadow_layout), None, None, Some(&skin_layout)],
        );
        let shadow = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("mesh shadow"),
            layout: Some(&spl),
            vertex: wgpu::VertexState {
                module: &shadow_shader,
                entry_point: Some("vs_shadow"),
                compilation_options: Default::default(),
                buffers: &shadow_buffers,
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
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
            fragment: None,
            multiview_mask: None,
            cache: None,
        });
        let bpl = pipeline_layout("mesh bloom", &[Some(&bloom_layout)]);
        let bloom = fullscreen(device, "mesh bloom", &bpl, &bloom_shader, "fs_down", BLOOM);
        let cpl = pipeline_layout("mesh composite", &[Some(&comp_layout)]);
        let composite = fullscreen(
            device,
            "mesh composite",
            &cpl,
            &comp_shader,
            "fs_composite",
            format,
        );
        let dummy_bloom = texture_2d(
            device,
            "mesh bloom dummy",
            (1, 1),
            1,
            BLOOM,
            wgpu::TextureUsages::TEXTURE_BINDING,
        )
        .create_view(&Default::default());
        let mut pass = MeshPass {
            pipeline,
            cutout,
            sky,
            shadow,
            bloom,
            composite,
            globals_layout,
            tex_layout,
            env_layout,
            shadow_layout,
            bloom_layout,
            comp_layout,
            skin_layout,
            meshes: HashMap::new(),
            baked: HashMap::new(),
            baked_buf: buffer(device, "mesh baked poses", 256, wgpu::BufferUsages::STORAGE),
            baked_dirty: false,
            textures: HashMap::new(),
            materials: HashMap::new(),
            envs: HashMap::new(),
            dummy_bloom,
            plain: None,
            slots: Vec::new(),
            frame: 0,
        };
        let white = MeshTexture::new(1, 1, vec![255, 255, 255, 255]);
        let mut sink = 0;
        pass.sync_texture(gpu, &white, &mut sink);
        let g = pass.textures.remove(&white.id()).expect("white");
        pass.textures.insert(0, g);
        let empty = pass.env_group(gpu, None);
        pass.envs.insert(
            0,
            Cached {
                value: empty,
                used: 0,
            },
        );
        let mut sink = 0;
        let key = pass.sync_material(gpu, &termarc_render::mesh::Material::default(), &mut sink);
        pass.plain = pass.materials.remove(&key).map(|c| c.value);
        pass
    }

    /// Start a frame: drop what has gone unused for 120 frames.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        let f = self.frame;
        self.meshes.retain(|_, m| f - m.used < 120);
        self.textures.retain(|id, t| *id == 0 || f - t.used < 120);
        self.materials.retain(|_, m| f - m.used < 120);
        self.envs.retain(|id, e| *id == 0 || f - e.used < 120);
        let before = self.baked.len();
        self.baked.retain(|_, b| f - b.2 < 120);
        self.baked_dirty |= self.baked.len() != before;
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
            .enumerate()
            .map(|(i, v)| GVertex {
                pos: v.pos.to_array(),
                normal: v.normal.to_array(),
                uv: v.uv,
                tangent: mesh.tangents[i].to_array(),
                density: mesh.density[i],
                joints: mesh.joints.get(i).copied().unwrap_or([0; 4]),
                weights: mesh.weights.get(i).copied().unwrap_or([0.0; 4]),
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

    fn sync_texture(&mut self, gpu: &Gpu, tex: &MeshTexture, bytes: &mut usize) -> u64 {
        let f = self.frame;
        if let Some(t) = self.textures.get_mut(&tex.id()) {
            t.used = f;
            return tex.id();
        }
        let format = match tex.space {
            ColorSpace::Srgb => wgpu::TextureFormat::Rgba8UnormSrgb,
            ColorSpace::Linear => wgpu::TextureFormat::Rgba8Unorm,
        };
        let t = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mesh texture"),
            size: wgpu::Extent3d {
                width: tex.width,
                height: tex.height,
                depth_or_array_layers: 1,
            },
            mip_level_count: tex.levels(),
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (level, (w, h, data)) in tex.mips.iter().enumerate() {
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &t,
                    mip_level: level as u32,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                data,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(w * 4),
                    rows_per_image: Some(*h),
                },
                wgpu::Extent3d {
                    width: *w,
                    height: *h,
                    depth_or_array_layers: 1,
                },
            );
            *bytes += data.len();
        }
        let view = t.create_view(&Default::default());
        self.textures.insert(tex.id(), GpuTex { view, used: f });
        tex.id()
    }

    fn sync_material(
        &mut self,
        gpu: &Gpu,
        m: &termarc_render::mesh::Material,
        bytes: &mut usize,
    ) -> MatKey {
        let mut id = |t: &Option<std::sync::Arc<MeshTexture>>| {
            t.as_ref().map_or(0, |t| self.sync_texture(gpu, t, bytes))
        };
        let key = (id(&m.texture), id(&m.normal_map), id(&m.arm));
        let f = self.frame;
        if let Some(c) = self.materials.get_mut(&key) {
            c.used = f;
            return key;
        }
        let view = |id: u64| &self.textures[&id].view;
        let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mesh material"),
            layout: &self.tex_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(view(key.0)),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(view(key.1)),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(view(key.2)),
                },
            ],
        });
        self.materials.insert(
            key,
            Cached {
                value: group,
                used: f,
            },
        );
        key
    }

    fn env_group(&self, gpu: &Gpu, env: Option<&Environment>) -> wgpu::BindGroup {
        let mut meta = EnvMeta::zeroed();
        let mut data: Vec<[f32; 4]> = Vec::new();
        if let Some(e) = env {
            for (i, l) in e.levels.iter().take(MAX_ENV_LEVELS).enumerate() {
                meta.levels[i] = [data.len() as u32, l.width, l.height, 0];
                data.extend(l.data.iter().map(|p| [p[0], p[1], p[2], 0.0]));
            }
            meta.count[0] = e.levels.len().min(MAX_ENV_LEVELS) as u32;
            for (i, c) in e.sh.iter().enumerate() {
                meta.sh[i] = [c[0], c[1], c[2], 0.0];
            }
        } else {
            data.push([0.0; 4]);
            meta.levels[0] = [0, 1, 1, 0];
            meta.count[0] = 1;
        }
        let device = &gpu.device;
        let store = buffer(
            device,
            "mesh environment",
            (data.len() * 16) as u64,
            wgpu::BufferUsages::STORAGE,
        );
        gpu.queue
            .write_buffer(&store, 0, bytemuck::cast_slice(&data));
        let m = buffer(
            device,
            "mesh environment meta",
            std::mem::size_of::<EnvMeta>() as u64,
            wgpu::BufferUsages::UNIFORM,
        );
        gpu.queue.write_buffer(&m, 0, bytemuck::bytes_of(&meta));
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mesh environment"),
            layout: &self.env_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: store.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: m.as_entire_binding(),
                },
            ],
        })
    }

    fn sync_env(
        &mut self,
        gpu: &Gpu,
        env: Option<&std::sync::Arc<Environment>>,
        bytes: &mut usize,
    ) -> u64 {
        let Some(e) = env else { return 0 };
        let f = self.frame;
        if let Some(c) = self.envs.get_mut(&e.id()) {
            c.used = f;
            return e.id();
        }
        *bytes += e.levels.iter().map(|l| l.data.len() * 16).sum::<usize>();
        let g = self.env_group(gpu, Some(e));
        self.envs.insert(e.id(), Cached { value: g, used: f });
        e.id()
    }
    /// The skin field of an instance (first matrix, source, joints), appending its pose to
    /// `poses` or registering its bake.
    fn skin_field(&mut self, _gpu: &Gpu, inst: &Instance, poses: &mut Vec<[f32; 16]>) -> [u32; 4] {
        let skinned = inst.mesh.is_skinned()
            || matches!(&inst.shadow, termarc_render::mesh::ShadowCast::Proxy(m) if m.is_skinned());
        if !skinned {
            return [0; 4];
        }
        match &inst.skin {
            Skinning::None => [0; 4],
            Skinning::Pose(m) => {
                let first = poses.len() as u32;
                poses.extend(m.iter().map(Mat4::to_cols_array));
                [first, 1, m.len() as u32, 0]
            }
            Skinning::Baked { anim, frame } => {
                let f = self.frame;
                let base = match self.baked.get_mut(&anim.id()) {
                    Some(b) => {
                        b.2 = f;
                        b.1
                    }
                    None => {
                        let end = self
                            .baked
                            .values()
                            .map(|b| b.1 + b.0.matrices.len() as u32)
                            .max()
                            .unwrap_or(0);
                        self.baked.insert(anim.id(), (anim.clone(), end, f));
                        self.baked_dirty = true;
                        end
                    }
                };
                // the CPU's rule: frames past the end hold the last
                let fr = (*frame).min(anim.frames().saturating_sub(1));
                [base + fr * anim.joints as u32, 2, anim.joints as u32, 0]
            }
        }
    }
    /// Re-upload the baked arena if bakes were added or dropped (dropping compacts it).
    /// Called before a scene's skin fields are worked out (so compaction never moves a bake
    /// already referenced) and after (to upload new bakes, which go at the end).
    fn sync_baked(&mut self, gpu: &Gpu) {
        if !self.baked_dirty {
            return;
        }
        self.baked_dirty = false;
        let mut ids: Vec<u64> = self.baked.keys().copied().collect();
        ids.sort_by_key(|id| self.baked[id].1);
        let mut data: Vec<[f32; 16]> = Vec::new();
        for id in ids {
            let b = self.baked.get_mut(&id).expect("bake");
            b.1 = data.len() as u32;
            data.extend(b.0.matrices.iter().map(Mat4::to_cols_array));
        }
        self.baked_buf = buffer(
            &gpu.device,
            "mesh baked poses",
            ((data.len() * 64) as u64).max(256),
            wgpu::BufferUsages::STORAGE,
        );
        if !data.is_empty() {
            gpu.queue
                .write_buffer(&self.baked_buf, 0, bytemuck::cast_slice(&data));
        }
    }

    fn make_slot(&self, gpu: &Gpu, size: (u32, u32), shadow_res: u32) -> Slot {
        let device = &gpu.device;
        let attach = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let color = texture_2d(device, "mesh colour", size, 1, COLOR, attach)
            .create_view(&Default::default());
        let depth = texture_2d(
            device,
            "mesh depth",
            size,
            1,
            DEPTH,
            wgpu::TextureUsages::RENDER_ATTACHMENT,
        )
        .create_view(&Default::default());
        let shadow_tex = texture_2d(
            device,
            "mesh shadow maps",
            (shadow_res, shadow_res),
            3,
            DEPTH,
            attach,
        );
        let shadow_all = shadow_tex.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        });
        let shadow_layers: Vec<_> = (0..3)
            .map(|k| {
                shadow_tex.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::D2),
                    base_array_layer: k,
                    array_layer_count: Some(1),
                    ..Default::default()
                })
            })
            .collect();
        let shadow_globals: Vec<_> = (0..3)
            .map(|_| {
                buffer(
                    device,
                    "mesh shadow globals",
                    64,
                    wgpu::BufferUsages::UNIFORM,
                )
            })
            .collect();
        let shadow_groups = shadow_globals
            .iter()
            .map(|b| {
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("mesh shadow"),
                    layout: &self.shadow_layout,
                    entries: &[wgpu::BindGroupEntry {
                        binding: 0,
                        resource: b.as_entire_binding(),
                    }],
                })
            })
            .collect();
        let globals = buffer(
            device,
            "mesh globals",
            std::mem::size_of::<Globals>() as u64,
            wgpu::BufferUsages::UNIFORM,
        );
        let globals_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mesh globals"),
            layout: &self.globals_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: globals.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&shadow_all),
                },
            ],
        });
        let mut bloom: Vec<BloomLevel> = Vec::new();
        for (k, &(lw, lh)) in level_sizes(size.0, size.1).iter().enumerate() {
            let view = texture_2d(device, "mesh bloom", (lw, lh), 1, BLOOM, attach)
                .create_view(&Default::default());
            let info = buffer(device, "mesh bloom info", 16, wgpu::BufferUsages::UNIFORM);
            let src = if k == 0 { &color } else { &bloom[k - 1].view };
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mesh bloom"),
                layout: &self.bloom_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: info.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(src),
                    },
                ],
            });
            bloom.push(BloomLevel { view, info, group });
        }
        let comp = buffer(
            device,
            "mesh composite",
            std::mem::size_of::<Comp>() as u64,
            wgpu::BufferUsages::UNIFORM,
        );
        let mut entries = vec![
            wgpu::BindGroupEntry {
                binding: 0,
                resource: comp.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(&color),
            },
        ];
        for i in 0..BLOOM_SLOTS {
            let v = bloom.get(i).map_or(&self.dummy_bloom, |b| &b.view);
            entries.push(wgpu::BindGroupEntry {
                binding: 2 + i as u32,
                resource: wgpu::BindingResource::TextureView(v),
            });
        }
        let comp_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mesh composite"),
            layout: &self.comp_layout,
            entries: &entries,
        });
        let cap = 64;
        let inst_bytes = (cap * std::mem::size_of::<GInstance>()) as u64;
        Slot {
            size,
            shadow_res,
            color,
            depth,
            shadow_layers,
            shadow_globals,
            shadow_groups,
            globals,
            globals_group,
            bloom,
            comp,
            comp_group,
            instances: buffer(
                device,
                "mesh instances",
                inst_bytes,
                wgpu::BufferUsages::STORAGE,
            ),
            instance_cap: cap,
            shadow_instances: buffer(
                device,
                "mesh shadow instances",
                inst_bytes,
                wgpu::BufferUsages::STORAGE,
            ),
            shadow_cap: cap,
            poses: buffer(device, "mesh poses", 64 * 64, wgpu::BufferUsages::STORAGE),
            pose_cap: 64,
            skin_group: None,
            shadow_skin_group: None,
            draws: Vec::new(),
            shadow_draws: Vec::new(),
            cascades: 0,
            bloom_levels: 0,
            env: 0,
            has_env: false,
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
        let aspect = w as f32 / h as f32;
        let sh = Shading::of_view(scene, w, h);
        let shadow_res = if sh.cascades.is_empty() {
            16
        } else {
            termarc_render::mesh::shadow::resolution(scene)
        };
        while self.slots.len() <= k {
            let s = self.make_slot(gpu, (w, h), shadow_res);
            self.slots.push(s);
        }
        if self.slots[k].size != (w, h) || self.slots[k].shadow_res != shadow_res {
            self.slots[k] = self.make_slot(gpu, (w, h), shadow_res);
        }
        let env = self.sync_env(gpu, scene.environment.as_ref(), &mut stats.texture_bytes);
        self.sync_baked(gpu);
        let frustum = Frustum::of(&scene.camera.view_projection(aspect));
        let light_frusta: Vec<Frustum> = sh
            .cascades
            .iter()
            .map(|c| Frustum::of(&c.view_proj))
            .collect();
        // instances grouped by (mesh, material textures), in first-seen order; shadow
        // casters grouped by mesh
        let mut keys: HashMap<(u64, MatKey), usize> = HashMap::new();
        let mut order: Vec<(usize, usize, MatKey)> = Vec::with_capacity(scene.instances.len());
        // casters per cascade, each culled by that cascade's volume (raster::depth_map
        // culls the same way)
        let mut shadow_keys: HashMap<(usize, u64), usize> = HashMap::new();
        let mut shadow_order: Vec<(usize, usize, usize)> = Vec::new();
        for (i, inst) in scene.instances.iter().enumerate() {
            let visible = frustum.instance_visible(inst);
            if visible {
                self.sync_mesh(gpu, &inst.mesh, &mut stats.mesh_bytes);
                let mat = self.sync_material(gpu, &inst.material, &mut stats.texture_bytes);
                let n = keys.len();
                let g = *keys.entry((inst.mesh.id(), mat)).or_insert(n);
                order.push((g, i, mat));
            }
            let Some(caster) = inst.shadow_mesh() else {
                continue;
            };
            for (c, f) in light_frusta.iter().enumerate() {
                if f.instance_visible(inst) {
                    self.sync_mesh(gpu, caster, &mut stats.mesh_bytes);
                    let n = shadow_keys.len();
                    let g = *shadow_keys.entry((c, caster.id())).or_insert(n);
                    shadow_order.push((c, g, i));
                }
            }
        }
        // opaque draws first, then cut-out ones (which can't use hidden-surface removal)
        order.sort_by_key(|o| (scene.instances[o.1].material.is_cutout(), o.0, o.1));
        shadow_order.sort_unstable();
        // skin matrices: poses appended for this frame, bakes kept in the shared arena
        let mut pose_data: Vec<[f32; 16]> = Vec::new();
        let mut skins: HashMap<usize, [u32; 4]> = HashMap::new();
        for i in order
            .iter()
            .map(|o| o.1)
            .chain(shadow_order.iter().map(|o| o.2))
        {
            if skins.contains_key(&i) {
                continue;
            }
            let field = self.skin_field(gpu, &scene.instances[i], &mut pose_data);
            skins.insert(i, field);
        }
        self.sync_baked(gpu);
        let instance = |i: usize, mesh: &Mesh| {
            let inst = &scene.instances[i];
            let m = &inst.material;
            let nm = inst.transform.normal_matrix().to_cols_array();
            let c = termarc_render::light::linear(m.color);
            let e = termarc_render::light::linear(m.emissive);
            let on = |b: bool| f32::from(u8::from(b));
            GInstance {
                model: inst.transform.to_cols_array(),
                normal: [
                    nm[0], nm[1], nm[2], 0.0, nm[4], nm[5], nm[6], 0.0, nm[8], nm[9], nm[10], 0.0,
                ],
                color: [c[0], c[1], c[2], 1.0],
                flags: [
                    on(m.unlit),
                    on(m.texture.is_some()),
                    on(m.normal_map.is_some()),
                    on(m.arm.is_some()),
                ],
                pbr: [m.roughness, m.metallic, 0.0, 0.0],
                emissive: [
                    e[0] * m.emissive_strength,
                    e[1] * m.emissive_strength,
                    e[2] * m.emissive_strength,
                    0.0,
                ],
                skin: if mesh.is_skinned() {
                    skins.get(&i).copied().unwrap_or([0; 4])
                } else {
                    [0; 4]
                },
            }
        };
        let mut data: Vec<GInstance> = Vec::with_capacity(order.len());
        let mut draws: Vec<Draw> = Vec::new();
        for &(_, i, mat) in &order {
            data.push(instance(i, &scene.instances[i].mesh));
            let mesh = scene.instances[i].mesh.id();
            let cutout = scene.instances[i].material.is_cutout();
            match draws.last_mut() {
                Some(d) if d.mesh == mesh && d.mat == mat && d.cutout == cutout => d.count += 1,
                _ => draws.push(Draw {
                    mesh,
                    mat,
                    cutout,
                    first: (data.len() - 1) as u32,
                    count: 1,
                }),
            }
        }
        let mut shadow_data: Vec<GInstance> = Vec::with_capacity(shadow_order.len());
        let mut shadow_draws: Vec<Vec<(u64, u32, u32)>> = vec![Vec::new(); light_frusta.len()];
        for &(c, _, i) in &shadow_order {
            let Some(caster) = scene.instances[i].shadow_mesh() else {
                continue;
            };
            shadow_data.push(instance(i, caster));
            let mesh = caster.id();
            let first = (shadow_data.len() - 1) as u32;
            match shadow_draws[c].last_mut() {
                Some(d) if d.0 == mesh && d.1 + d.2 == first => d.2 += 1,
                _ => shadow_draws[c].push((mesh, first, 1)),
            }
        }
        let slot = &mut self.slots[k];
        let grow = |buf: &mut wgpu::Buffer, cap: &mut usize, n: usize, label| {
            if n > *cap {
                *cap = n.next_power_of_two();
                *buf = buffer(
                    &gpu.device,
                    label,
                    (*cap * std::mem::size_of::<GInstance>()) as u64,
                    wgpu::BufferUsages::STORAGE,
                );
            }
        };
        grow(
            &mut slot.instances,
            &mut slot.instance_cap,
            data.len(),
            "mesh instances",
        );
        grow(
            &mut slot.shadow_instances,
            &mut slot.shadow_cap,
            shadow_data.len(),
            "mesh shadow instances",
        );
        if pose_data.len() > slot.pose_cap {
            slot.pose_cap = pose_data.len().next_power_of_two();
            slot.poses = buffer(
                &gpu.device,
                "mesh poses",
                (slot.pose_cap * 64) as u64,
                wgpu::BufferUsages::STORAGE,
            );
        }
        if !pose_data.is_empty() {
            gpu.queue
                .write_buffer(&slot.poses, 0, bytemuck::cast_slice(&pose_data));
        }
        let group = |instances: &wgpu::Buffer| {
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("mesh instances"),
                layout: &self.skin_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: instances.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: slot.poses.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.baked_buf.as_entire_binding(),
                    },
                ],
            })
        };
        slot.skin_group = Some(group(&slot.instances));
        slot.shadow_skin_group = Some(group(&slot.shadow_instances));
        if !data.is_empty() {
            gpu.queue
                .write_buffer(&slot.instances, 0, bytemuck::cast_slice(&data));
        }
        if !shadow_data.is_empty() {
            gpu.queue.write_buffer(
                &slot.shadow_instances,
                0,
                bytemuck::cast_slice(&shadow_data),
            );
        }
        for (c, b) in sh.cascades.iter().zip(&slot.shadow_globals) {
            gpu.queue
                .write_buffer(b, 0, bytemuck::cast_slice(&c.view_proj.to_cols_array()));
        }
        let mut g = Globals::zeroed();
        let v4 = |v: termarc_core::Vec3, w: f32| [v.x, v.y, v.z, w];
        g.view_proj = scene.camera.view_projection(aspect).to_cols_array();
        g.eye = v4(sh.eye, sh.pixel_angle);
        g.forward = v4(
            sh.forward,
            f32::from(u8::from(sh.quality == Quality::Simple)),
        );
        g.right = v4(sh.right, sh.half_extent.0);
        g.up = v4(sh.up, sh.half_extent.1);
        g.to_sun = v4(sh.to_sun, sh.shafts);
        g.sun = [sh.sun[0], sh.sun[1], sh.sun[2], sh.env_intensity];
        g.ambient = [
            sh.ambient[0],
            sh.ambient[1],
            sh.ambient[2],
            f32::from(u8::from(sh.environment.is_some())),
        ];
        g.fog = [sh.fog[0], sh.fog[1], sh.fog[2], sh.fog_density];
        g.fog2 = [
            sh.fog_falloff,
            sh.fog_height,
            sh.lamps.len() as f32,
            sh.cascades.len() as f32,
        ];
        g.sky = [sh.sky[0], sh.sky[1], sh.sky[2], shadow_res as f32];
        g.size = [w as f32, h as f32, 0.0, 0.0];
        for (i, c) in sh.cascades.iter().enumerate() {
            g.cascades[i] = c.view_proj.to_cols_array();
            g.splits[i] = c.split;
            g.texels[i] = c.texel;
        }
        for (i, l) in sh.lamps.iter().enumerate() {
            g.lamps[i] = Lamp {
                pos_r: v4(l.pos, l.radius),
                color: [l.color[0], l.color[1], l.color[2], 0.0],
            };
        }
        gpu.queue
            .write_buffer(&slot.globals, 0, bytemuck::bytes_of(&g));
        let p = &scene.post;
        let bloom_levels = if p.bloom > 0.0 && scene.quality == Quality::Full {
            slot.bloom.len()
        } else {
            0
        };
        for (i, b) in slot.bloom.iter().enumerate().take(bloom_levels) {
            let info = [
                f32::from(u8::from(i == 0)),
                p.exposure,
                p.bloom_threshold,
                0.0,
            ];
            gpu.queue
                .write_buffer(&b.info, 0, bytemuck::cast_slice(&info));
        }
        let (lo, hi) = crate::gridview::dest_px(at, dest);
        let tint = termarc_render::light::linear(p.tint);
        let c = Comp {
            grid: [x0 as f32, y0 as f32, w as f32, h as f32],
            clip: [at.clip.0.x, at.clip.0.y, at.clip.1.x, at.clip.1.y],
            dest: [lo.x, lo.y, hi.x, hi.y],
            post: [
                p.exposure,
                p.bloom,
                p.bloom_threshold,
                f32::from(u8::from(p.tonemap)),
            ],
            post2: [p.saturation, bloom_levels as f32, 0.0, 0.0],
            tint: [tint[0], tint[1], tint[2], 1.0],
        };
        gpu.queue
            .write_buffer(&slot.comp, 0, bytemuck::bytes_of(&c));
        slot.clear = wgpu::Color {
            r: f64::from(sh.sky[0]),
            g: f64::from(sh.sky[1]),
            b: f64::from(sh.sky[2]),
            a: 1.0,
        };
        stats.scenes += 1;
        stats.instances += data.len();
        stats.triangles += order
            .iter()
            .map(|o| scene.instances[o.1].mesh.triangles())
            .sum::<usize>();
        slot.draws = draws;
        slot.shadow_draws = shadow_draws;
        slot.cascades = sh.cascades.len();
        slot.bloom_levels = bloom_levels;
        slot.env = env;
        slot.has_env = env != 0;
        slot.live = true;
        true
    }

    /// Record the offscreen passes of the first `n` scenes (before the frame's render pass).
    pub fn encode(&self, enc: &mut wgpu::CommandEncoder, n: usize) {
        for slot in self.slots.iter().take(n).filter(|s| s.live) {
            for c in 0..slot.cascades {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("mesh shadow"),
                    color_attachments: &[],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: &slot.shadow_layers[c],
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(1.0),
                            store: wgpu::StoreOp::Store,
                        }),
                        stencil_ops: None,
                    }),
                    ..Default::default()
                });
                let Some(skin) = &slot.shadow_skin_group else {
                    continue;
                };
                pass.set_pipeline(&self.shadow);
                pass.set_bind_group(0, &slot.shadow_groups[c], &[]);
                pass.set_bind_group(3, skin, &[]);
                for &(mesh, first, count) in slot.shadow_draws.get(c).into_iter().flatten() {
                    let Some(m) = self.meshes.get(&mesh).filter(|m| m.count > 0) else {
                        continue;
                    };
                    pass.set_vertex_buffer(0, m.vertices.slice(..));
                    pass.set_index_buffer(m.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..m.count, 0, first..first + count);
                }
            }
            {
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
                let Some(env) = self.envs.get(&slot.env).or_else(|| self.envs.get(&0)) else {
                    continue;
                };
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &slot.globals_group, &[]);
                pass.set_bind_group(2, &env.value, &[]);
                if let Some(skin) = &slot.skin_group {
                    pass.set_bind_group(3, skin, &[]);
                }
                for d in &slot.draws {
                    let (Some(m), Some(t)) = (self.meshes.get(&d.mesh), self.materials.get(&d.mat))
                    else {
                        continue;
                    };
                    if m.count == 0 {
                        continue;
                    }
                    pass.set_pipeline(if d.cutout {
                        &self.cutout
                    } else {
                        &self.pipeline
                    });
                    pass.set_bind_group(1, &t.value, &[]);
                    pass.set_vertex_buffer(0, m.vertices.slice(..));
                    pass.set_index_buffer(m.indices.slice(..), wgpu::IndexFormat::Uint32);
                    pass.draw_indexed(0..m.count, 0, d.first..d.first + d.count);
                }
                if slot.has_env {
                    if let Some(plain) = &self.plain {
                        pass.set_pipeline(&self.sky);
                        pass.set_bind_group(1, plain, &[]);
                        pass.draw(0..3, 0..1);
                    }
                }
            }
            for b in slot.bloom.iter().take(slot.bloom_levels) {
                let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("mesh bloom"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &b.view,
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    ..Default::default()
                });
                pass.set_pipeline(&self.bloom);
                pass.set_bind_group(0, &b.group, &[]);
                pass.draw(0..3, 0..1);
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
