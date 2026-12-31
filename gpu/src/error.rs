/* BLOCK_HEADER_BEGIN =======================================================================
File    : error.rs
Updated : 2026-12-30

# Description
Why the GPU layer could not do what was asked, said so that it can be acted on.
========================================================================= BLOCK_HEADER_END */

use std::fmt;

use crate::open::Api;

// ============================================================
/// Why opening the device or a piece of work on it failed.
// ============================================================
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// There is no graphics card, and what was asked for is not done in software.
    NoGraphicsCard,
    /// There is neither a graphics card nor a software adapter to draw with.
    NoAdapter,
    /// The API that was forced has no adapter here.
    NoApi(Api),
    /// The adapter did not give a device.
    Open(String),
    /// The device is gone. The next call of `open` opens a new one.
    Lost(String),
    // ------------------------------------------------------------
    /// The memory limit of the GPU would be passed.
    // ------------------------------------------------------------
    Memory { wanted: u64, used: u64, limit: u64 },
    // ------------------------------------------------------------
    /// The graphics card has no memory left for the work.
    // ------------------------------------------------------------
    OutOfMemory { name: String },
    // ------------------------------------------------------------
    /// One buffer or texture is larger than the device takes.
    // ------------------------------------------------------------
    TooLarge { wanted: u64, most: u64 },
    /// A shader did not pass the check.
    Shader {
        name: String,
        line: u32,
        column: u32,
        message: String,
    },
    // ------------------------------------------------------------
    /// The device refused a piece of work.
    // ------------------------------------------------------------
    Work { name: String, message: String },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NoGraphicsCard => f.write_str("no graphics card: this needs one and is not done in software"),
            Error::NoAdapter => {
                f.write_str("no graphics card and no software adapter: install a graphics driver (on Linux, lavapipe)")
            }
            Error::NoApi(api) => write!(f, "no adapter for {api} here: do not force it, or force another one"),
            Error::Open(why) => write!(f, "the graphics device did not open: {why}"),
            Error::Lost(why) => write!(f, "the graphics device is gone ({why}): run the command again"),
            Error::Memory { wanted, used, limit } => write!(
                f,
                "GPU memory limit: {wanted} bytes more on top of {used} passes {limit}; use smaller textures or raise \
                 the limit"
            ),
            Error::OutOfMemory { name } => write!(
                f,
                "{name}: the graphics card is out of memory; use smaller textures or close what else uses the card"
            ),
            Error::TooLarge { wanted, most } => {
                write!(f, "{wanted} bytes in one piece, and this device takes {most}: use a smaller texture")
            }
            Error::Shader { name, line, column, message } => {
                write!(f, "shader {name}, line {line}, column {column}: {message}")
            }
            Error::Work { name, message } => write!(f, "{name}: {message}"),
        }
    }
}

impl std::error::Error for Error {}
