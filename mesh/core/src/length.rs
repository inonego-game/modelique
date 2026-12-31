/* BLOCK_HEADER_BEGIN =======================================================================
File    : length.rs
Updated : 2026-12-31

# Description
Lines by their length: how far along a line its places are, and which place is so far along.
========================================================================= BLOCK_HEADER_END */

use crate::mesh::steps;
use crate::vec3::*;

// --------------------------------------------------------------------------------
/// How far along a line each of its places is. For a closed one there is one
/// more at the end: once around.
// --------------------------------------------------------------------------------
pub fn along(line: &[V3], closed: bool) -> Vec<f64> {
    let mut far = 0.0;
    let mut out = vec![far];
    out.extend(steps(line, closed).into_iter().map(|(from, to)| {
        far += distance(from, to);
        far
    }));
    out
}

// ------------------------------------------------------------
/// How long a line is.
// ------------------------------------------------------------
pub fn long(line: &[V3], closed: bool) -> f64 {
    steps(line, closed)
        .into_iter()
        .map(|(from, to)| distance(from, to))
        .sum()
}

// ----------------------------------------------------------------------
/// How far along a line each of its places is, from 0 to 1.
// ----------------------------------------------------------------------
pub fn shares(line: &[V3], closed: bool) -> Vec<f64> {
    let along = along(line, closed);
    let whole = along[along.len() - 1].max(1e-300);
    along.into_iter().map(|far| far / whole).collect()
}

// --------------------------------------------------------------------------------
/// The number of the last place before one that is so far along, with the share
/// of the way from there to the next one. `along` is how far along each place
/// is, by the length or as shares.
// --------------------------------------------------------------------------------
pub fn number(along: &[f64], far: f64) -> (usize, f64) {
    let next = along
        .partition_point(|&other| other <= far)
        .clamp(1, along.len() - 1);
    let (from, to) = (along[next - 1], along[next]);
    (
        next - 1,
        ((far - from) / (to - from).max(1e-300)).clamp(0.0, 1.0),
    )
}

// --------------------------------------------------------------------------------
/// The place on a line with a number and a share of the way to the next one.
/// After the last one of a closed line comes the first.
// --------------------------------------------------------------------------------
pub fn place_at(line: &[V3], (k, share): (usize, f64)) -> V3 {
    add(
        scale(line[k], 1.0 - share),
        scale(line[(k + 1) % line.len()], share),
    )
}

// --------------------------------------------------------------------------------
/// So many places along a line from its beginning to its end, all as far from
/// each other along it.
// --------------------------------------------------------------------------------
pub fn even(line: &[V3], count: usize) -> Vec<V3> {
    let shares = shares(line, false);
    (0..count)
        .map(|k| place_at(line, number(&shares, k as f64 / (count - 1) as f64)))
        .collect()
}
