/* BLOCK_HEADER_BEGIN =======================================================================
File    : pocket.rs
Updated : 2026-12-31

# Description
Places that nobody sees from outside, such as the walls of a hole: they go along with what is around
them.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, BTreeSet, HashSet};

use modelique_mesh::shared;
use modelique_mesh::surface::Surface;
use modelique_mesh::vec3::*;

use crate::dense::solve;
use crate::find::Form;
use crate::net::Net;

// Units: how far away what hides a place may be.
const HIDES: f64 = 0.6;
// How many of the nine ways out from a place are closed off at least when it is hidden.
const CLOSED: usize = 8;
// Of how far a pocket reaches: how far away the surface around it still says how it moves.
const AROUND: f64 = 1.6;
// How many places are asked in all, where not more of them are on the edge of the pocket, and how
// many at most behind the skin and as many again where the walls start.
const ENOUGH: usize = 600;
const BEHIND: usize = 300;

// How little the walls and what lies behind the skin insist on their place. They give way to the
// rest where these disagree.
const SOFT: f64 = 0.05;
// The sine of the corner of a face below which one cannot tell how the face lies.
const FLAT: f64 = 1e-6;

// The points that the surface itself hides on nearly all ways out from them.
pub(crate) fn hidden(form: &Form, these: &[usize], normals: &[V3]) -> Vec<usize> {
    let unit_ = form.frame.unit;
    shared(these, 64, |&v, out| {
        let n = normals[v];
        let side = unit(cross(
            n,
            if n[0].abs() < 0.7 {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 1.0, 0.0]
            },
        ));
        let other = cross(n, side);
        let tilted = (0..8).map(|k| {
            let (sin, cos) = (std::f64::consts::TAU * k as f64 / 8.0).sin_cos();
            add(n, add(scale(side, cos), scale(other, sin)))
        });
        let from = add(form.co[v], scale(n, 0.005 * unit_));
        let closed = |way: &V3| {
            form.surface
                .seen(from, *way)
                .is_some_and(|hit| hit.distance < HIDES * unit_)
        };
        if std::iter::once(n).chain(tilted).filter(closed).count() >= CLOSED {
            out.push(v);
        }
    })
}

// How a corner of the skin lies: along its first edge, out of it and across both. None where it is
// pressed flat.
fn lies([a, b, c]: [V3; 3]) -> Option<[V3; 3]> {
    let along = unit(sub(b, a));
    let normal = cross(along, unit(sub(c, a)));
    let normal = (norm(normal) > FLAT).then(|| unit(normal))?;
    Some([along, normal, cross(along, normal)])
}

// How the points of the pockets move, given how all others do: the space between moves as smoothly
// as it can, and what lay so far behind the skin stays so far behind it, whichever way that turns.
// The walls keep their angle to it.
pub(crate) fn follow(
    form: &Form,
    net: &Net,
    pockets: &[Vec<usize>],
    by: &mut [V3],
) -> Result<(), String> {
    let co = form.co;
    let inside: HashSet<usize> = pockets.iter().flatten().copied().collect();
    let used = net.used();
    let outside: Vec<&[usize; 3]> = net
        .triangles
        .iter()
        .filter(|corners| corners.iter().all(|v| !inside.contains(v)))
        .collect();
    for pocket in pockets {
        let near = pocket
            .iter()
            .flat_map(|&v| net.near[v].iter().map(|near| near.0));
        let rim: BTreeSet<usize> = near.filter(|v| !inside.contains(v)).collect();
        if rim.is_empty() {
            continue;
        }
        let center = scale(
            rim.iter().fold(ZERO, |sum, &v| add(sum, co[v])),
            1.0 / rim.len() as f64,
        );
        let reach = AROUND
            * pocket
                .iter()
                .map(|&v| distance(co[v], center))
                .fold(0.0, f64::max);
        // Places whose way is known, with that way.
        let mut known: Vec<(V3, V3)> = rim.iter().map(|&v| (co[v], by[v])).collect();
        let own: HashSet<usize> = pocket.iter().copied().collect();
        let walls = net
            .triangles
            .iter()
            .copied()
            .filter(|corners| corners.iter().any(|v| own.contains(v)));
        let walls: Vec<[usize; 3]> = walls.collect();
        let edges: HashSet<(usize, usize)> = walls
            .iter()
            .flat_map(|&[a, b, c]| [(a, b), (b, c), (c, a)])
            .collect();
        let walls = Surface::new(co, walls.into_iter(), HIDES * form.frame.unit);
        let is_near =
            |corners: &&[usize; 3]| corners.iter().any(|&v| distance(co[v], center) < reach);
        let near: Vec<&[usize; 3]> = outside.iter().copied().filter(is_near).collect();
        let behind = shared(&near, 64, |corners, out| {
            let place = |at: &dyn Fn(usize) -> V3| {
                let [a, b, c] = corners.map(at);
                let inwards = scale(unit(cross(sub(b, a), sub(c, a))), -form.outward);
                (scale(add(add(a, b), c), 1.0 / 3.0), inwards)
            };
            let (from, way) = place(&|v| co[v]);
            let hit = walls.seen(from, way).map(|hit| hit.distance);
            if let Some(far) = hit.filter(|far| *far < HIDES * form.frame.unit) {
                let (to, turned) = place(&|v| add(co[v], by[v]));
                let was = add(from, scale(way, far));
                out.push((was, sub(add(to, scale(turned, far)), was)));
            }
        });
        let exact = known.len();
        known.extend(behind.iter().step_by(behind.len() / BEHIND + 1));
        // Where a wall starts, it leaves the skin at the same angle as before, however far that has
        // turned.
        let mut first: BTreeMap<usize, (V3, f64)> = BTreeMap::new();
        for corners in &near {
            for k in 0..3 {
                let corners = [0, 1, 2].map(|j| corners[(k + j) % 3]);
                let [a, b, _] = corners;
                if !edges.contains(&(b, a)) {
                    continue;
                }
                let (before, after) = (
                    lies(corners.map(|v| co[v])),
                    lies(corners.map(|v| add(co[v], by[v]))),
                );
                let Some((before, after)) = before.zip(after) else {
                    continue;
                };
                for v in [a, b] {
                    for &w in net.joined[v].iter().filter(|w| own.contains(w)) {
                        let off = sub(co[w], co[v]);
                        let ways = before.iter().zip(after);
                        let turned =
                            ways.fold(ZERO, |sum, (was, is)| add(sum, scale(is, dot(*was, off))));
                        let sum = first.entry(w).or_insert((ZERO, 0.0));
                        *sum = (
                            add(sum.0, sub(add(add(co[v], by[v]), turned), co[w])),
                            sum.1 + 1.0,
                        );
                    }
                }
            }
        }
        let every = first.len() / BEHIND + 1;
        known.extend(
            first
                .into_iter()
                .step_by(every)
                .map(|(w, (sum, count))| (co[w], scale(sum, 1.0 / count))),
        );
        let soft = exact..known.len();
        let close =
            |v: &usize| !inside.contains(v) && !rim.contains(v) && distance(co[*v], center) < reach;
        let others: Vec<usize> = used.iter().copied().filter(close).collect();
        let room = ENOUGH.saturating_sub(known.len()).max(1);
        known.extend(
            others
                .iter()
                .step_by(others.len() / room + 1)
                .map(|&v| (co[v], by[v])),
        );

        // Each place counts by its distance, and all of it is on top of one turning, stretching and
        // moving of all.
        let long = reach.max(1e-300);
        let whole = |p: V3| {
            let p = scale(sub(p, center), 1.0 / long);
            [1.0, p[0], p[1], p[2]]
        };
        let count = known.len();
        let mut rows = vec![vec![0.0; count + 4]; count + 4];
        for i in 0..count {
            (0..count).for_each(|j| rows[i][j] = distance(known[i].0, known[j].0) / long);
            if soft.contains(&i) {
                rows[i][i] = -SOFT;
            }
            for (k, value) in whole(known[i].0).into_iter().enumerate() {
                (rows[i][count + k], rows[count + k][i]) = (value, value);
            }
        }
        let mut right: Vec<V3> = known.iter().map(|known| known.1).collect();
        right.extend([ZERO; 4]);
        let found =
            solve(rows, right).ok_or("the places around a hidden part are all in one plane")?;
        let moved = shared(pocket, 64, |&v, out| {
            let counts = known
                .iter()
                .map(|known| distance(co[v], known.0) / long)
                .chain(whole(co[v]));
            out.push(
                counts
                    .zip(&found)
                    .fold(ZERO, |sum, (count, by)| add(sum, scale(*by, count))),
            );
        });
        pocket
            .iter()
            .zip(moved)
            .for_each(|(&v, moved)| by[v] = moved);
    }
    Ok(())
}
