/* BLOCK_HEADER_BEGIN =======================================================================
File    : walk.rs
Updated : 2026-12-31

# Description
The ground that a band crosses from its line to its other side, as it was gone over step by
step. Where that is folded over, the straight way between the two lines would go through it.

# Notes and constraints
Ways over a sheet.
========================================================================= BLOCK_HEADER_END */

use modelique_mesh::vec3::*;

use crate::sheet::{At, Sheet};

// ============================================================
/// A way over a sheet.
// ============================================================
pub struct Walk {
    // --------------------------------------------------------------------------------
    /// From the line to the other side. Places with the same number belong
    /// together.
    // --------------------------------------------------------------------------------
    pub rows: Vec<Vec<At>>,

    // ------------------------------------------------------------
    /// Whether it goes round.
    // ------------------------------------------------------------
    pub closed: bool,
}

impl Walk {
    // ------------------------------------------------------------
    /// The way of one place of the line to the other side.
    // ------------------------------------------------------------
    pub fn over(&self, k: usize) -> (Vec<V3>, Vec<V3>) {
        self.rows.iter().map(|row| row[k]).unzip()
    }

    // ----------------------------------------------------------------------
    /// How many places along a row the nearest place to this one is.
    // ----------------------------------------------------------------------
    fn near(row: &[At], closed: bool, at: V3) -> f64 {
        let count = row.len();
        let on = |k: usize| {
            let (a, way) = (row[k].0, sub(row[(k + 1) % count].0, row[k].0));
            let share = (dot(sub(at, a), way) / dot(way, way).max(1e-300)).clamp(0.0, 1.0);
            (k as f64 + share, distance(at, add(a, scale(way, share))))
        };
        let steps = if closed { count } else { count - 1 };
        (0..steps)
            .map(on)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(0.0, |(k, _)| k)
    }

    // --------------------------------------------------------------------------------
    /// So many places along the rows, and for that share of the way across.
    // --------------------------------------------------------------------------------
    fn at(&self, along: f64, across: f64) -> At {
        let row = across * (self.rows.len() - 1) as f64;
        let (i, j) = ((row as usize).min(self.rows.len() - 2), along.floor());
        let mix = |a: At, b: At, share: f64| {
            let one = |a: V3, b: V3| add(scale(a, 1.0 - share), scale(b, share));
            (one(a.0, b.0), one(a.1, b.1))
        };
        let on = |i: usize| {
            let count = self.rows[i].len();
            let number = |j: f64| {
                if self.closed {
                    j.rem_euclid(count as f64) as usize
                } else {
                    (j as usize).min(count - 1)
                }
            };
            mix(
                self.rows[i][number(j)],
                self.rows[i][number(j + 1.0)],
                along - j,
            )
        };
        let (at, looks) = mix(on(i), on(i + 1), row - i as f64);
        (at, unit(looks))
    }

    // --------------------------------------------------------------------------------
    /// A sheet from the line to the other side with its inner places along this
    /// way.
    // --------------------------------------------------------------------------------
    pub fn led(&self, sheet: Sheet) -> Sheet {
        let (wide, rows) = (sheet.wide, sheet.rows);
        let count = self.rows[0].len() as f64;
        let ends = |j: usize| {
            let first = Walk::near(&self.rows[0], self.closed, sheet.places[j]);
            let last = Walk::near(
                &self.rows[self.rows.len() - 1],
                self.closed,
                sheet.places[(rows - 1) * wide + j],
            );
            // Around a closed one the shorter way.
            let more = last - first;
            (
                first,
                if self.closed {
                    more - (more / count).round() * count
                } else {
                    more
                },
            )
        };
        let ends: Vec<(f64, f64)> = (0..wide).map(ends).collect();
        let guide = |i: usize, j: usize| {
            let share = i as f64 / (rows - 1) as f64;
            self.at(ends[j].0 + ends[j].1 * share, share)
        };
        sheet.guided(guide)
    }
}
