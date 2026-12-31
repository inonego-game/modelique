/* BLOCK_HEADER_BEGIN =======================================================================
File    : dense.rs
Updated : 2026-12-31

# Description
Small systems in which everything has to do with everything.
========================================================================= BLOCK_HEADER_END */

use modelique_mesh::vec3::*;

// Solve `a x = b`, or nothing where the rows do not say it. The rows of both are used up.
pub(crate) fn solve(mut a: Vec<Vec<f64>>, mut b: Vec<V3>) -> Option<Vec<V3>> {
    let n = b.len();
    for k in 0..n {
        let best = (k..n).max_by(|&i, &j| a[i][k].abs().total_cmp(&a[j][k].abs()))?;
        a.swap(k, best);
        b.swap(k, best);
        if a[k][k].abs() < 1e-14 {
            return None;
        }
        let (done, rest) = a.split_at_mut(k + 1);
        let (pivot, own) = (&done[k], b[k]);
        for (row, right) in rest.iter_mut().zip(&mut b[k + 1..]) {
            let by = row[k] / pivot[k];
            if by != 0.0 {
                row[k..]
                    .iter_mut()
                    .zip(&pivot[k..])
                    .for_each(|(x, y)| *x -= by * y);
                *right = sub(*right, scale(own, by));
            }
        }
    }
    for k in (0..n).rev() {
        let sum = (k + 1..n).fold(b[k], |sum, j| sub(sum, scale(b[j], a[k][j])));
        b[k] = scale(sum, 1.0 / a[k][k]);
    }
    Some(b)
}

// The coefficients with which the columns come nearest to the values, all of it weighed.
pub(crate) fn nearest(rows: &[Vec<f64>], values: &[f64], weights: &[f64]) -> Option<Vec<f64>> {
    let n = rows.first()?.len();
    let (mut a, mut b) = (vec![vec![0.0; n]; n], vec![ZERO; n]);
    for ((row, value), weight) in rows.iter().zip(values).zip(weights) {
        for i in 0..n {
            (0..n).for_each(|j| a[i][j] += weight * row[i] * row[j]);
            b[i][0] += weight * row[i] * value;
        }
    }
    Some(solve(a, b)?.into_iter().map(|x| x[0]).collect())
}

pub(crate) fn sum(row: &[f64], by: &[f64]) -> f64 {
    row.iter().zip(by).map(|(a, b)| a * b).sum()
}

// The same, but what lies far off counts less with every round. `slack` is how far off is still
// near.
pub(crate) fn robust(
    rows: &[Vec<f64>],
    values: &[f64],
    weights: &[f64],
    slack: f64,
) -> Option<Vec<f64>> {
    let mut found = nearest(rows, values, weights)?;
    for _ in 0..30 {
        let off = rows
            .iter()
            .zip(values)
            .map(|(row, value)| (sum(row, &found) - value).abs().max(slack));
        let now: Vec<f64> = off.zip(weights).map(|(off, weight)| weight / off).collect();
        found = nearest(rows, values, &now)?;
    }
    Some(found)
}
