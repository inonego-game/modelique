/* BLOCK_HEADER_BEGIN =======================================================================
File    : pose.rs
Updated : 2026-12-31

# Description
Setting a thing elsewhere as it is: the pose that brings points nearest to others, and turns.
========================================================================= BLOCK_HEADER_END */

use crate::matrix::{ALL, M3, times, transposed};
use crate::vec3::*;

pub use modelique_core::reference::Pose;

// --------------------------------------------------------------------------------
/// The one that brings the points nearest to where they shall be. It never
/// mirrors. With `within`, the normal of a plane and how far out the plane
/// is, that plane stays the same one.
// --------------------------------------------------------------------------------
pub fn onto(from: &[V3], to: &[V3], within: Option<(V3, f64)>) -> Pose {
    let middle = |all: &[V3]| {
        scale(
            all.iter().fold(ZERO, |sum, &p| add(sum, p)),
            1.0 / all.len().max(1) as f64,
        )
    };
    let (a, b) = (middle(from), middle(to));
    let flat = |p: V3| within.map_or(p, |(n, _)| sub(p, scale(n, dot(n, p))));
    let pairs = || {
        from.iter()
            .zip(to)
            .map(|(&p, &q)| (flat(sub(p, a)), flat(sub(q, b))))
    };
    let turn = match within {
        Some((n, _)) => {
            let turned = |(p, q): (V3, V3)| (dot(n, cross(p, q)), dot(p, q));
            let (sin, cos) = pairs()
                .map(turned)
                .fold((0.0, 0.0), |sum, x| (sum.0 + x.0, sum.1 + x.1));
            around(n, sin.atan2(cos))
        }
        None => nearest_turn(pairs()),
    };
    let gained: f64 = pairs().map(|(p, q)| dot(times(&turn, p), q)).sum();
    let whole: f64 = pairs().map(|(p, _)| dot(p, p)).sum();
    let size = if whole > 0.0 && gained > 0.0 {
        gained / whole
    } else {
        1.0
    };
    let shift = sub(b, scale(times(&turn, a), size));
    let kept = |(n, out): (V3, f64)| add(flat(shift), scale(n, out * (1.0 - size)));
    Pose {
        size,
        turn,
        shift: within.map_or(shift, kept),
    }
}

// ------------------------------------------------------------
/// Turning around a unit vector, in radians.
// ------------------------------------------------------------
pub fn around(n: V3, by: f64) -> M3 {
    let (sin, cos) = by.sin_cos();
    let turned = |p: V3| {
        add(
            add(scale(p, cos), scale(cross(n, p), sin)),
            scale(n, dot(n, p) * (1.0 - cos)),
        )
    };
    transposed(&ALL.map(turned))
}

/// The turn that brings the first of the pairs nearest to the second: the unit quaternion that a matrix made from them
/// stretches the most.
fn nearest_turn(pairs: impl Iterator<Item = (V3, V3)>) -> M3 {
    let mut s = [[0.0; 3]; 3];
    for (p, q) in pairs {
        (0..3).for_each(|k| s[k] = add(s[k], scale(q, p[k])));
    }
    let off = [s[1][2] - s[2][1], s[2][0] - s[0][2], s[0][1] - s[1][0]];
    let trace = s[0][0] + s[1][1] + s[2][2];
    let mut m = [[0.0; 4]; 4];
    m[0][0] = trace;
    for i in 0..3 {
        (m[0][i + 1], m[i + 1][0]) = (off[i], off[i]);
        for j in 0..3 {
            m[i + 1][j + 1] = s[i][j] + s[j][i] - if i == j { trace } else { 0.0 };
        }
    }
    let (values, ways) = eigen(m);
    // Where nothing says how to turn, all are alike, and the first one turns nothing.
    let best = (0..4)
        .rev()
        .max_by(|&i, &j| values[i].total_cmp(&values[j]))
        .unwrap_or(0);
    let [w, x, y, z] = [0, 1, 2, 3].map(|k| ways[k][best]);
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - w * z),
            2.0 * (x * z + w * y),
        ],
        [
            2.0 * (x * y + w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - w * x),
        ],
        [
            2.0 * (x * z - w * y),
            2.0 * (y * z + w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ]
}

/// How much a symmetric matrix stretches along which ways, the ways as columns: every pair of rows is turned until
/// nothing is left beside the diagonal.
fn eigen(mut m: [[f64; 4]; 4]) -> ([f64; 4], [[f64; 4]; 4]) {
    let mut ways = [[0.0; 4]; 4];
    (0..4).for_each(|k| ways[k][k] = 1.0);
    for _ in 0..32 {
        for (i, j) in [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)] {
            if m[i][j] == 0.0 {
                continue;
            }
            let (sin, cos) = (0.5 * (2.0 * m[i][j]).atan2(m[j][j] - m[i][i])).sin_cos();
            for row in &mut m {
                (row[i], row[j]) = (cos * row[i] - sin * row[j], sin * row[i] + cos * row[j]);
            }
            let (one, other) = (m[i], m[j]);
            m[i] = [0, 1, 2, 3].map(|k| cos * one[k] - sin * other[k]);
            m[j] = [0, 1, 2, 3].map(|k| sin * one[k] + cos * other[k]);
            for row in &mut ways {
                (row[i], row[j]) = (cos * row[i] - sin * row[j], sin * row[i] + cos * row[j]);
            }
        }
    }
    ([m[0][0], m[1][1], m[2][2], m[3][3]], ways)
}
