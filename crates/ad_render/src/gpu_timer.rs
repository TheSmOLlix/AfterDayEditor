//! How long the GPU works on every pass of a frame.

use std::sync::atomic::{AtomicU8, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

const MOST_PASSES: usize = 48;
const SIZE: u64 = (MOST_PASSES * 2 * 8) as u64;

const FREE: u8 = 0;
const COPIED: u8 = 1;
const WAITING: u8 = 2;
const READY: u8 = 3;
const FAILED: u8 = 4;

struct Answer {
    buffer: wgpu::Buffer,
    state: Arc<AtomicU8>,
    names: Vec<&'static str>,
}

pub struct GpuTimer {
    queries: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    answers: Vec<Answer>,
    names: Mutex<Vec<&'static str>>,
    used: AtomicUsize,
    /// Nanoseconds of one tick.
    tick: f32,
    /// Milliseconds of every kind of pass, softened over some frames.
    times: Vec<(&'static str, f32)>,
}

impl GpuTimer {
    /// `None` if this GPU does not tell.
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !device.features().contains(wgpu::Features::TIMESTAMP_QUERY) {
            return None;
        }
        let buffer = |label, usage| {
            device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: SIZE, usage, mapped_at_creation: false })
        };
        Some(Self {
            queries: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("PassTimes"),
                ty: wgpu::QueryType::Timestamp,
                count: (MOST_PASSES * 2) as u32,
            }),
            resolved: buffer("PassTimesResolved", wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC),
            answers: (0..4)
                .map(|_| Answer {
                    buffer: buffer("PassTimesAnswer", wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST),
                    state: Arc::new(AtomicU8::new(FREE)),
                    names: Vec::new(),
                })
                .collect(),
            names: Mutex::new(Vec::new()),
            used: AtomicUsize::new(0),
            tick: queue.get_timestamp_period(),
            times: Vec::new(),
        })
    }

    /// For the `timestamp_writes` of a pass. Passes of one name are added up.
    pub fn pass(&self, name: &'static str) -> Option<wgpu::RenderPassTimestampWrites<'_>> {
        let at = self.used.fetch_add(1, Ordering::Relaxed);
        if at >= MOST_PASSES {
            return None;
        }
        self.names.lock().ok()?.push(name);
        Some(wgpu::RenderPassTimestampWrites {
            query_set: &self.queries,
            beginning_of_pass_write_index: Some(at as u32 * 2),
            end_of_pass_write_index: Some(at as u32 * 2 + 1),
        })
    }

    /// Before the first pass of a frame: takes the answers that have come, and asks for those of
    /// the last frame, which is on its way to the GPU now.
    pub fn begin(&mut self) {
        for answer in &mut self.answers {
            match answer.state.load(Ordering::Acquire) {
                COPIED => {
                    answer.state.store(WAITING, Ordering::Release);
                    let state = answer.state.clone();
                    answer.buffer.slice(..).map_async(wgpu::MapMode::Read, move |outcome| {
                        state.store(if outcome.is_ok() { READY } else { FAILED }, Ordering::Release);
                    });
                }
                READY => {
                    let mut sums: Vec<(&'static str, f32)> = Vec::new();
                    if let Ok(view) = answer.buffer.slice(..).get_mapped_range() {
                        let ticks: Vec<u64> =
                            view.chunks_exact(8).map(|b| u64::from_le_bytes(b.try_into().unwrap())).collect();
                        for (i, name) in answer.names.iter().enumerate() {
                            let ms = ticks[i * 2 + 1].saturating_sub(ticks[i * 2]) as f32 * self.tick / 1e6;
                            match sums.iter_mut().find(|(n, _)| n == name) {
                                Some((_, sum)) => *sum += ms,
                                None => sums.push((name, ms)),
                            }
                        }
                    }
                    answer.buffer.unmap();
                    answer.state.store(FREE, Ordering::Release);
                    for (name, sum) in &mut sums {
                        if let Some((_, old)) = self.times.iter().find(|(n, _)| n == name) {
                            *sum = old + (*sum - old) * 0.1;
                        }
                    }
                    self.times = sums;
                }
                FAILED => answer.state.store(FREE, Ordering::Release),
                _ => {}
            }
        }
        self.used.store(0, Ordering::Relaxed);
        if let Ok(mut names) = self.names.lock() {
            names.clear();
        }
    }

    /// After the last pass of a frame.
    pub fn end(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let names = self.names.lock().map(|mut n| std::mem::take(&mut *n)).unwrap_or_default();
        let Some(answer) = self.answers.iter_mut().find(|a| a.state.load(Ordering::Acquire) == FREE) else {
            return;
        };
        if names.is_empty() {
            return;
        }
        let count = names.len() as u32 * 2;
        encoder.resolve_query_set(&self.queries, 0..count, &self.resolved, 0);
        encoder.copy_buffer_to_buffer(&self.resolved, 0, &answer.buffer, 0, u64::from(count) * 8);
        answer.names = names;
        answer.state.store(COPIED, Ordering::Release);
    }

    pub fn times(&self) -> &[(&'static str, f32)] {
        &self.times
    }
}
