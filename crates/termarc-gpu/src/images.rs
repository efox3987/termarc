//! Images on the GPU: one texture per [`Image`], uploaded only where it changed since the
//! version this backend last saw, drawn as a quad per image command.

use std::collections::HashMap;

use bytemuck::{Pod, Zeroable};
use termarc_core::Vec2;
use termarc_render::{Image, ImageChange, ImageRect, Sampling};

use crate::cells::PREMULTIPLIED;
use crate::device::Gpu;
use crate::shapes::Placement;

/// One image draw as the shader sees it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct ImageInst {
    /// Destination in layer units: min.xy, max.xy.
    pub dest: [f32; 4],
    /// Units → pixels: scale.xy, offset.zw.
    pub xf: [f32; 4],
    /// Clip rect in pixels.
    pub clip: [f32; 4],
    /// Source region in texels: x, y, w, h.
    pub src: [f32; 4],
    /// Texture width, height, linear (1) or nearest (0), alpha.
    pub tex: [f32; 4],
}

/// The instance for drawing `image` into `dest`.
pub fn image_inst(
    image: &Image,
    dest: (Vec2, Vec2),
    src: Option<ImageRect>,
    sampling: Sampling,
    at: &Placement,
) -> ImageInst {
    let (w, h) = image.size();
    let (sx, sy, sw, sh) = src.unwrap_or((0, 0, w, h));
    let (pos, size) = dest;
    ImageInst {
        dest: [pos.x, pos.y, pos.x + size.x, pos.y + size.y],
        xf: [at.scale.x, at.scale.y, at.offset.x, at.offset.y],
        clip: [at.clip.0.x, at.clip.0.y, at.clip.1.x, at.clip.1.y],
        src: [sx as f32, sy as f32, sw as f32, sh as f32],
        tex: [
            w as f32,
            h as f32,
            if sampling == Sampling::Linear {
                1.0
            } else {
                0.0
            },
            1.0,
        ],
    }
}

struct GpuImage {
    texture: wgpu::Texture,
    bind_group: wgpu::BindGroup,
    version: u64,
    size: (u32, u32),
    used: u64,
}

/// Bytes uploaded to image textures by the last `prepare`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ImageUploads {
    /// Bytes written.
    pub bytes: usize,
    /// Textures (re)created.
    pub created: usize,
}

/// GPU resources of the image pass and the texture cache.
pub struct ImagePass {
    pipeline: wgpu::RenderPipeline,
    layout0: wgpu::BindGroupLayout,
    layout1: wgpu::BindGroupLayout,
    uniform: wgpu::Buffer,
    insts: wgpu::Buffer,
    cap: usize,
    sampler: wgpu::Sampler,
    group0: wgpu::BindGroup,
    textures: HashMap<u64, GpuImage>,
    frame: u64,
}

impl ImagePass {
    /// The pass, for targets of `format`.
    pub fn new(gpu: &Gpu, format: wgpu::TextureFormat) -> ImagePass {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("images"),
            source: wgpu::ShaderSource::Wgsl(include_str!("images.wgsl").into()),
        });
        let vf = wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT;
        let layout0 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("images"),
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
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: vf,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Storage { read_only: true },
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        });
        let layout1 = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("image texture"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("images"),
            bind_group_layouts: &[Some(&layout0), Some(&layout1)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("images"),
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
            label: Some("images target"),
            size: 16,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("image linear"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let insts = Self::inst_buffer(gpu, 16);
        let group0 = Self::bind0(gpu, &layout0, &uniform, &insts, &sampler);
        ImagePass {
            pipeline,
            layout0,
            layout1,
            uniform,
            insts,
            cap: 16,
            sampler,
            group0,
            textures: HashMap::new(),
            frame: 0,
        }
    }

    fn inst_buffer(gpu: &Gpu, n: usize) -> wgpu::Buffer {
        gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("image instances"),
            size: (n * std::mem::size_of::<ImageInst>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    fn bind0(
        gpu: &Gpu,
        layout: &wgpu::BindGroupLayout,
        uniform: &wgpu::Buffer,
        insts: &wgpu::Buffer,
        sampler: &wgpu::Sampler,
    ) -> wgpu::BindGroup {
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("images"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: insts.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(sampler),
                },
            ],
        })
    }

    /// Make sure `image`'s texture holds its current pixels, uploading what changed.
    pub fn sync(&mut self, gpu: &Gpu, image: &Image, stats: &mut ImageUploads) {
        let size = image.size();
        let frame = self.frame;
        let fresh = match self.textures.get(&image.id()) {
            Some(t) => t.size != size,
            None => true,
        };
        if fresh {
            let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("image"),
                size: wgpu::Extent3d {
                    width: size.0.max(1),
                    height: size.1.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("image texture"),
                layout: &self.layout1,
                entries: &[wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                }],
            });
            self.textures.insert(
                image.id(),
                GpuImage {
                    texture,
                    bind_group,
                    version: 0,
                    size,
                    used: frame,
                },
            );
            stats.created += 1;
        }
        let t = self.textures.get_mut(&image.id()).expect("inserted above");
        t.used = frame;
        let region = match image.changes_since(t.version) {
            ImageChange::None => return,
            ImageChange::All => (0, 0, size.0, size.1),
            ImageChange::Region(r) => r,
        };
        let (x, y, w, h) = region;
        if w == 0 || h == 0 || size.0 == 0 || size.1 == 0 {
            t.version = image.version();
            return;
        }
        image.read(|d| {
            let stride = d.width() * 4;
            let start = (y * stride + x * 4) as usize;
            let end = ((y + h - 1) * stride + (x + w) * 4) as usize;
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &t.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d { x, y, z: 0 },
                    aspect: wgpu::TextureAspect::All,
                },
                &d.rgba()[start..end],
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
            stats.bytes += (w * h * 4) as usize;
            t.version = d.version();
        });
    }

    /// Start a frame: textures not used for a while are released.
    pub fn begin_frame(&mut self) {
        self.frame += 1;
        let frame = self.frame;
        self.textures.retain(|_, t| frame - t.used < 120);
    }

    /// Upload this frame's instances.
    pub fn prepare(&mut self, gpu: &Gpu, target: (u32, u32), insts: &[ImageInst]) {
        if insts.len() > self.cap {
            self.cap = insts.len().next_power_of_two();
            self.insts = Self::inst_buffer(gpu, self.cap);
            self.group0 = Self::bind0(
                gpu,
                &self.layout0,
                &self.uniform,
                &self.insts,
                &self.sampler,
            );
        }
        if !insts.is_empty() {
            gpu.queue
                .write_buffer(&self.insts, 0, bytemuck::cast_slice(insts));
        }
        let u: [f32; 4] = [target.0 as f32, target.1 as f32, 0.0, 0.0];
        gpu.queue
            .write_buffer(&self.uniform, 0, bytemuck::cast_slice(&u));
    }

    /// Draw instance `index`, which shows the image with id `image`.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>, index: u32, image: u64) {
        let Some(t) = self.textures.get(&image) else {
            return;
        };
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.group0, &[]);
        pass.set_bind_group(1, &t.bind_group, &[]);
        pass.draw(0..6, index..index + 1);
    }

    /// Textures currently held.
    pub fn texture_count(&self) -> usize {
        self.textures.len()
    }
}
