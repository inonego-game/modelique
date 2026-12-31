/* BLOCK_HEADER_BEGIN =======================================================================
File    : lib.rs
Updated : 2026-12-31

# Description
`mesh comb`: tidying the edge flow of an existing quad mesh. Points move; faces are never added or
removed.

# Notes and constraints
The program sees points and faces, not what they stand for. The outlines of openings (a selection
made with `--loop`), the breaks where lines are meant to turn and the loose parts that the source does
not have come from whoever calls. Kept as `comb.breaks` of a selection, and as `comb.loose` of the
selections that are loose.
========================================================================= BLOCK_HEADER_END */

//! Comb the flow of the faces of a mesh.

// One selection with the rows around it.
mod area;
// The command `comb check`.
mod check;
// Least squares over a run of values.
mod curve;
// What the breaks and loose selections are, and the command `comb keep`.
mod keep;
// Lines, bands and folds.
mod lines;
// The marks that pictures show.
mod marks;
// Outlines and thicknesses.
mod outline;
// The shapes that points are held on.
mod reference;
// What is off.
mod report;
// The places of the free points.
mod solve;
// The command `comb tidy`.
mod tidy;

use modelique_core::command::{Command, Opt};

// The name of the section: of its marks and of what it keeps.
const NAME: &str = "comb";

const BREAKS: Opt = Opt {
    name: "--breaks",
    value: "<point,...>",
    default: "",
    about: "points where lines may turn, such as the corners of an opening; \"\" for none",
};
const LOOSE: Opt = Opt {
    name: "--loose",
    value: "<name,...>",
    default: "",
    about: "selections that the source does not have, so not held on it; \"\" for none",
};
const MARGIN: Opt = Opt {
    name: "--margin",
    value: "<n>",
    default: "4",
    about: "rows beyond the selection that move with it",
};

// --------------------------------------------------------------------------------
/// The commands of this part. Their names follow the section's, as in
/// `mesh comb ...`, so each starts with `comb`.
// --------------------------------------------------------------------------------
pub const COMMANDS: &[Command] = &[check::CHECK, keep::KEEP, tidy::TIDY];
