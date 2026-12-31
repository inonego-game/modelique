/* BLOCK_HEADER_BEGIN =======================================================================
File    : lib.rs
Updated : 2026-12-31

# Description
The way of points to where they shall be: least squares over the points, and the limits that keep
the mesh from breaking on the way. The sections say what shall come out, and this finds it, on the
processor or on the graphics card.

# Notes and constraints
Has no commands. Prints nothing; why the card did not go on is handed back in `aim::Reached`.
========================================================================= BLOCK_HEADER_END */

//! The solvers that the parts of the mesh section share.

// ======================================================================
/// What the points shall come to, and the way there within limits.
// ======================================================================
pub mod aim;

// ============================================================
/// The graphics card.
// ============================================================
pub mod card;

// ============================================================
/// The limits that keep a mesh from breaking.
// ============================================================
pub mod limits;

// ============================================================
/// Least squares over the ways of points.
// ============================================================
pub mod system;

// ============================================================
/// Points to their places without breaking the mesh.
// ============================================================
pub mod way;

mod balance;
mod factor;
mod groups;
mod problem;

// ------------------------------------------------------------
/// What `system::System::factored` takes and gives.
// ------------------------------------------------------------
pub use crate::factor::{Factor, Order};

// --------------------------------------------------------------------------------
/// The option of a command that solves and can leave the graphics card
/// out of it.
// --------------------------------------------------------------------------------
pub const PROCESSOR: modelique_core::command::Opt = modelique_core::command::Opt {
    name: "--processor",
    value: "",
    default: "",
    about: "leave the graphics card out of it",
};
