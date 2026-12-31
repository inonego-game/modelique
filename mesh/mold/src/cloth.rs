/* BLOCK_HEADER_BEGIN =======================================================================
File    : cloth.rs
Updated : 2026-12-31

# Description
How the points of the mesh hang together, and where all go when some are held.
========================================================================= BLOCK_HEADER_END */

use modelique_mesh::matrix::{ALL, scaled};
use modelique_mesh::vec3::*;
use modelique_mesh::working::Working;
use modelique_mesh_solve::system::System;

use crate::net::Net;
use crate::pair::Pin;

// The mesh as cloth: how each point lies among those beside it.
pub(crate) struct Cloth<'a> {
    working: &'a Working,
    net: &'a Net,
    // For each point on a face: itself and those beside it, with how much each counts. They sum up
    // to nothing.
    beside: Vec<(Vec<usize>, Vec<f64>)>,
}

impl Cloth<'_> {
    pub(crate) fn new<'a>(
        working: &'a Working,
        net: &'a Net,
        used: &[usize],
        co: &[V3],
    ) -> Cloth<'a> {
        let one = |&v: &usize| {
            let near = &net.joined[v];
            let weights: Vec<f64> = near
                .iter()
                .map(|&w| 1.0 / distance(co[v], co[w]).max(1e-12))
                .collect();
            let whole: f64 = weights.iter().sum();
            let points = std::iter::once(v).chain(near.iter().copied()).collect();
            (
                points,
                std::iter::once(1.0)
                    .chain(weights.iter().map(|weight| -weight / whole))
                    .collect(),
            )
        };
        Cloth {
            working,
            net,
            beside: used.iter().map(one).collect(),
        }
    }

    // Move the free points from `co` so that the pins are met and all move as evenly as they can;
    // the others go `by`. The new moves are put there too.
    pub(crate) fn settle(
        &self,
        co: &[V3],
        free: &[usize],
        pins: &[Pin],
        stiff: f64,
        by: &mut [V3],
    ) -> Result<(), String> {
        let mut system = System::starting(self.working, co, free);
        let is_free = |v: &usize| system.seat[*v].is_some();
        let bent: Vec<_> = self
            .beside
            .iter()
            .filter(|(points, _)| points.iter().any(is_free))
            .collect();
        let held: Vec<_> = pins
            .iter()
            .filter(|pin| pin.spot.corners.iter().any(is_free))
            .collect();
        for (points, weights) in bent {
            let rest = system.still(by, points, weights);
            system.relate(points, weights, &scaled(&ALL, stiff), rest);
        }
        for pin in held {
            // The corners may be points that others stand for.
            let corners = pin.spot.corners.map(|v| self.net.first[v]);
            let there = (0..3).fold(ZERO, |sum, k| {
                add(sum, scale(co[corners[k]], pin.spot.parts[k]))
            });
            let rest = add(
                system.still(by, &corners, &pin.spot.parts),
                sub(pin.to, there),
            );
            system.relate(&corners, &pin.spot.parts, &scaled(&ALL, pin.weight), rest);
        }
        let order = system.order();
        let none = vec![[ZERO; 3]; system.points.len()];
        let open = system.open.clone();
        let factor = system
            .factored(&none, &open, &order)
            .map_err(|why| format!("nothing was changed: {why}"))?;
        let x = factor.solve(&system.right);
        let placed = system.places(&x);
        free.iter().for_each(|&v| by[v] = sub(placed[v], co[v]));
        Ok(())
    }
}
