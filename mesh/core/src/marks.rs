/* BLOCK_HEADER_BEGIN =======================================================================
File    : marks.rs
Updated : 2026-12-31

# Description
The marks that a command leaves on a working mesh, written so that `render --marks <name>` draws
them.

# Notes and constraints
They are given by places of points and in the world, and written by numbers and in the coordinates
of the parts. Each state of the points is named, so that marks are only drawn on the shape they
were made for; where two states are the same, the later one counts.
========================================================================= BLOCK_HEADER_END */

use glam::DVec3;

use modelique_core::marks::{MarkFile, Marks as PartMarks, digest};
use modelique_core::views::reference_digest;

use crate::vec3::*;
use crate::working::{Body, Working};

// ------------------------------------------------------------
/// A colour of a picture.
// ------------------------------------------------------------
pub type Color = [u8; 3];

// ============================================================
/// What to paint on one state of the points.
// ============================================================
#[derive(Clone, Debug, Default)]
pub struct Marks {
    // ------------------------------------------------------------
    /// Edges, by the places of their points.
    // ------------------------------------------------------------
    pub edges: Vec<(usize, usize, Color)>,

    // ------------------------------------------------------------
    /// Points.
    // ------------------------------------------------------------
    pub dots: Vec<(usize, Color)>,

    // ------------------------------------------------------------
    /// Places anywhere, each with the words to write beside it.
    // ------------------------------------------------------------
    pub places: Vec<(V3, String, Color)>,

    // ------------------------------------------------------------
    /// Lines from place to place.
    // ------------------------------------------------------------
    pub lines: Vec<(Vec<V3>, Color)>,

    // ----------------------------------------------------------------------
    /// Small dots anywhere, many of which show how far something reaches.
    // ----------------------------------------------------------------------
    pub specks: Vec<(V3, Color)>,
}

impl Working {
    // --------------------------------------------------------------------------------
    /// Write the marks of that name, each on the state of the points it was
    /// made for. The folder need not be held and its number does not change.
    // --------------------------------------------------------------------------------
    pub fn write_marks(
        &self,
        name: &str,
        legend: &str,
        states: &[(&[V3], Marks)],
    ) -> Result<(), String> {
        let file = MarkFile {
            legend: legend.into(),
            states: self.mark_states(states)?,
        };
        self.folder().put_marks(name, &file)
    }

    // --------------------------------------------------------------------------------
    /// The entry of a file of marks for the source, where there is one. It is
    /// no part of the model, so its marks go by its own name and are all places
    /// in the world.
    // --------------------------------------------------------------------------------
    pub fn source_state(&self, marks: &Marks) -> Option<(String, String, PartMarks)> {
        let reference = self.data().reference.as_ref()?;
        let world = |p: &V3| DVec3::from_array(*p);
        let found = PartMarks {
            places: marks
                .places
                .iter()
                .map(|(at, text, color)| (world(at), text.clone(), *color))
                .collect(),
            lines: marks
                .lines
                .iter()
                .map(|(run, color)| (run.iter().map(world).collect(), *color))
                .collect(),
            specks: marks
                .specks
                .iter()
                .map(|(at, color)| (world(at), *color))
                .collect(),
            ..PartMarks::default()
        };
        Some((
            Body::Source.name().into(),
            reference_digest(reference),
            found,
        ))
    }

    // ----------------------------------------------------------------------
    /// The entries of a file of marks for these states, the later ones
    /// first, for one who has more to put into the same file.
    // ----------------------------------------------------------------------
    pub fn mark_states(
        &self,
        states: &[(&[V3], Marks)],
    ) -> Result<Vec<(String, String, PartMarks)>, String> {
        let mut out = Vec::new();
        for (co, marks) in states.iter().rev() {
            if co.len() != self.co.len() {
                return Err("marks are for another number of points".into());
            }
            let local = self.local(co);
            for (p, chosen) in self.parts().iter().enumerate() {
                let on = |v: usize| (self.seat(v).part == p).then(|| self.number(v));
                // What is nowhere on the mesh goes with the first part, in its coordinates.
                let free = |at: &V3| DVec3::from_array(chosen.local(*at));
                let first = p == 0;
                let edges = marks.edges.iter();
                let dots = marks.dots.iter();
                let found = PartMarks {
                    edges: edges
                        .filter_map(|&(a, b, color)| Some((on(a)?, on(b)?, color)))
                        .collect(),
                    dots: dots
                        .filter_map(|&(v, color)| Some((on(v)?, color)))
                        .collect(),
                    places: marks
                        .places
                        .iter()
                        .filter(|_| first)
                        .map(|(at, text, color)| (free(at), text.clone(), *color))
                        .collect(),
                    lines: marks
                        .lines
                        .iter()
                        .filter(|_| first)
                        .map(|(run, color)| (run.iter().map(free).collect(), *color))
                        .collect(),
                    specks: marks
                        .specks
                        .iter()
                        .filter(|_| first)
                        .map(|(at, color)| (free(at), *color))
                        .collect(),
                };
                out.push((chosen.name.clone(), digest(&local[p]), found));
            }
        }
        Ok(out)
    }
}
