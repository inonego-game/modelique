/* BLOCK_HEADER_BEGIN =======================================================================
File    : batch.rs
Updated : 2026-12-31

# Description
Work that goes to the card in several submissions and is waited for once.

# Notes and constraints
Each submission has to be short enough for the system, which resets a card after about two seconds.
The wait limit of [`WAIT`](crate::WAIT) holds for each submission after the one before it.
========================================================================= BLOCK_HEADER_END */

use crate::error::Error;
use crate::gpu::Gpu;

// ============================================================
/// Submissions under way and not yet waited for.
// ============================================================
#[must_use = "what was sent is not waited for until `wait` or `read`"]
pub struct Batch<'a> {
    gpu: &'a Gpu,
    name: String,
    sent: Vec<wgpu::SubmissionIndex>,
}

impl Gpu {
    // ------------------------------------------------------------
    /// A batch of submissions; `name` is told with its errors.
    // ------------------------------------------------------------
    pub fn batch(&self, name: &str) -> Batch<'_> {
        Batch {
            gpu: self,
            name: name.to_string(),
            sent: Vec::new(),
        }
    }
}

impl Batch<'_> {
    // --------------------------------------------------------------------------------
    /// Submits what `record` writes, without waiting. What is written to a
    /// buffer through the queue before this is there for these commands.
    // --------------------------------------------------------------------------------
    pub fn send(&mut self, record: impl FnOnce(&mut wgpu::CommandEncoder)) -> Result<(), Error> {
        let gpu = self.gpu;
        let index = gpu.run(&self.name, || {
            let mut encoder = gpu.device().create_command_encoder(&Default::default());
            record(&mut encoder);
            gpu.send([encoder.finish()])
        })?;
        self.sent.push(index);
        Ok(())
    }

    // ------------------------------------------------------------
    /// Waits until the card has done all that was sent.
    // ------------------------------------------------------------
    pub fn wait(self) -> Result<(), Error> {
        self.gpu.run(&self.name, || self.gpu.wait_all(self.sent))
    }

    // --------------------------------------------------------------------------------
    /// Waits for all that was sent and gives the bytes of `back`, a buffer
    /// made with `MAP_READ` that the commands copied into. It can be used
    /// again afterwards.
    // --------------------------------------------------------------------------------
    pub fn read(self, back: &wgpu::Buffer) -> Result<Vec<u8>, Error> {
        self.gpu
            .run(&self.name, || self.gpu.mapped(back, self.sent))
    }
}
