/* BLOCK_HEADER_BEGIN =======================================================================
File    : mod.rs
Updated : 2026-12-30

# Description
What the GPU tests do where the computer lacks what they need: fail, unless skipping was asked
for. The tests of `modelique-gpu` and of `modelique-maps` share this file.

# Notes and constraints
Takes `Api` from the root of the test crate that includes it.
========================================================================= BLOCK_HEADER_END */

use std::fmt::Display;
use std::io::Write;

use super::Api;

// --------------------------------------------------------------------------------
/// Set to `1` on a computer without a graphics card, to pass the tests
/// that need one unrun.
// --------------------------------------------------------------------------------
pub const SKIP: &str = "MODELIQUE_SKIP_GPU_TESTS";

// The unit tests of the library go through no list of them.
// ------------------------------------------------------------
/// The APIs a graphics card on this system has to offer.
// ------------------------------------------------------------
#[allow(dead_code)]
pub const APIS: &[Api] = if cfg!(windows) {
    &[Api::Vulkan, Api::Dx12]
} else if cfg!(target_os = "macos") {
    &[Api::Metal]
} else {
    &[Api::Vulkan]
};

// ----------------------------------------------------------------------
/// Fails the test for what is missing, or says that it is skipped
/// where that was asked for.
// ----------------------------------------------------------------------
pub fn missing(what: &dyn Display) {
    let asked = std::env::var(SKIP).is_ok_and(|value| value == "1");
    assert!(
        asked,
        "{what}. A computer without a graphics card can set {SKIP}=1 to skip the GPU tests."
    );
    // Written to the stream itself, which the test harness does not hold back as it does `eprintln!`.
    let _ = writeln!(
        std::io::stderr(),
        "SKIPPED on a GPU, not checked ({SKIP}=1): {what}"
    );
}
