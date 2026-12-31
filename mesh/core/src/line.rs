/* BLOCK_HEADER_BEGIN =======================================================================
File    : line.rs
Updated : 2026-12-31

# Description
Lines on a surface through picked places. Who asks for one says how a place is put onto the surface.
========================================================================= BLOCK_HEADER_END */

use crate::length::place_at;
use crate::mesh::steps;
use crate::vec3::*;

/// How often a line is halved at most beyond what its length asks for, where the surface bulges.
const MORE: u32 = 4;

// --------------------------------------------------------------------------------
/// The line straight from place to place, in pieces no longer than `step`.
// --------------------------------------------------------------------------------
pub fn straight<T>(places: &[V3], step: f64, onto: impl Fn(V3) -> T) -> Vec<T> {
    let mut out = vec![onto(places[0])];
    for pair in places.windows(2) {
        let count = (distance(pair[0], pair[1]) / step).ceil().max(1.0) as usize;
        out.extend((1..=count).map(|k| onto(place_at(pair, (0, k as f64 / count as f64)))));
    }
    out
}

// ============================================================
/// A place that a line goes through.
// ============================================================
#[derive(Clone, Copy, Debug)]
pub struct Stop {
    // ------------------------------------------------------------
    /// Where a point goes.
    // ------------------------------------------------------------
    pub at: V3,

    // ------------------------------------------------------------
    /// Where the surface looks there.
    // ------------------------------------------------------------
    pub looks: V3,

    // --------------------------------------------------------------------------------
    /// Whether the line may turn sharply there. Everywhere else it goes through
    /// without a kink.
    // --------------------------------------------------------------------------------
    pub corner: bool,
}

// --------------------------------------------------------------------------------
/// The line that bends evenly through all stops, in pieces no longer than about
/// `step`, and which of its places the stops are. Between two stops alone it
/// goes straight along the surface. `onto` puts a place that shall look some
/// way onto the surface, and tells where that looks there.
// --------------------------------------------------------------------------------
pub fn round(
    stops: &[Stop],
    closed: bool,
    step: f64,
    onto: impl Fn(V3, V3) -> (V3, V3),
) -> (Vec<Stop>, Vec<usize>) {
    let mut line = stops.to_vec();
    let mut kept: Vec<usize> = (0..stops.len()).collect();
    let spans = |line: &[Stop]| {
        let places: Vec<V3> = line.iter().map(|stop| stop.at).collect();
        steps(&places, closed)
            .into_iter()
            .map(|(a, b)| distance(a, b))
            .collect::<Vec<f64>>()
    };
    let longest = spans(&line).into_iter().fold(0.0, f64::max);
    let most = (longest / step).log2().ceil().max(0.0) as u32 + MORE;
    // Each place between two is put onto the surface before the next ones are found from it, so the line follows the
    // surface also where the stops are far apart.
    for _ in 0..most {
        let spans = spans(&line);
        if spans.iter().all(|&span| span <= step) {
            break;
        }
        let (mut next, mut now) = (Vec::with_capacity(2 * line.len()), vec![0; line.len()]);
        for (k, stop) in line.iter().enumerate() {
            now[k] = next.len();
            next.push(*stop);
            if spans.get(k).is_some_and(|&span| span > step) {
                let looks = unit(add(stop.looks, line[(k + 1) % line.len()].looks));
                let (at, looks) = onto(middle(&line, closed, k), looks);
                next.push(Stop {
                    at,
                    looks,
                    corner: false,
                });
            }
        }
        kept.iter_mut().for_each(|k| *k = now[*k]);
        line = next;
    }
    (line, kept)
}

/// The place halfway from one place of a line to the next, on the curve through both and the ones beside them.
fn middle(line: &[Stop], closed: bool, k: usize) -> V3 {
    let count = line.len();
    let next = (k + 1) % count;
    let (a, b) = (line[k].at, line[next].at);
    let way = sub(b, a);
    // Past an end or a corner it goes on straight.
    let before = if line[k].corner || (!closed && k == 0) {
        way
    } else {
        sub(a, line[(k + count - 1) % count].at)
    };
    let after = if line[next].corner || (!closed && next + 1 == count) {
        way
    } else {
        sub(line[(next + 1) % count].at, b)
    };
    // How it goes through a place follows more from the nearer of the two beside it, so that places picked unevenly
    // make no bumps.
    let through = |one: V3, other: V3| {
        let (near, far) = (norm(one), norm(other));
        let sum = add(scale(unit(one), far), scale(unit(other), near));
        scale(sum, 1.0 / (near + far).max(1e-300))
    };
    let bend = sub(through(before, way), through(way, after));
    add(scale(add(a, b), 0.5), scale(bend, norm(way) / 8.0))
}
