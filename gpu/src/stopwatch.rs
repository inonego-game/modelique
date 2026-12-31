/* BLOCK_HEADER_BEGIN =======================================================================
File    : stopwatch.rs
Updated : 2026-12-30

# Description
The card's own clock around the commands of one submission.

# Notes and constraints
Time the submission waits behind other work is not in it. The marks are empty compute passes, so
the adapter needs no more than timestamp queries.
========================================================================= BLOCK_HEADER_END */

use std::sync::mpsc::{Receiver, sync_channel};
use std::time::Duration;

use wgpu::{BufferUsages, Features, MapMode};

// ------------------------------------------------------------
/// The bytes of the two marks.
// ------------------------------------------------------------
const SIZE: u64 = 16;

// ======================================================================
/// Two marks on the card's clock and where they are read back.
// ======================================================================
pub(crate) struct Stopwatch {
    marks: wgpu::QuerySet,
    resolved: wgpu::Buffer,
    back: wgpu::Buffer,
}

impl Stopwatch {
    // ------------------------------------------------------------
    /// None where the device was opened without timestamps.
    // ------------------------------------------------------------
    pub(crate) fn new(device: &wgpu::Device) -> Option<Stopwatch> {
        if !device.features().contains(Features::TIMESTAMP_QUERY) {
            return None;
        }

        let buffer = |usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("stopwatch"),
                size: SIZE,
                usage,
                mapped_at_creation: false,
            })
        };
        Some(Stopwatch {
            marks: device.create_query_set(&wgpu::QuerySetDescriptor {
                label: Some("stopwatch"),
                ty: wgpu::QueryType::Timestamp,
                count: 2,
            }),
            resolved: buffer(BufferUsages::QUERY_RESOLVE | BufferUsages::COPY_SRC),
            back: buffer(BufferUsages::MAP_READ | BufferUsages::COPY_DST),
        })
    }

    // ------------------------------------------------------------
    /// Marks the start; record the timed commands after it.
    // ------------------------------------------------------------
    pub(crate) fn start(&self, encoder: &mut wgpu::CommandEncoder) {
        self.mark(encoder, 0);
    }

    // ----------------------------------------------------------------------
    /// Marks the end and copies both marks to where they are read.
    // ----------------------------------------------------------------------
    pub(crate) fn stop(&self, encoder: &mut wgpu::CommandEncoder) {
        self.mark(encoder, 1);
        encoder.resolve_query_set(&self.marks, 0..2, &self.resolved, 0);
        encoder.copy_buffer_to_buffer(&self.resolved, 0, &self.back, 0, SIZE);
    }

    // ----------------------------------------------------------------------
    /// Asks for the marks, right after the submission that writes them.
    // ----------------------------------------------------------------------
    pub(crate) fn ask(&self) -> Receiver<bool> {
        let (tell, told) = sync_channel(1);
        self.back.map_async(MapMode::Read, .., move |done| {
            let _ = tell.send(done.is_ok());
        });
        told
    }

    // --------------------------------------------------------------------------------
    /// The time between the marks, `tick` nanoseconds apiece, once the submission
    /// was waited for. None when the card gave nothing usable.
    // --------------------------------------------------------------------------------
    pub(crate) fn read(&self, answer: &Receiver<bool>, tick: f32) -> Option<Duration> {
        // Another thread's wait may be the one that calls back, a moment after ours returned.
        let mapped = answer.recv_timeout(crate::gpu::WAIT).unwrap_or(false);
        let marks = match mapped.then(|| self.back.get_mapped_range(..)) {
            Some(Ok(view)) => {
                let mark = |at: usize| {
                    let bytes = view[at * 8..][..8].try_into().expect("eight bytes");
                    u64::from_le_bytes(bytes)
                };
                let marks = [mark(0), mark(1)];
                drop(view);
                Some(marks)
            }
            _ => None,
        };
        self.back.unmap();

        let [from, to] = marks?;
        let ticks = to.checked_sub(from).filter(|&ticks| ticks > 0)?;
        Some(Duration::from_nanos(
            (ticks as f64 * f64::from(tick)) as u64,
        ))
    }

    fn mark(&self, encoder: &mut wgpu::CommandEncoder, at: u32) {
        let _pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("stopwatch"),
            timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                query_set: &self.marks,
                beginning_of_pass_write_index: Some(at),
                end_of_pass_write_index: None,
            }),
        });
    }
}
