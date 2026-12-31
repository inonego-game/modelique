/* BLOCK_HEADER_BEGIN =======================================================================
File    : outline.rs
Updated : 2026-12-31

# Description
What is settled before the flow: the outlines of openings and the thickness of narrow bands.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, HashSet};

use modelique_mesh::length::{along, number, shares};
use modelique_mesh::mesh::{Edge, key, steps};
use modelique_mesh::vec3::*;

use crate::curve::{Fit, THIRD, differences, smooth, spline, stiffness};
use crate::lines::Flow;
use crate::solve::WAVES;

// Fewest rungs in a row that say how thick a band is.
const RUNGS: usize = 4;

// The curve the points of an outline form, followed by its length, at each of the points.
pub(crate) fn through(points: &[V3], closed: bool) -> Vec<V3> {
    let n = points.len();
    if n < 4 {
        return points.to_vec();
    }
    let at = shares(points, closed);
    Fit::new(
        spline(&at[..n], n, closed),
        n,
        &differences(n, closed, &THIRD),
        stiffness(WAVES),
        1e-9,
    )
    .without_strays(points, !closed)
}

// The points of an outline on its curve, with cell lengths that change evenly from one to the next.
pub(crate) fn settled(points: &[V3], closed: bool) -> Vec<V3> {
    let curve = through(points, closed);
    let n = points.len();
    if n < 5 {
        return curve;
    }
    let ends = if closed { n } else { n - 1 };
    let lengths: Vec<V3> = (0..ends)
        .map(|i| {
            [
                distance(points[i], points[(i + 1) % n]).max(1e-12).ln(),
                0.0,
                0.0,
            ]
        })
        .collect();
    let lengths: Vec<f64> = smooth(&lengths, closed, WAVES)
        .iter()
        .map(|x| x[0].exp())
        .collect();

    let at = along(&curve, closed);
    let length = at[ends].max(1e-12);
    let scaled = length / lengths.iter().sum::<f64>();
    let mut place = 0.0;
    let mut places = vec![0.0];
    for step in &lengths {
        place += step * scaled;
        places.push(place);
    }
    places.truncate(n);
    if closed {
        // nothing marks a start on a ring: it is turned to where the points move least
        let ahead: Vec<f64> = places.iter().zip(&at).map(|(a, b)| a - b).collect();
        let turn = median(&ahead);
        places
            .iter_mut()
            .for_each(|p| *p = (*p - turn).rem_euclid(length));
    }
    let point = |p: f64| {
        let (i, part) = number(&at, p);
        add(curve[i], scale(sub(curve[(i + 1) % n], curve[i]), part))
    };
    places.into_iter().map(point).collect()
}

// The edges of lines too short to have a flow, each as (from, to, the way between them). Side by side in a band
// they form a run of their own. Only edges with an end that `moves` count.
pub(crate) fn thickness(
    flow: &Flow,
    co: &[V3],
    moves: impl Fn(usize) -> bool,
) -> Vec<(usize, usize, V3)> {
    let mut short: BTreeMap<Edge, V3> = BTreeMap::new(); // from the smaller point to the larger one
    for run in flow.lines.iter().filter(|run| run.items.len() < 4) {
        for (a, b) in steps(&run.items, run.closed) {
            let (a, b) = key(a, b);
            if moves(a) || moves(b) {
                short.insert((a, b), sub(co[b], co[a]));
            }
        }
    }
    let known: HashSet<Edge> = short.keys().copied().collect();
    let mut settle = |rungs: &[Edge], closed: bool| {
        if rungs.len() < RUNGS || (closed && rungs.len() < WAVES as usize) {
            return;
        }
        let ways: Vec<V3> = rungs.iter().map(|&(a, b)| sub(co[b], co[a])).collect();
        for (&(a, b), way) in rungs.iter().zip(smooth(&ways, closed, WAVES)) {
            short.insert(key(a, b), if a < b { way } else { scale(way, -1.0) });
        }
    };
    for band in &flow.bands {
        let narrow: Vec<bool> = band
            .items
            .iter()
            .map(|&(a, b)| known.contains(&key(a, b)))
            .collect();
        if band.closed && narrow.iter().all(|&x| x) {
            settle(&band.items, true);
            continue;
        }
        let turn = if band.closed {
            narrow.iter().position(|&x| !x).unwrap_or(0)
        } else {
            0
        };
        let mut run = Vec::new();
        for i in 0..band.items.len() {
            let i = (i + turn) % band.items.len();
            if narrow[i] {
                run.push(band.items[i]);
            } else {
                settle(&std::mem::take(&mut run), false);
            }
        }
        settle(&run, false);
    }
    short.into_iter().map(|((a, b), way)| (a, b, way)).collect()
}
