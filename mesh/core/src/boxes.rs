/* BLOCK_HEADER_BEGIN =======================================================================
File    : boxes.rs
Updated : 2026-12-31

# Description
Boxes around places, in a tree that finds the few of them near something without a look at each.
========================================================================= BLOCK_HEADER_END */

use parry3d_f64::bounding_volume::Aabb;
use parry3d_f64::partitioning::{Bvh, BvhBuildStrategy};

use crate::vec3::*;

// ================================================================================
/// The box around some points: where it begins and ends along each axis.
// ================================================================================
pub type Span = (V3, V3);

// --------------------------------------------------------------------------------
/// The box around the points, and so much more on every side. Around no point
/// it touches nothing.
// --------------------------------------------------------------------------------
pub fn span(points: &[usize], co: &[V3], more: f64) -> Span {
    points
        .iter()
        .fold(([f64::MAX; 3], [f64::MIN; 3]), |(low, high), &v| {
            (
                [0, 1, 2].map(|k| low[k].min(co[v][k] - more)),
                [0, 1, 2].map(|k| high[k].max(co[v][k] + more)),
            )
        })
}

// ------------------------------------------------------------
/// The same box as the tree knows it.
// ------------------------------------------------------------
pub fn bounds((low, high): Span) -> Aabb {
    Aabb::new(low.into(), high.into())
}

// ----------------------------------------------------------------------
/// A tree of boxes. What it finds has the number of its box.
// ----------------------------------------------------------------------
pub fn tree(spans: impl Iterator<Item = Span>) -> Bvh {
    Bvh::from_iter(BvhBuildStrategy::Binned, spans.map(bounds).enumerate())
}

// ============================================================
/// Boxes, to find those that touch another one.
// ============================================================
pub struct Boxes(Bvh);

impl Boxes {
    // ------------------------------------------------------------
    /// Of these.
    // ------------------------------------------------------------
    pub fn new(spans: impl Iterator<Item = Span>) -> Boxes {
        Boxes(tree(spans))
    }

    // ------------------------------------------------------------
    /// The numbers of the boxes that touch this one, in order.
    // ------------------------------------------------------------
    pub fn beside(&self, span: Span) -> Vec<usize> {
        let mut out: Vec<usize> = self
            .0
            .intersect_aabb(&bounds(span))
            .map(|i| i as usize)
            .collect();
        out.sort_unstable();
        out
    }
}
