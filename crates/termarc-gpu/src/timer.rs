//! GPU pass timings from timestamp queries, read back without stalling: a frame's results
//! are mapped asynchronously and picked up on a later frame, and a new measurement starts
//! only once the last one was read.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::device::Gpu;

/// How long the GPU spent on the last measured frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct GpuTimes {
    /// The compute pass (light tracing), milliseconds (0 if there was none).
    pub compute_ms: f32,
    /// The rest of the frame (cells, shapes, images, views, light composites), milliseconds.
    pub render_ms: f32,
}

impl GpuTimes {
    /// Both.
    pub fn total_ms(&self) -> f32 {
        self.compute_ms + self.render_ms
    }
}

const IDLE: u8 = 0;
const MAPPING: u8 = 1;
const MAPPED: u8 = 2;

/// Timestamp queries around a frame's passes.
pub struct GpuTimer {
    set: wgpu::QuerySet,
    resolve: wgpu::Buffer,
    read: wgpu::Buffer,
    state: Arc<AtomicU8>,
    period_ns: f32,
    had_compute: bool,
    recording: bool,
    last: Option<GpuTimes>,
}

impl GpuTimer {
    /// A timer, if the device can time passes.
    pub fn new(gpu: &Gpu) -> Option<GpuTimer> {
        if !gpu
            .device
            .features()
            .contains(wgpu::Features::TIMESTAMP_QUERY)
        {
            return None;
        }
        let set = gpu.device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("frame timestamps"),
            ty: wgpu::QueryType::Timestamp,
            count: 4,
        });
        let buf = |label, usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: 32,
                usage,
                mapped_at_creation: false,
            })
        };
        Some(GpuTimer {
            set,
            resolve: buf(
                "timestamps",
                wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            ),
            read: buf(
                "timestamps readback",
                wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            ),
            state: Arc::new(AtomicU8::new(IDLE)),
            period_ns: gpu.queue.get_timestamp_period(),
            had_compute: false,
            recording: false,
            last: None,
        })
    }

    /// Start measuring this frame if the previous measurement has been read.
    pub fn begin(&mut self, has_compute: bool) -> bool {
        self.recording = self.state.load(Ordering::Acquire) == IDLE;
        if self.recording {
            self.had_compute = has_compute;
        }
        self.recording
    }

    /// Timestamp writes for the compute pass (when measuring).
    pub fn compute_writes(&self) -> Option<wgpu::ComputePassTimestampWrites<'_>> {
        self.recording.then_some(wgpu::ComputePassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: Some(0),
            end_of_pass_write_index: Some(1),
        })
    }

    /// Timestamp writes for the render pass (when measuring).
    pub fn render_writes(&self) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        self.recording.then_some(wgpu::RenderPassTimestampWrites {
            query_set: &self.set,
            beginning_of_pass_write_index: Some(2),
            end_of_pass_write_index: Some(3),
        })
    }

    /// Copy the results out (after the passes, before submitting).
    pub fn resolve(&self, enc: &mut wgpu::CommandEncoder) {
        if !self.recording {
            return;
        }
        // all four (resolve offsets must be 256-byte aligned; an unused compute pair reads 0
        // and is ignored)
        enc.resolve_query_set(&self.set, 0..4, &self.resolve, 0);
        enc.copy_buffer_to_buffer(&self.resolve, 0, &self.read, 0, 32);
    }

    /// Ask for the results (after submitting).
    pub fn after_submit(&mut self) {
        if !self.recording {
            return;
        }
        self.recording = false;
        self.state.store(MAPPING, Ordering::Release);
        let state = self.state.clone();
        self.read
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |r| {
                state.store(if r.is_ok() { MAPPED } else { IDLE }, Ordering::Release);
            });
    }

    /// The latest results (polls the device without blocking).
    pub fn poll(&mut self, gpu: &Gpu) -> Option<GpuTimes> {
        let _ = gpu.device.poll(wgpu::PollType::Poll);
        if self.state.load(Ordering::Acquire) == MAPPED {
            if let Ok(data) = self.read.slice(..).get_mapped_range() {
                let t: &[u64] = bytemuck::cast_slice(&data);
                // the frame spans from the earliest stamp to the latest (on some backends a
                // pass's stage-boundary stamps aren't in pass order, e.g. vertex work starting
                // before an earlier pass ends)
                let used: &[u64] = if self.had_compute { &t[..4] } else { &t[2..4] };
                let lo = used.iter().copied().min().unwrap_or(0);
                let hi = used.iter().copied().max().unwrap_or(0);
                let ms = |d: u64| d as f32 * self.period_ns / 1e6;
                let total = ms(hi - lo);
                let compute = if self.had_compute {
                    ms(t[1].abs_diff(t[0]))
                } else {
                    0.0
                };
                self.last = Some(GpuTimes {
                    compute_ms: compute.min(total),
                    render_ms: (total - compute).max(0.0),
                });
            }
            self.read.unmap();
            self.state.store(IDLE, Ordering::Release);
        }
        self.last
    }
}
