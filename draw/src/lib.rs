/* BLOCK_HEADER_BEGIN =======================================================================
File    : lib.rs
Updated : 2026-12-30

# Description
Draws a model, its numbers and marks, and offers the `render` command.

# Notes and constraints
Knows no window and no input. Everything on the graphics card goes through modelique-gpu.
========================================================================= BLOCK_HEADER_END */

//! Draws a model, its numbers and marks.

// ======================================================================
/// Views of the model along straight lines, and their pixels.
// ======================================================================
pub mod camera;

// ======================================================================
/// The `render` command: reads the work folder and writes a picture.
// ======================================================================
pub mod command;

// ============================================================
/// What stays on the card from one picture to the next.
// ============================================================
mod kept;

// ================================================================================
/// Marks, named selections and the reference model in the work folder.
// ================================================================================
pub mod found;

// ============================================================
/// Materials read from material.toml, and their pictures.
// ============================================================
pub mod material;

// ================================================================================
/// Edges, marks and words drawn over the surfaces, and the sheet of pictures.
// ================================================================================
pub mod overlay;

// ============================================================
/// Drawing the surfaces of a shape on the graphics card.
// ============================================================
pub mod raster;

// ======================================================================
/// The parts of a model cut into triangles, placed for a picture.
// ======================================================================
pub mod shape;

// ============================================================
/// Pictures of materials as the graphics card takes them.
// ============================================================
pub mod textures;

// ============================================================
/// Drawing the surfaces of a shape by following rays.
// ============================================================
pub mod traced;

pub use command::RENDER;
pub use kept::release;

#[cfg(test)]
use modelique_gpu::Api;

#[cfg(test)]
#[path = "../../gpu/tests/skip/mod.rs"]
mod skip;
