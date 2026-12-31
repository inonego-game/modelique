/* BLOCK_HEADER_BEGIN =======================================================================
File    : proud.rs
Updated : 2026-12-31

# Description
How far a part that sticks out stands over the surface around it.
========================================================================= BLOCK_HEADER_END */

use modelique_mesh::vec3::*;

use crate::dense::{robust, sum};

// How many triangles around a part say how the surface goes on under it, at most.
const ENOUGH: usize = 1500;

// A part of a surface, seen from outside.
pub(crate) struct Patch {
    pub(crate) center: V3,
    pub(crate) across: [V3; 2],
    pub(crate) out: V3,
    // How far it reaches along both ways across.
    pub(crate) half: [f64; 2],
    // Of that: from where to where the surface around it is looked at.
    pub(crate) around: [f64; 2],
}

impl Patch {
    // How far across the middle of a triangle is, 1 at the end of the part, and how far out it is.
    fn at(&self, p: V3) -> ([f64; 2], f64) {
        let p = sub(p, self.center);
        (
            [0, 1].map(|k| dot(p, self.across[k]) / self.half[k]),
            dot(p, self.out),
        )
    }

    // Between a circle and a box.
    fn off([u, v]: [f64; 2]) -> f64 {
        (u.abs().powi(3) + v.abs().powi(3)).cbrt()
    }

    // What tells for the corners of a face how far from the center it is, 1 at the end of the part,
    // and how far its furthest corner stands out over the surface that goes on from around it. None
    // where nothing is around it.
    pub(crate) fn over<'a>(
        &'a self,
        co: &'a [V3],
        triangles: &[[usize; 3]],
        outward: f64,
        slack: f64,
    ) -> Option<impl Fn(&[usize]) -> (f64, f64) + 'a> {
        let middle = |corners: &[usize]| {
            scale(
                corners.iter().fold(ZERO, |sum, &v| add(sum, co[v])),
                1.0 / corners.len() as f64,
            )
        };
        let row = |[u, v]: [f64; 2]| vec![1.0, u, v, u * u, u * v, v * v];
        let around = triangles.iter().filter_map(|corners| {
            let [a, b, c] = corners.map(|v| co[v]);
            let area = scale(cross(sub(b, a), sub(c, a)), outward);
            let (at, high) = self.at(middle(corners));
            let off = Patch::off(at);
            let faces = dot(area, self.out) > 0.3 * norm(area) && norm(area) > 0.0;
            (faces && off > self.around[0] && off < self.around[1])
                .then(|| (row(at), high, norm(area)))
        });
        let around: Vec<(Vec<f64>, f64, f64)> = around.collect();
        let around: Vec<_> = around.iter().step_by(around.len() / ENOUGH + 1).collect();
        let whole: f64 = around.iter().map(|around| around.2).sum();
        let rows: Vec<Vec<f64>> = around.iter().map(|around| around.0.clone()).collect();
        let highs: Vec<f64> = around.iter().map(|around| around.1).collect();
        let weights: Vec<f64> = around.iter().map(|around| around.2 / whole).collect();
        let under = robust(&rows, &highs, &weights, slack)?;
        Some(move |corners: &[usize]| {
            let (at, high) = self.at(middle(corners));
            let top = corners
                .iter()
                .map(|&v| self.at(co[v]).1)
                .fold(high, f64::max);
            (Patch::off(at), top - sum(&row(at), &under))
        })
    }
}
