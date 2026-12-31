/* BLOCK_HEADER_BEGIN =======================================================================
File    : lib.rs
Updated : 2026-12-31

# Description
Opens the device and runs work on it: choosing the adapter, errors by piece of work, long work in
pieces, counted memory, transfers, checked shaders and pipelines, kernels that share a layout and
submissions that are waited for once.

# Notes and constraints
Does not know what is being computed. One device per process. `unsafe` only to enable ray tracing.
========================================================================= BLOCK_HEADER_END */

//! Opens the GPU once and runs what others ask of it.

mod batch;
mod error;
mod gpu;
mod kernels;
mod memory;
mod open;
mod shader;
mod stopwatch;

#[cfg(test)]
#[path = "../tests/skip/mod.rs"]
mod skip;

pub use wgpu;

pub use crate::batch::Batch;
pub use crate::error::Error;
pub use crate::gpu::{Gpu, MOST_PIECE_COST, PIECE_COST, PIECE_TIME, WAIT};
pub use crate::kernels::{Kernels, Slot};
pub use crate::memory::{Buffer, DEFAULT_MEMORY_LIMIT, Memory, Texture};
pub use crate::open::{Api, Info, Purpose, Wanted, held, open};
