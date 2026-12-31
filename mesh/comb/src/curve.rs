/* BLOCK_HEADER_BEGIN =======================================================================
File    : curve.rs
Updated : 2026-12-31

# Description
The smooth run that a row of values forms: a least-squares fit in which short waves cost much
and, where asked, a value far off the rest weighs little.
========================================================================= BLOCK_HEADER_END */

use modelique_mesh::vec3::*;

// Rounds in which stray values lose their weight.
const ROUNDS: usize = 8;
// A value this many times farther off than the median counts as a stray.
const STRAY: f64 = 3.0;
// The weight of a value that does not count.
const LEAST: f64 = 0.02;
const HELD: f64 = 1e4;

// The coefficients of the change of curvature over four points in a row.
pub(crate) const THIRD: [f64; 4] = [-1.0, 3.0, -3.0, 1.0];

// The weight of third differences that takes away waves shorter than this many steps.
pub(crate) fn stiffness(waves: f64) -> f64 {
    (2.0 * (std::f64::consts::PI / waves).sin()).powi(-6)
}

// Rows of few entries: (column, value).
pub(crate) type Rows = Vec<Vec<(usize, f64)>>;

// How a run follows from its control values.
pub(crate) struct Fit {
    basis: Rows,
    // The square matrix of what bending the run costs.
    cost: Vec<f64>,
    controls: usize,
}

impl Fit {
    pub(crate) fn new(basis: Rows, controls: usize, bends: &Rows, weight: f64, floor: f64) -> Fit {
        let mut cost = vec![0.0; controls * controls];
        for row in bends {
            for &(i, x) in row {
                row.iter()
                    .for_each(|&(j, y)| cost[i * controls + j] += weight * x * y);
            }
        }
        (0..controls).for_each(|i| cost[i * controls + i] += floor);
        Fit {
            basis,
            cost,
            controls,
        }
    }

    pub(crate) fn through(&self, values: &[V3], weights: &[f64]) -> Vec<V3> {
        let mut matrix = self.cost.clone();
        let mut right = vec![ZERO; self.controls];
        for ((row, &value), &w) in self.basis.iter().zip(values).zip(weights) {
            for &(i, x) in row {
                right[i] = add(right[i], scale(value, w * x));
                row.iter()
                    .for_each(|&(j, y)| matrix[i * self.controls + j] += w * x * y);
            }
        }
        solve(&mut matrix, &mut right);
        self.basis
            .iter()
            .map(|row| {
                row.iter()
                    .fold(ZERO, |sum, &(i, x)| add(sum, scale(right[i], x)))
            })
            .collect()
    }

    // The run through the values in which strays count for little. With `ends` the first and last value stay.
    pub(crate) fn without_strays(&self, values: &[V3], ends: bool) -> Vec<V3> {
        let n = values.len();
        let held = |i: usize| ends && (i == 0 || i == n - 1);
        let mut weights: Vec<f64> = (0..n).map(|i| if held(i) { HELD } else { 1.0 }).collect();
        let mut run = Vec::new();
        for _ in 0..ROUNDS {
            run = self.through(values, &weights);
            let off: Vec<f64> = run
                .iter()
                .zip(values)
                .map(|(&a, &b)| distance(a, b))
                .collect();
            let free: Vec<f64> = (0..n).filter(|&i| !held(i)).map(|i| off[i]).collect();
            let cut = (STRAY * median(&free)).max(1e-9);
            (0..n)
                .filter(|&i| !held(i))
                .for_each(|i| weights[i] = trust(off[i], cut).max(LEAST));
        }
        run
    }
}

// The weight of a value that lies this far off its run.
pub(crate) fn trust(off: f64, cut: f64) -> f64 {
    if off < cut {
        (1.0 - (off / cut).powi(2)).powi(2)
    } else {
        LEAST
    }
}

// Solve a symmetric positive system in place (Cholesky).
fn solve(matrix: &mut [f64], right: &mut [V3]) {
    let n = right.len();
    for j in 0..n {
        for k in 0..j {
            let x = matrix[j * n + k];
            if x != 0.0 {
                (j..n).for_each(|i| matrix[i * n + j] -= matrix[i * n + k] * x);
            }
        }
        let pivot = matrix[j * n + j].max(1e-300).sqrt();
        (j..n).for_each(|i| matrix[i * n + j] /= pivot);
    }
    for i in 0..n {
        for k in 0..i {
            right[i] = sub(right[i], scale(right[k], matrix[i * n + k]));
        }
        right[i] = scale(right[i], 1.0 / matrix[i * n + i]);
    }
    for i in (0..n).rev() {
        for k in i + 1..n {
            right[i] = sub(right[i], scale(right[k], matrix[k * n + i]));
        }
        right[i] = scale(right[i], 1.0 / matrix[i * n + i]);
    }
}

// Differences of neighbouring values; a ring is followed around its start.
pub(crate) fn differences(count: usize, closed: bool, coefficients: &[f64]) -> Rows {
    let last = if closed {
        count
    } else {
        (count + 1).saturating_sub(coefficients.len())
    };
    (0..last)
        .map(|i| {
            coefficients
                .iter()
                .enumerate()
                .map(|(j, &c)| ((i + j) % count, c))
                .collect()
        })
        .collect()
}

// The values without waves shorter than `waves` steps and without strays.
pub(crate) fn smooth(values: &[V3], closed: bool, waves: f64) -> Vec<V3> {
    let n = values.len();
    if n < 4 {
        return values.to_vec();
    }
    let each = (0..n).map(|i| vec![(i, 1.0)]).collect();
    Fit::new(
        each,
        n,
        &differences(n, closed && n >= 6, &THIRD),
        stiffness(waves),
        0.0,
    )
    .without_strays(values, false)
}

// The cubic spline with `count` control points at the places `at`, which run from 0 to 1.
pub(crate) fn spline(at: &[f64], count: usize, closed: bool) -> Rows {
    if closed {
        return at
            .iter()
            .map(|u| {
                let place = u * count as f64;
                let (first, f) = (place.floor() as usize, place.fract());
                let parts = [
                    (1.0 - f).powi(3),
                    3.0 * f.powi(3) - 6.0 * f * f + 4.0,
                    -3.0 * f.powi(3) + 3.0 * f * f + 3.0 * f + 1.0,
                    f.powi(3),
                ];
                parts
                    .iter()
                    .enumerate()
                    .map(|(k, p)| ((first + count + k - 1) % count, p / 6.0))
                    .collect()
            })
            .collect();
    }
    let spans = count - 3;
    let knot = |i: usize| (i.saturating_sub(3) as f64 / spans as f64).min(1.0);
    at.iter()
        .map(|&u| {
            let t = u.clamp(0.0, 1.0 - 1e-9);
            let span = 3 + (0..spans).rev().find(|&i| t >= knot(i + 3)).unwrap_or(0);
            let mut parts = vec![1.0];
            for degree in 1..=3 {
                let mut next = vec![0.0; degree + 1];
                for (k, part) in parts.iter().enumerate() {
                    let i = span + 1 + k; // the knot right of this part's piece
                    let (low, high) = (knot(i - degree), knot(i));
                    next[k] += part * (high - t) / (high - low);
                    next[k + 1] += part * (t - low) / (high - low);
                }
                parts = next;
            }
            parts
                .into_iter()
                .enumerate()
                .map(|(k, part)| (span - 3 + k, part))
                .collect()
        })
        .collect()
}
