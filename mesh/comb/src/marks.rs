/* BLOCK_HEADER_BEGIN =======================================================================
File    : marks.rs
Updated : 2026-12-31

# Description
The marks of the comb, written so that `render --marks comb` draws them, on the mesh as it is and on
the parts as they came in.

# Notes and constraints
The state of a part as it came in is named by the points of its record, which are exact; the points
of the working mesh put back into the part would not be to the last digit.
========================================================================= BLOCK_HEADER_END */

use modelique_core::marks::{MarkFile, digest};
use modelique_mesh::marks::Marks;
use modelique_mesh::working::Working;

use crate::NAME;
use crate::report::LEGEND;

// Write the marks of the mesh as it is (`now`) and as it came in (`then`).
pub(crate) fn write(working: &Working, then: Marks, now: Marks) -> Result<(), String> {
    // The first of two states that are the same counts, so that of now goes before the one of then.
    let mut states = working.mark_states(&[(&working.co, now)])?;
    // One entry for each part, in the order of the parts; only the name of its state is another.
    let came_in = working.mark_states(&[(&working.co, then)])?;
    for ((name, _, marks), chosen) in came_in.into_iter().zip(working.parts()) {
        if let Some(part) = working.data().opened.part(chosen.id) {
            states.push((name, digest(&part.mesh.co), marks));
        }
    }
    let file = MarkFile {
        legend: LEGEND.into(),
        states,
    };
    working.folder().put_marks(NAME, &file)
}
