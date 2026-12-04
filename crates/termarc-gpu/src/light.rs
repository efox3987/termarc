//! Ray-traced lighting on the GPU: a compute pass traces a light map (the same algorithm as
//! `termarc-light`'s CPU tracer, per texel, lights culled per 8×8 tile), then a full-screen
//! pass multiplies (or adds) it onto everything drawn beneath.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use termarc_render::light::{GridChange, LightMode, LightScene, Occluders, linear};

use crate::device::Gpu;
use crate::shapes::Placement;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Params {
    map: [u32; 2],
    occ: [u32; 2],
    xf: [f32; 4],
    ambient: [f32; 3],
    count: u32,
    down: f32,
    samples: u32,
    _pad: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct GLight {
    a: [f32; 4],
    b: [f32; 4],
    c: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Comp {
    clip: [f32; 4],
    down: f32,
    mode: u32,
    map: [u32; 2],
}

/// Pixels per light-map texel for a light drawn at `at`: at least `min_down`, and coarse
/// enough that one occluder cell spans about [`TEXELS_PER_CELL`] texels (finer adds cost but
/// no detail: the map is filtered bilinearly).
pub fn downscale_for(at: &Placement, min_down: u32) -> u32 {
    let px_per_cell = at.scale.x.abs().min(at.scale.y.abs());
    let fit = (px_per_cell / TEXELS_PER_CELL).floor().clamp(1.0, 16.0) as u32;
    fit.max(min_down.max(1))
}

/// Target light-map texels across one occluder cell.
pub const TEXELS_PER_CELL: f32 = 1.0;

/// The light map's size for a target: one texel per `down` pixels, rounded up.
pub fn map_size(target: (u32, u32), down: u32) -> (u32, u32) {
    let d = down.max(1);
    (target.0.div_ceil(d).max(1), target.1.div_ceil(d).max(1))
}

/// The layer unit at the centre of light-map texel (`tx`, `ty`), as the shader computes it.
pub fn texel_unit(at: &Placement, down: u32, tx: u32, ty: u32) -> termarc_core::Vec2 {
    let d = down.max(1) as f32;
    at.to_units(termarc_core::Vec2::new(
        (tx as f32 + 0.5) * d,
        (ty as f32 + 0.5) * d,
    ))
}

struct OccTexture {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    size: (u32, u32),
    version: u64,
    used: u64,
}

/// One light command's resources this frame.
struct Slot {
    params: wgpu::Buffer,
    comp: wgpu::Buffer,
    lights: wgpu::Buffer,
    light_cap: usize,
    map: Option<(wgpu::Texture, wgpu::TextureView, (u32, u32))>,
    trace_group: Option<wgpu::BindGroup>,
    comp_group: Option<wgpu::BindGroup>,
    dispatch: (u32, u32),
    mode: LightMode,
}

/// Bytes uploaded to occluder textures by the last frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LightUploads {
    /// Occluder bytes written.
    pub occluder_bytes: usize,
    /// Light maps traced.
    pub maps: usize,
}

/// GPU resources of the light pass.
pub struct LightPass {
    trace: wgpu::ComputePipeline,
    trace_layout: wgpu::BindGroupLayout,
    multiply: wgpu::RenderPipeline,
    add: wgpu::RenderPipeline,
    comp_layout: wgpu::BindGroupLayout,
    slots: Vec<Slot>,
    occluders: HashMap<u64, OccTexture>,
    frame: u64,
    /// The minimum pixels per light-map texel (see [`downscale_for`]).
    pub down: u32,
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

impl LightPass {
    /// The pass, for targets of `format`.
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> LightPass {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("light"),
            source: wgpu::ShaderSource::Wgsl(include_str!("light.wgsl").into()),
        });
        let cs = wgpu::ShaderStages::COMPUTE;
        let trace_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("light trace"),
            entries: &[
                uniform_entry(0, cs),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: cs,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: cs,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: cs,
                    ty: wgpu::BindingType::StorageTexture {
                        access: wgpu::StorageTextureAccess::WriteOnly,
                        format: wgpu::TextureFormat::Rgba16Float,
                        view_dimension: wgpu::TextureViewDimension::D2,
                    },
                    count: None,
                },
            ],
        });
        let trace_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("light trace"),
            bind_group_layouts: &[Some(&trace_layout)],
            immediate_size: 0,
        });
        let trace = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("light trace"),
            layout: Some(&trace_pl),
            module: &shader,
            entry_point: Some("trace"),
            compilation_options: Default::default(),
            cache: None,
        });
        let fs = wgpu::ShaderStages::FRAGMENT;
        let comp_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("light composite"),
            entries: &[
                uniform_entry(0, fs),
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: fs,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let comp_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("light composite"),
            bind_group_layouts: &[Some(&comp_layout)],
            immediate_size: 0,
        });
        let keep_alpha = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::Zero,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let composite = |blend: wgpu::BlendComponent, label: &str| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&comp_pl),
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
                    entry_point: Some("fs_composite"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: Some(wgpu::BlendState {
                            color: blend,
                            alpha: keep_alpha,
                        }),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        // src*dst + dst*src = 2·src·dst: the shader writes light/2
        let multiply = composite(
            wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::Dst,
                dst_factor: wgpu::BlendFactor::Src,
                operation: wgpu::BlendOperation::Add,
            },
            "light multiply",
        );
        let add = composite(
            wgpu::BlendComponent {
                src_factor: wgpu::BlendFactor::One,
                dst_factor: wgpu::BlendFactor::One,
                operation: wgpu::BlendOperation::Add,
            },
            "light add",
        );
        LightPass {
            trace,
            trace_layout,
            multiply,
            add,
            comp_layout,
            slots: Vec::new(),
            occluders: HashMap::new(),
            frame: 0,
            down: 1,
        }
    }

    /// Start a frame.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        let f = self.frame;
        self.occluders.retain(|_, o| f - o.used < 120);
    }

    fn sync_occluders(&mut self, gpu: &Gpu, occ: &Occluders, stats: &mut LightUploads) {
        let size = occ.size();
        let frame = self.frame;
        if self.occluders.get(&occ.id()).is_none_or(|t| t.size != size) {
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("occluders"),
                size: wgpu::Extent3d {
                    width: size.0.max(1),
                    height: size.1.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R8Uint,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            self.occluders.insert(
                occ.id(),
                OccTexture {
                    texture,
                    view,
                    size,
                    version: 0,
                    used: frame,
                },
            );
        }
        let t = self.occluders.get_mut(&occ.id()).expect("inserted above");
        t.used = frame;
        let (x, y, w, h) = match occ.changes_since(t.version) {
            GridChange::None => return,
            GridChange::All => (0, 0, size.0, size.1),
            GridChange::Region(x, y, w, h) => (x, y, w, h),
        };
        if w == 0 || h == 0 {
            t.version = occ.version();
            return;
        }
        occ.read(|d| {
            let stride = d.width();
            let start = (y * stride + x) as usize;
            let end = ((y + h - 1) * stride + x + w) as usize;
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &t.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x, y, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &d.cells()[start..end],
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(stride),
                    rows_per_image: None,
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            stats.occluder_bytes += (w * h) as usize;
            t.version = d.version();
        });
    }

    /// Prepare light command `k` of this frame: upload its lights and occluders and bind
    /// its light map (traced by [`LightPass::encode`]).
    pub fn prepare(
        &mut self,
        gpu: &Gpu,
        k: usize,
        scene: &LightScene,
        at: &Placement,
        target: (u32, u32),
        stats: &mut LightUploads,
    ) {
        self.sync_occluders(gpu, &scene.occluders, stats);
        while self.slots.len() <= k {
            let buf = |label, size, usage| {
                gpu.device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(label),
                    size,
                    usage,
                    mapped_at_creation: false,
                })
            };
            let u = wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST;
            self.slots.push(Slot {
                params: buf("light params", std::mem::size_of::<Params>() as u64, u),
                comp: buf("light composite", std::mem::size_of::<Comp>() as u64, u),
                lights: buf(
                    "lights",
                    16 * std::mem::size_of::<GLight>() as u64,
                    wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                ),
                light_cap: 16,
                map: None,
                trace_group: None,
                comp_group: None,
                dispatch: (0, 0),
                mode: LightMode::Multiply,
            });
        }
        let down = downscale_for(at, self.down);
        let (mw, mh) = map_size(target, down);
        let occ_view = &self.occluders[&scene.occluders.id()].view;
        let slot = &mut self.slots[k];
        let mut rebind = slot.trace_group.is_none();
        if scene.lights.len() > slot.light_cap {
            slot.light_cap = scene.lights.len().next_power_of_two();
            slot.lights = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("lights"),
                size: (slot.light_cap * std::mem::size_of::<GLight>()) as u64,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            rebind = true;
        }
        if slot.map.as_ref().is_none_or(|m| m.2 != (mw, mh)) {
            let tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("light map"),
                size: wgpu::Extent3d {
                    width: mw,
                    height: mh,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = tex.create_view(&Default::default());
            slot.map = Some((tex, view, (mw, mh)));
            rebind = true;
        }
        // the occluder texture may be new this frame: always rebind the trace group (cheap)
        let _ = rebind;
        let map_view = &slot.map.as_ref().expect("created above").1;
        slot.trace_group = Some(gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("light trace"),
            layout: &self.trace_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: slot.params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: slot.lights.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(occ_view),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(map_view),
                },
            ],
        }));
        slot.comp_group = Some(gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("light composite"),
            layout: &self.comp_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: slot.comp.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(map_view),
                },
            ],
        }));
        let lights: Vec<GLight> = scene
            .lights
            .iter()
            .map(|l| {
                let c = linear(l.color);
                let cone = l
                    .cone
                    .map_or([0.0; 4], |c| [c.direction, c.half_angle, c.softness, 1.0]);
                GLight {
                    a: [l.pos.x, l.pos.y, l.radius, l.intensity],
                    b: [c[0], c[1], c[2], l.size],
                    c: cone,
                }
            })
            .collect();
        if !lights.is_empty() {
            gpu.queue
                .write_buffer(&slot.lights, 0, bytemuck::cast_slice(&lights));
        }
        let (ow, oh) = scene.occluders.size();
        let p = Params {
            map: [mw, mh],
            occ: [ow, oh],
            xf: [at.scale.x, at.scale.y, at.offset.x, at.offset.y],
            ambient: linear(scene.ambient),
            count: lights.len() as u32,
            down: down as f32,
            samples: scene.samples.clamp(1, 16),
            _pad: [0; 2],
        };
        gpu.queue
            .write_buffer(&slot.params, 0, bytemuck::bytes_of(&p));
        let c = Comp {
            clip: [at.clip.0.x, at.clip.0.y, at.clip.1.x, at.clip.1.y],
            down: down as f32,
            mode: u32::from(scene.mode == LightMode::Add),
            map: [mw, mh],
        };
        gpu.queue
            .write_buffer(&slot.comp, 0, bytemuck::bytes_of(&c));
        slot.dispatch = (mw.div_ceil(8), mh.div_ceil(8));
        slot.mode = scene.mode;
    }

    /// Trace light maps `0..count` (before the render pass that composites them).
    pub fn encode(
        &self,
        enc: &mut wgpu::CommandEncoder,
        count: usize,
        timestamps: Option<wgpu::ComputePassTimestampWrites<'_>>,
    ) {
        if count == 0 {
            return;
        }
        let mut pass = enc.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("light trace"),
            timestamp_writes: timestamps,
        });
        pass.set_pipeline(&self.trace);
        for slot in &self.slots[..count] {
            if let Some(g) = &slot.trace_group {
                pass.set_bind_group(0, g, &[]);
                pass.dispatch_workgroups(slot.dispatch.0, slot.dispatch.1, 1);
            }
        }
    }

    /// Composite light map `k` onto the target.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, k: usize) {
        let Some(slot) = self.slots.get(k) else {
            return;
        };
        let Some(g) = &slot.comp_group else { return };
        pass.set_pipeline(match slot.mode {
            LightMode::Multiply => &self.multiply,
            LightMode::Add => &self.add,
        });
        pass.set_bind_group(0, g, &[]);
        pass.draw(0..3, 0..1);
    }
}
