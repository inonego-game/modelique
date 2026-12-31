/* BLOCK_HEADER_BEGIN =======================================================================
File    : lib.rs
Updated : 2026-12-31

# Description
What the parts of the mesh section share: the working mesh, the ways to change it, and the geometry
they compute with.

# Notes and constraints
Knows nothing about the GPU or about the other parts of the section. The working mesh names points
and faces by their places in its arrays; what is kept or told names them by their numbers, so
`Working::points`, `Working::name` and the like stand between the two.
========================================================================= BLOCK_HEADER_END */

//! The working mesh of the mesh section and the geometry around it.

// Where the mesh and its source are apart, for `check`.
mod against;

// ============================================================
/// Boxes around places, in a tree.
// ============================================================
pub mod boxes;

// The command `check`.
mod check;

pub use check::CHECK_ALL;
pub use source::OPEN;

// ============================================================
/// Changing the working mesh and writing it back.
// ============================================================
pub mod edit;

// ======================================================================
/// Faces that are not proper, and edges that are not joined well.
// ======================================================================
pub mod faces;

// ============================================================
/// Lines by their length.
// ============================================================
pub mod length;

// ============================================================
/// Lines on a surface through picked places.
// ============================================================
pub mod line;

// ============================================================
/// Marks of found places for pictures.
// ============================================================
pub mod marks;

// ============================================================
/// Matrices of three by three.
// ============================================================
pub mod matrix;

// ============================================================
/// Connectivity of the faces.
// ============================================================
pub mod mesh;

// ============================================================
/// Where someone says that things are.
// ============================================================
pub mod pick;

// ============================================================
/// Named places on the mesh and on the source.
// ============================================================
pub mod places;

// ============================================================
/// Size, turn and shift.
// ============================================================
pub mod pose;

// ============================================================
/// Other faces in the place of all.
// ============================================================
pub mod rebuild;

// The command that makes half parts whole.
mod mirror;

// The commands that name and lock parts of a mesh.
mod select;

// The commands about the source and the front.
mod source;

// ============================================================
/// Places on a surface of triangles.
// ============================================================
pub mod surface;

// ============================================================
/// Points and directions.
// ============================================================
pub mod vec3;

// ============================================================
/// The chosen parts as one mesh in the world.
// ============================================================
pub mod working;

use modelique_core::command::Command;

pub use modelique_core::threads::shared;

// ------------------------------------------------------------
/// How many hands computing is shared among.
// ------------------------------------------------------------
pub const HANDS: usize = 4;

// --------------------------------------------------------------------------------
/// The commands of the mesh section that are about no part of it, such
/// as naming and checking. Their names follow the section's, as in
/// `mesh <name>`.
// --------------------------------------------------------------------------------
pub const COMMANDS: &[Command] = &[
    mirror::MIRROR,
    select::SELECT,
    select::LIST,
    select::LOCK,
    select::UNLOCK,
    check::CHECK,
    source::SOURCE,
    source::NEW,
    source::FRONT,
];
