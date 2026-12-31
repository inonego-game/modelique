/* BLOCK_HEADER_BEGIN =======================================================================
File    : error.rs
Updated : 2026-12-30

# Description
Why a texture operation failed: the graphics card, or what was handed in.
========================================================================= BLOCK_HEADER_END */

use std::fmt;

// ============================================================
/// Why a texture operation failed.
// ============================================================
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The GPU layer could not do the work.
    Gpu(modelique_gpu::Error),
    /// What was handed in cannot be worked with.
    Input(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Gpu(error) => error.fmt(f),
            Error::Input(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Error {}

impl From<modelique_gpu::Error> for Error {
    fn from(error: modelique_gpu::Error) -> Self {
        Error::Gpu(error)
    }
}
