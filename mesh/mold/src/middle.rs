/* BLOCK_HEADER_BEGIN =======================================================================
File    : middle.rs
Updated : 2026-12-31

# Description
Which way is what: the front, up, and the plane in the middle that has the same on both of its
sides.
========================================================================= BLOCK_HEADER_END */

use modelique_mesh::surface::{Surface, areas, samples};
use modelique_mesh::vec3::*;

use crate::rules::Way;

// How many places of a surface are compared with what is on the other side.
const SAMPLES: usize = 900;
// Of the size of the surface: how far the other side may be off at first, and in the end.
const REACH: [f64; 2] = [0.1, 0.01];

// Where something is that is there on both sides of the middle, or once where the shape has no
// middle.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Side {
    First,
    Second,
    Only,
}

// The directions, each square to the others, and the plane in the middle.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Frame {
    pub(crate) front: V3,
    pub(crate) up: V3,
    // Away from the plane in the middle, to the first side.
    pub(crate) out: V3,
    // How far out the plane is.
    pub(crate) middle: f64,
    // How long one unit is.
    pub(crate) unit: f64,
    // Whether the second side is known to be the mirror image of the first one.
    pub(crate) alike: bool,
}

impl Frame {
    // The plane has this normal and is that far out; the front is turned until it lies in it.
    pub(crate) fn new(front: V3, out: V3, middle: f64) -> Frame {
        let front = unit(sub(front, scale(out, dot(front, out))));
        Frame {
            front,
            up: cross(front, out),
            out,
            middle,
            unit: 1.0,
            alike: false,
        }
    }

    // Beside the front, to the right of who looks at it.
    pub(crate) fn beside(front: V3) -> V3 {
        cross([0.0, 0.0, 1.0], front)
    }

    // Right and up for who looks at what faces this way; what faces up has the front at its lower
    // end.
    pub(crate) fn across(&self, seen: V3) -> [V3; 2] {
        let up = dot(self.up, seen);
        let lean = if up.abs() < 0.9 {
            self.up
        } else {
            scale(self.front, -up.signum())
        };
        let right = unit(cross(lean, seen));
        [right, cross(seen, right)]
    }

    pub(crate) fn way(&self, [front, up, out]: Way) -> V3 {
        add(
            add(scale(self.front, front), scale(self.up, up)),
            scale(self.out, out),
        )
    }

    // How far to the first side a place is, in the size of the model.
    pub(crate) fn side(&self, p: V3) -> f64 {
        dot(self.out, p) - self.middle
    }

    pub(crate) fn flip(&self, p: V3) -> V3 {
        sub(p, scale(self.out, 2.0 * self.side(p)))
    }

    // Where a place was picked on the other side of the middle, the same place on this one.
    pub(crate) fn on_side(&self, p: V3, side: Side) -> V3 {
        match side {
            Side::Only => p,
            _ if (self.side(p) < 0.0) == (side == Side::Second) => p,
            _ => self.flip(p),
        }
    }

    // A way as it is on the first side, on this one.
    pub(crate) fn way_on(&self, way: V3, side: Side) -> V3 {
        if side == Side::Second {
            self.flip_way(way)
        } else {
            way
        }
    }

    pub(crate) fn flip_way(&self, way: V3) -> V3 {
        sub(way, scale(self.out, 2.0 * dot(self.out, way)))
    }

    // The nearest place in the middle.
    pub(crate) fn drop(&self, p: V3) -> V3 {
        sub(p, scale(self.out, self.side(p)))
    }
}

// The plane that a surface is the most alike on both sides of, starting from the one upright and
// along the front, and how far the two sides are apart on average, in the size of the model.
pub(crate) fn find(co: &[V3], triangles: &[[usize; 3]], front: V3) -> (Frame, f64) {
    let spots = samples(triangles, &areas(co, triangles), SAMPLES);
    let places: Vec<(V3, V3)> = spots
        .iter()
        .map(|spot| (spot.of(co), spot.normal(co)))
        .collect();
    let mut out = Frame::beside(front);
    let across: Vec<f64> = places.iter().map(|(p, _)| dot(*p, out)).collect();
    let mut middle = median(&across);
    let center = scale(
        places.iter().fold(ZERO, |sum, (p, _)| add(sum, *p)),
        1.0 / places.len().max(1) as f64,
    );
    let size = 2.0
        * places
            .iter()
            .map(|(p, _)| distance(*p, center))
            .fold(0.0, f64::max);
    let surface = Surface::new(co, triangles.iter().copied(), REACH[0] * size);
    let mut reach = REACH[0] * size;
    let mut apart = 0.0;
    for _ in 0..40 {
        // The plane may tip along the front and along what is up, and go outwards. A place `p` that
        // is mirrored to `q` then goes with it, and what counts is how far it is from the surface
        // there, straight out of it.
        let ways = [front, cross(front, out)].map(|way| unit(sub(way, scale(out, dot(way, out)))));
        let frame = Frame::new(front, out, middle);
        let (mut left, mut right) = ([ZERO; 3], ZERO);
        let (mut off, mut met) = (0.0, 0);
        for &(p, normal) in &places {
            let q = frame.flip(p);
            let Some(hit) = surface
                .alike(q, frame.flip_way(normal))
                .filter(|hit| hit.distance <= reach)
            else {
                continue;
            };
            let away = dot(hit.normal, sub(q, hit.place));
            let (n, side) = (hit.normal, frame.side(p));
            // Tipping by a small angle turns the plane around the center of the surface.
            let tip =
                |way: V3| -2.0 * (dot(way, sub(p, center)) * dot(n, out) + side * dot(n, way));
            let slope = [tip(ways[0]), tip(ways[1]), 2.0 * dot(n, out)];
            (0..3).for_each(|k| left[k] = add(left[k], scale(slope, slope[k])));
            right = sub(right, scale(slope, away));
            (off, met) = (off + hit.distance, met + 1);
        }
        apart = off / met.max(1) as f64;
        let Some([a, b, more]) = solved(&left, right) else {
            break;
        };
        let tipped = unit(add(out, add(scale(ways[0], a), scale(ways[1], b))));
        // The place on the plane beside the center stays, but for the way it goes.
        let at = add(center, scale(out, middle + more - dot(out, center)));
        let moved = distance(tipped, out) * size + more.abs();
        (out, middle) = (tipped, dot(tipped, at));
        if moved < 1e-9 * size && reach <= REACH[1] * size {
            break;
        }
        reach = (reach * 0.7).max(REACH[1] * size);
    }
    (Frame::new(front, out, middle), apart)
}

// The vector that the matrix, which is symmetric, makes the right side of.
fn solved(m: &[V3; 3], right: V3) -> Option<V3> {
    let whole = dot(m[0], cross(m[1], m[2]));
    let rough = m[0][0] * m[1][1] * m[2][2];
    let part = |a: usize, b: usize| dot(right, cross(m[a], m[b])) / whole;
    (whole > 1e-9 * rough).then(|| [part(1, 2), part(2, 0), part(0, 1)])
}
