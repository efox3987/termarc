//! [`FrameRenderer`]: a whole [`Frame`] on the GPU (cell bands, shapes, points and images,
//! in z order) in one render pass.

use std::ops::Range;

use termarc_render::{CellBuffer, DrawCmd, Frame};

use crate::cells::{CellPass, DEFAULT_BG, Layout, UploadStats};
use crate::device::{Gpu, srgb_to_linear_color};
use crate::font::Fonts;
use crate::frame::{Band, bands};
use crate::gridview::{GridViewPass, ViewUploads};
use crate::images::{ImageInst, ImagePass, ImageUploads, image_inst};
use crate::light::{LightPass, LightUploads};
use crate::mesh::{MeshPass, MeshUploads};
use crate::shapes::{Placement, Prim, ShapePass, push_cmd};
use crate::timer::{GpuTimer, GpuTimes};

/// One step of the draw plan, in order.
#[derive(Clone, Debug, PartialEq)]
enum Step {
    Cells(usize),
    Shapes(Range<u32>),
    Image { inst: u32, id: u64 },
    Light(usize),
    View(usize),
    Scene(usize),
}

/// What the last frame did.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FrameStats {
    /// Bands (cell runs and pixel runs).
    pub bands: usize,
    /// Cell bands.
    pub cell_bands: usize,
    /// Shape and point primitives.
    pub prims: usize,
    /// Image draws.
    pub images: usize,
    /// Draw calls.
    pub draws: usize,
    /// Upload stats of the first cell band.
    pub cells: UploadStats,
    /// Image uploads.
    pub image_uploads: ImageUploads,
    /// Light maps traced and occluder uploads.
    pub lights: LightUploads,
    /// Grid views drawn and their uploads.
    pub views: ViewUploads,
    /// Mesh scenes drawn and their uploads.
    pub meshes: MeshUploads,
}

/// Draws whole frames.
pub struct FrameRenderer {
    cells: CellPass,
    shapes: ShapePass,
    images: ImagePass,
    lights: LightPass,
    light_count: usize,
    views: GridViewPass,
    view_count: usize,
    meshes: MeshPass,
    mesh_count: usize,
    buffers: Vec<CellBuffer>,
    prims: Vec<Prim>,
    verts: Vec<[f32; 2]>,
    insts: Vec<ImageInst>,
    plan: Vec<Step>,
    timer: Option<GpuTimer>,
}

impl FrameRenderer {
    /// A renderer for targets of `format`, drawing glyphs from `fonts` at `font_px` pixels
    /// per em.
    pub fn new(
        gpu: &Gpu,
        format: wgpu::TextureFormat,
        fonts: Fonts,
        font_px: f32,
    ) -> FrameRenderer {
        FrameRenderer {
            cells: CellPass::new(gpu, format, fonts, font_px),
            shapes: ShapePass::new(gpu, format),
            images: ImagePass::new(gpu, format),
            lights: LightPass::new(gpu, format),
            light_count: 0,
            views: GridViewPass::new(gpu, format),
            view_count: 0,
            meshes: MeshPass::new(gpu, format),
            mesh_count: 0,
            buffers: Vec::new(),
            prims: Vec::new(),
            verts: Vec::new(),
            insts: Vec::new(),
            plan: Vec::new(),
            timer: None,
        }
    }

    /// The cell renderer (glyph cache, font size).
    pub fn cells(&mut self) -> &mut CellPass {
        &mut self.cells
    }

    /// Forget previous frames: everything is uploaded again.
    pub fn invalidate(&mut self) {
        self.cells.invalidate();
    }

    /// The minimum pixels per light-map texel (default 1; the map is otherwise sized to
    /// the occluder grid).
    pub fn set_light_downscale(&mut self, down: u32) {
        self.lights.down = down.max(1);
    }

    /// The minimum pixels per light-map texel.
    pub fn light_downscale(&self) -> u32 {
        self.lights.down
    }

    /// Image textures currently held.
    pub fn image_textures(&self) -> usize {
        self.images.texture_count()
    }

    /// Upload everything `frame` needs and plan its draws.
    pub fn prepare(&mut self, gpu: &Gpu, frame: &Frame, layout: Layout) -> FrameStats {
        let bands = bands(frame);
        self.images.begin_frame();
        self.lights.begin_frame();
        self.views.begin_frame();
        self.meshes.begin_frame();
        let mut stats = FrameStats {
            bands: bands.len(),
            ..Default::default()
        };
        // a glyph-cache flush while preparing a later band makes earlier bands' glyph codes
        // stale: prepare them all again (the second time everything fits)
        for _ in 0..2 {
            let flushes = self.cells.flushes();
            self.plan.clear();
            self.prims.clear();
            self.verts.clear();
            self.insts.clear();
            stats.image_uploads = ImageUploads::default();
            self.light_count = 0;
            self.view_count = 0;
            self.mesh_count = 0;
            // a retry finds everything uploaded: keep the bytes, recount the draws
            stats.meshes = MeshUploads {
                mesh_bytes: stats.meshes.mesh_bytes,
                texture_bytes: stats.meshes.texture_bytes,
                ..MeshUploads::default()
            };
            let mut cell_band = 0;
            for (i, band) in bands.iter().enumerate() {
                match band {
                    Band::Cells(c) => {
                        if self.buffers.len() <= cell_band {
                            self.buffers.push(CellBuffer::new(frame.size()));
                        }
                        let buf = &mut self.buffers[cell_band];
                        buf.render(c.frame());
                        self.cells.prepare_band(gpu, cell_band, buf, layout, i > 0);
                        if cell_band == 0 {
                            stats.cells = self.cells.last_upload();
                        }
                        self.plan.push(Step::Cells(cell_band));
                        cell_band += 1;
                    }
                    Band::Pixels(items) => {
                        for item in items {
                            let at = Placement::of(item.layer, &layout, frame.size());
                            if let DrawCmd::GridView { view, dest, .. } = item.cmd {
                                let k = self.view_count;
                                self.views
                                    .prepare(gpu, k, view, *dest, &at, &mut stats.views);
                                self.view_count += 1;
                                self.plan.push(Step::View(k));
                                continue;
                            }
                            if let DrawCmd::Scene3D { scene, dest } = item.cmd {
                                let k = self.mesh_count;
                                if self
                                    .meshes
                                    .prepare(gpu, k, scene, *dest, &at, &mut stats.meshes)
                                {
                                    self.mesh_count += 1;
                                    self.plan.push(Step::Scene(k));
                                }
                                continue;
                            }
                            if let DrawCmd::Light(scene) = item.cmd {
                                let k = self.light_count;
                                self.lights.prepare(
                                    gpu,
                                    k,
                                    scene,
                                    &at,
                                    layout.target,
                                    &mut stats.lights,
                                );
                                self.light_count += 1;
                                self.plan.push(Step::Light(k));
                                continue;
                            }
                            if let DrawCmd::Image {
                                image,
                                dest,
                                src,
                                sampling,
                                ..
                            } = item.cmd
                            {
                                self.images.sync(gpu, image, &mut stats.image_uploads);
                                self.plan.push(Step::Image {
                                    inst: self.insts.len() as u32,
                                    id: image.id(),
                                });
                                self.insts
                                    .push(image_inst(image, *dest, *src, *sampling, &at));
                                continue;
                            }
                            let start = self.prims.len() as u32;
                            if push_cmd(item.cmd, &at, &mut self.prims, &mut self.verts) == 0 {
                                continue;
                            }
                            let end = self.prims.len() as u32;
                            match self.plan.last_mut() {
                                Some(Step::Shapes(r)) if r.end == start => r.end = end,
                                _ => self.plan.push(Step::Shapes(start..end)),
                            }
                        }
                    }
                }
            }
            stats.cell_bands = cell_band;
            // occluder uploads happen once (a second pass finds them current); maps per pass
            stats.lights.maps = self.light_count;
            if self.cells.flushes() == flushes {
                break;
            }
        }
        self.shapes
            .prepare(gpu, layout.target, &self.prims, &self.verts);
        self.images.prepare(gpu, layout.target, &self.insts);
        stats.prims = self.prims.len();
        stats.images = self.insts.len();
        stats.draws = self.plan.len();
        stats
    }

    /// Record the planned draws.
    pub fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        for step in &self.plan {
            match step {
                Step::Cells(band) => self.cells.draw_band(*band, pass),
                Step::Shapes(r) => self.shapes.draw(pass, r.clone()),
                Step::Image { inst, id } => self.images.draw(pass, *inst, *id),
                Step::Light(k) => self.lights.draw(pass, *k),
                Step::View(k) => self.views.draw(pass, *k),
                Step::Scene(k) => self.meshes.draw(pass, *k),
            }
        }
    }

    /// Record the work the planned draws need before the frame's render pass: light
    /// tracing, and each mesh scene's offscreen pass.
    pub fn encode_compute(&self, enc: &mut wgpu::CommandEncoder) {
        let ts = self.timer.as_ref().and_then(GpuTimer::compute_writes);
        self.lights.encode(enc, self.light_count, ts);
        self.meshes.encode(enc, self.mesh_count);
    }

    /// Meshes and textures the mesh pass holds on the GPU.
    pub fn mesh_cache(&self) -> (usize, usize) {
        self.meshes.cached()
    }

    /// Measure GPU pass times (if the device supports timestamp queries). Returns whether
    /// timing is on.
    pub fn enable_timing(&mut self, gpu: &Gpu) -> bool {
        if self.timer.is_none() {
            self.timer = GpuTimer::new(gpu);
        }
        self.timer.is_some()
    }

    /// The latest GPU pass times (a frame or two behind; never blocks).
    pub fn gpu_times(&mut self, gpu: &Gpu) -> Option<GpuTimes> {
        self.timer.as_mut().and_then(|t| t.poll(gpu))
    }

    /// Prepare and draw `frame` into `target`, cleared to the default background first.
    pub fn render_to(
        &mut self,
        gpu: &Gpu,
        frame: &Frame,
        layout: Layout,
        target: &wgpu::TextureView,
    ) -> FrameStats {
        let stats = self.prepare(gpu, frame, layout);
        let (r, g, b) = DEFAULT_BG;
        let mut enc = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame"),
            });
        if let Some(t) = &mut self.timer {
            t.begin(self.light_count > 0);
        }
        self.encode_compute(&mut enc);
        {
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                timestamp_writes: self.timer.as_ref().and_then(GpuTimer::render_writes),
                label: Some("frame"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: target,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(srgb_to_linear_color([r, g, b, 255])),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            });
            self.draw(&mut pass);
        }
        if let Some(t) = &self.timer {
            t.resolve(&mut enc);
        }
        gpu.queue.submit([enc.finish()]);
        if let Some(t) = &mut self.timer {
            t.after_submit();
        }
        stats
    }
}
