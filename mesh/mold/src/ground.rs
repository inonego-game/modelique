/* BLOCK_HEADER_BEGIN =======================================================================
File    : ground.rs
Updated : 2026-12-31

# Description
The surface that the mesh is put on, and where on it each point belongs.
========================================================================= BLOCK_HEADER_END */

use modelique_mesh::shared;
use modelique_mesh::surface::{BEYOND, Joined, Surface};
use modelique_mesh::vec3::*;

use crate::net::Net;
use crate::normals;

// Cells: how far the way of a point to the surface may be from what those beside it do.
const APART: f64 = 0.55;

pub(crate) struct Ground<'a> {
    surface: Surface,
    joined: Joined,
    // How long an edge of the mesh is.
    cell: f64,
    // The mesh, and 1 where its faces look outwards.
    net: &'a Net,
    outward: f64,
}

impl Ground<'_> {
    // `reach` is how many cells away a place on it is looked for.
    pub(crate) fn new<'a>(
        co: &[V3],
        triangles: &[[usize; 3]],
        reach: f64,
        cell: f64,
        (net, outward): (&'a Net, f64),
    ) -> Ground<'a> {
        let surface = Surface::new(co, triangles.iter().copied(), reach * cell);
        Ground {
            surface,
            joined: Joined::new(co, triangles.to_vec(), cell),
            cell,
            net,
            outward,
        }
    }

    // The way from a place to the surface. None beyond where it ends: what is nearest there says
    // nothing.
    fn way(&self, p: V3, look: V3) -> Option<V3> {
        let hit = self.surface.alike(p, look)?;
        (self.joined.past(p, &hit) < BEYOND * self.cell).then(|| sub(hit.place, p))
    }

    // The way to it for each point that shall be on it, as far as that is sure and not further than
    // `reach` cells.
    pub(crate) fn meets(&self, co: &[V3], lands: &[bool], reach: f64) -> Vec<Option<V3>> {
        let looks = normals(co, &self.net.triangles);
        let all: Vec<usize> = (0..co.len()).collect();
        let mut ways: Vec<Option<V3>> = shared(&all, 256, |&v, out| {
            let way = lands[v]
                .then(|| self.way(co[v], scale(looks[v], self.outward)))
                .flatten();
            out.push(way.filter(|way| norm(*way) < reach * self.cell));
        });
        // One that goes another way than those beside it has met something else.
        for _ in 0..4 {
            let odd = |&v: &usize| {
                let Some(way) = ways[v] else { return false };
                let near = self.net.joined[v].iter();
                let near =
                    near.filter_map(|&w| Some((ways[w]?, distance(co[v], co[w]).max(1e-12))));
                let (sum, whole) = near.fold((ZERO, 0.0), |(sum, whole), (way, far)| {
                    (add(sum, scale(way, 1.0 / far)), whole + 1.0 / far)
                });
                let mean = if whole > 0.0 {
                    scale(sum, 1.0 / whole)
                } else {
                    ZERO
                };
                distance(way, mean) > APART * self.cell
            };
            let odd: Vec<usize> = all.iter().copied().filter(odd).collect();
            odd.into_iter().for_each(|v| ways[v] = None);
        }
        ways
    }

    // How many cells from it the middle of each triangle is that has all of its corners on it.
    pub(crate) fn far(&self, co: &[V3], on: impl Fn(usize) -> bool) -> Vec<f64> {
        let these: Vec<[usize; 3]> = self
            .net
            .triangles
            .iter()
            .copied()
            .filter(|corners| corners.iter().all(|&v| on(v)))
            .collect();
        shared(&these, 256, |corners, out| {
            let [a, b, c] = corners.map(|v| co[v]);
            let look = scale(unit(cross(sub(b, a), sub(c, a))), self.outward);
            out.push(
                self.surface
                    .hit(scale(add(add(a, b), c), 1.0 / 3.0), look)
                    .distance
                    / self.cell,
            );
        })
    }
}
