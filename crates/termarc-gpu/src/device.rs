//! The GPU device, offscreen render targets and readback.
//!
//! Tests and tools render into an [`Offscreen`] target and read the pixels back, so every pass
//! can be checked against its CPU reference without a window.

use std::sync::OnceLock;

use termarc_core::{Error, Result};

/// Colour format of every render target: 8-bit sRGB, so blending happens in linear space and
/// readback returns display-ready bytes.
pub const TARGET_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// An adapter, device and queue.
pub struct Gpu {
    /// The wgpu instance.
    pub instance: wgpu::Instance,
    /// The chosen adapter.
    pub adapter: wgpu::Adapter,
    /// The logical device.
    pub device: wgpu::Device,
    /// Its queue.
    pub queue: wgpu::Queue,
}

impl std::fmt::Debug for Gpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let info = self.adapter.get_info();
        write!(f, "Gpu({} via {:?})", info.name, info.backend)
    }
}

impl Gpu {
    /// Open the best available adapter, optionally one that can draw to `surface`.
    pub fn new(instance: wgpu::Instance, surface: Option<&wgpu::Surface<'_>>) -> Result<Gpu> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: surface,
            apply_limit_buckets: false,
        }))
        .map_err(|e| {
            Error::backend(format!(
                "no GPU adapter ({e}); run without --gpu to use the terminal renderer"
            ))
        })?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("termarc"),
            // pass timings when the adapter has them (the F3 overlay and benchmarks)
            required_features: adapter.features() & wgpu::Features::TIMESTAMP_QUERY,
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            ..Default::default()
        }))
        .map_err(|e| Error::backend(format!("GPU device: {e}")))?;
        Ok(Gpu {
            instance,
            adapter,
            device,
            queue,
        })
    }

    /// A headless GPU (no window), or `None` if this machine has no adapter.
    pub fn headless() -> Option<Gpu> {
        let instance =
            wgpu::Instance::new(wgpu::InstanceDescriptor::new_without_display_handle_from_env());
        Gpu::new(instance, None).ok()
    }

    /// Adapter name and backend, for logs and test output.
    pub fn describe(&self) -> String {
        let info = self.adapter.get_info();
        format!("{} ({:?}, {:?})", info.name, info.backend, info.device_type)
    }
}

/// One headless GPU shared by every test in a binary (creating devices is slow).
///
/// Returns `None` when there is no adapter, unless `TERMARC_GPU_REQUIRED` is set, in which case
/// it panics: CI sets it so GPU tests can never pass by silently not running.
pub fn shared() -> Option<&'static Gpu> {
    static GPU: OnceLock<Option<Gpu>> = OnceLock::new();
    let gpu = GPU.get_or_init(|| {
        let gpu = Gpu::headless();
        match &gpu {
            Some(g) => eprintln!("termarc-gpu: testing on {}", g.describe()),
            None => eprintln!("termarc-gpu: no GPU adapter; GPU tests skipped"),
        }
        gpu
    });
    if gpu.is_none() && std::env::var_os("TERMARC_GPU_REQUIRED").is_some() {
        panic!("TERMARC_GPU_REQUIRED is set but no GPU adapter is available");
    }
    gpu.as_ref()
}

/// An offscreen colour target that can be read back.
pub struct Offscreen {
    /// The texture.
    pub texture: wgpu::Texture,
    /// A view of it.
    pub view: wgpu::TextureView,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

impl Offscreen {
    /// A `width`×`height` target in [`TARGET_FORMAT`].
    pub fn new(gpu: &Gpu, width: u32, height: u32) -> Offscreen {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen"),
            size: wgpu::Extent3d {
                width: width.max(1),
                height: height.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: TARGET_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Offscreen {
            texture,
            view,
            width: width.max(1),
            height: height.max(1),
        }
    }

    /// Fill the target with one colour (sRGB bytes).
    pub fn clear(&self, gpu: &Gpu, rgba: [u8; 4]) {
        let mut enc = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("clear"),
            });
        {
            let _pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("clear"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(srgb_to_linear_color(rgba)),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
        }
        gpu.queue.submit([enc.finish()]);
    }

    /// Read the pixels back as tightly packed RGBA8 rows (sRGB bytes).
    pub fn read(&self, gpu: &Gpu) -> Vec<u8> {
        read_texture(gpu, &self.texture, self.width, self.height)
    }
}

/// Copy a whole RGBA8 texture back to the CPU, removing the 256-byte row padding wgpu needs.
pub fn read_texture(gpu: &Gpu, texture: &wgpu::Texture, width: u32, height: u32) -> Vec<u8> {
    let unpadded = width * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded = unpadded.div_ceil(align) * align;
    let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: u64::from(padded * height),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut enc = gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("readback"),
        });
    enc.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(height),
            },
        },
        wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        },
    );
    gpu.queue.submit([enc.finish()]);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |r| r.expect("map readback buffer"));
    gpu.device
        .poll(wgpu::PollType::wait_indefinitely())
        .expect("wait for readback");
    let data = slice.get_mapped_range().expect("mapped readback");
    let mut out = Vec::with_capacity((unpadded * height) as usize);
    for row in data.chunks(padded as usize) {
        out.extend_from_slice(&row[..unpadded as usize]);
    }
    drop(data);
    buffer.unmap();
    out
}

/// The sRGB→linear transfer function, per channel (0..=1).
pub fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// An sRGB byte colour as a linear wgpu clear colour.
pub fn srgb_to_linear_color([r, g, b, a]: [u8; 4]) -> wgpu::Color {
    let lin = |v: u8| f64::from(srgb_to_linear(f32::from(v) / 255.0));
    wgpu::Color {
        r: lin(r),
        g: lin(g),
        b: lin(b),
        a: f64::from(a) / 255.0,
    }
}
