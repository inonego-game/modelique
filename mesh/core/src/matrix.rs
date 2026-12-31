/* BLOCK_HEADER_BEGIN =======================================================================
File    : matrix.rs
Updated : 2026-12-31

# Description
Matrices of three by three.
========================================================================= BLOCK_HEADER_END */

use crate::vec3::*;

pub use modelique_core::vec3::{M3, matmul, times, transposed};

// ------------------------------------------------------------
/// The matrix that changes nothing.
// ------------------------------------------------------------
pub const ALL: M3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

// ------------------------------------------------------------
/// Every number of the matrix times one.
// ------------------------------------------------------------
pub fn scaled(m: &M3, by: f64) -> M3 {
    m.map(|row| scale(row, by))
}

// ------------------------------------------------------------
/// The sum of two matrices.
// ------------------------------------------------------------
pub fn plus(a: &M3, b: &M3) -> M3 {
    [0, 1, 2].map(|k| add(a[k], b[k]))
}

// --------------------------------------------------------------------------------
/// The matrix that leaves of a vector its part along the unit vector n, or with
/// `across` the part across it.
// --------------------------------------------------------------------------------
pub fn part(n: V3, across: bool) -> M3 {
    let along = n.map(|x| scale(n, x));
    if across {
        [0, 1, 2].map(|k| sub(ALL[k], along[k]))
    } else {
        along
    }
}
