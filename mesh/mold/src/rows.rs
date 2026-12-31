/* BLOCK_HEADER_BEGIN =======================================================================
File    : rows.rs
Updated : 2026-12-31

# Description
Rows of points beside a line, put where the surface bends: straight edges between them then stay as
close to the cut through the surface as they can.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, HashMap};

use modelique_mesh::length::{even, long, number, place_at, shares};
use modelique_mesh::mesh::Mesh;
use modelique_mesh::shared;
use modelique_mesh::vec3::*;

use crate::line::Line;
use crate::middle::Frame;
use crate::net::Net;

// Places along a cut.
const PLACES: usize = 61;
// How much the wished share of the way counts, and how much more once those of the columns beside
// are known.
const WISH: (f64, f64) = (0.6, 4.0);
// What part of the wish is what the columns beside have, the rest is how it was.
const LIKE: f64 = 0.85;
const ROUNDS: usize = 6;
// Of an even share: how near to each other two rows may be.
const NARROW: f64 = 0.35;
// A cut that is so much longer than the column went another way.
const LONG: f64 = 2.2;

// The rows beside lines.
pub(crate) struct Placed {
    // The points of each column, from the line on.
    pub(crate) columns: Vec<Vec<usize>>,
    // Columns that go on regularly, but have no cut.
    pub(crate) lost: usize,
}

// A way out from a line that is regular for as many rows as there shall be, and one more, which
// stays.
fn columns(mesh: &Mesh, net: &Net, lines: &[Vec<usize>], count: usize) -> Vec<Vec<usize>> {
    let on: Vec<usize> = lines.iter().flatten().copied().collect();
    let outside = net.outside(&on);
    let mut starts = on;
    starts.sort_unstable();
    starts.dedup();
    let column = |&v: &usize| {
        let mut out = net.joined[v].iter().copied().filter(|&w| outside[w]);
        let (next, None) = (out.next()?, out.next()) else {
            return None;
        };
        let mut column = mesh.walk(v, next).0;
        column.truncate(count + 2);
        (column.len() == count + 2).then_some(column)
    };
    starts.iter().filter_map(column).collect()
}

// The cut through a surface from the beginning of a column to its end, square to the surface there.
fn cut(
    source: &[V3],
    skin: &[[usize; 3]],
    column: &[V3],
    normal: V3,
    unit_: f64,
) -> Option<Vec<V3>> {
    let (p, q) = (column[0], *column.last()?);
    let across = unit(cross(sub(q, p), normal));
    let frame = Frame {
        unit: unit_,
        ..Frame::new(normal, across, dot(across, p))
    };
    let line = Line::new(&frame, source, skin, &[p, q]);
    let flat = |p: V3| [dot(frame.front, p) / unit_, dot(frame.up, p) / unit_];
    let way = line.way(line.nearest(flat(p))?.0, line.nearest(flat(q))?.0)?;
    let mut out: Vec<V3> = way.iter().map(|station| station.spot.of(source)).collect();
    if out.len() < 3 || long(&out, false) > LONG * long(column, false) {
        return None;
    }
    let last = out.len() - 1;
    (out[0], out[last]) = (p, q);
    Some(even(&out, PLACES))
}

// For every two places of a cut how far what is between them is from a straight edge, squared and
// summed.
fn bends(cut: &[V3]) -> Vec<Vec<f64>> {
    let off = |i: usize, j: usize| {
        let along = sub(cut[j], cut[i]);
        let long = dot(along, along).max(1e-300);
        let one = |p: &V3| {
            let p = sub(*p, cut[i]);
            let beside = sub(p, scale(along, dot(p, along) / long));
            dot(beside, beside)
        };
        cut[i..=j].iter().map(one).sum::<f64>()
    };
    (0..PLACES)
        .map(|i| {
            (0..PLACES)
                .map(|j| if j > i { off(i, j) } else { f64::MAX })
                .collect()
        })
        .collect()
}

// The shares of the way where the rows cost the least.
fn best(bends: &[Vec<f64>], wish: &[f64], weight: f64) -> Vec<f64> {
    let share = |k: usize| k as f64 / (PLACES - 1) as f64;
    let steps = wish.len() - 1;
    let mut cost = vec![f64::MAX; PLACES];
    cost[0] = 0.0;
    let mut from = Vec::new();
    for wish in &wish[1..] {
        let to = |j: usize| {
            let far = weight * (share(j) - wish).powi(2);
            let near = (0..j)
                .filter(|&i| cost[i] < f64::MAX && share(j) - share(i) >= NARROW / steps as f64);
            let all = near.map(|i| (cost[i] + bends[i][j] + far, i));
            all.min_by(|a, b| a.0.total_cmp(&b.0))
                .unwrap_or((f64::MAX, 0))
        };
        let next: Vec<(f64, usize)> = (0..PLACES).map(to).collect();
        cost = next.iter().map(|next| next.0).collect();
        from.push(next.into_iter().map(|next| next.1).collect::<Vec<usize>>());
    }
    let mut at = PLACES - 1;
    let mut out = vec![share(at)];
    for from in from.iter().rev() {
        at = from[at];
        out.push(share(at));
    }
    out.reverse();
    out
}

// Put `count` rows beside the lines, which are rows of points themselves, and leave the one after
// them in place. `size` is how long an edge is.
#[allow(clippy::too_many_arguments)]
pub(crate) fn place(
    mesh: &Mesh,
    net: &Net,
    co: &mut [V3],
    normals: &[V3],
    (source, skin): (&[V3], &[[usize; 3]]),
    lines: &[Vec<usize>],
    count: usize,
    (size, unit): (f64, f64),
) -> Placed {
    struct Column {
        cut: Vec<V3>,
        bends: Option<Vec<Vec<f64>>>,
        was: Vec<f64>,
        now: Vec<f64>,
    }
    let columns = columns(mesh, net, lines, count);
    let numbers: Vec<usize> = (0..columns.len()).collect();
    let before: &[V3] = co;
    let mut all = shared(&numbers, 4, |&k, out| {
        let column = &columns[k];
        let normal = column.iter().fold(ZERO, |sum, &v| add(sum, normals[v]));
        let places: Vec<V3> = column.iter().map(|&v| before[v]).collect();
        let was = shares(&places, false);
        let own = cut(source, skin, &places, normal, unit);
        let bends = own.as_ref().map(|cut| {
            let bends = bends(cut).into_iter();
            bends
                .map(|row| row.into_iter().map(|bend| bend / (size * size)).collect())
                .collect()
        });
        out.push(Column {
            cut: own.unwrap_or_else(|| even(&places, PLACES)),
            bends,
            now: was.clone(),
            was,
        });
    });
    // The columns that begin beside each other.
    let of: HashMap<usize, usize> = columns
        .iter()
        .enumerate()
        .map(|(k, column)| (column[0], k))
        .collect();
    let mut beside: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    for pair in lines.iter().flat_map(|line| line.windows(2)) {
        if let (Some(&a), Some(&b)) = (of.get(&pair[0]), of.get(&pair[1])) {
            beside.entry(a).or_default().push(b);
            beside.entry(b).or_default().push(a);
        }
    }
    for round in 0..ROUNDS {
        let wishes: Vec<Vec<f64>> = (0..all.len())
            .map(|k| {
                let near = beside.get(&k).into_iter().flatten();
                let known: Vec<usize> = near
                    .copied()
                    .filter(|&j| round > 0 && all[j].bends.is_some())
                    .collect();
                // One without a cut has nothing of its own to say.
                let own = std::iter::once(k).filter(|_| all[k].bends.is_some() || known.is_empty());
                let these: Vec<usize> = known.iter().copied().chain(own).collect();
                let mean = |i: usize| {
                    these.iter().map(|&j| all[j].now[i]).sum::<f64>() / these.len() as f64
                };
                let like = if all[k].bends.is_some() { LIKE } else { 1.0 };
                (0..count + 2)
                    .map(|i| like * mean(i) + (1.0 - like) * all[k].was[i])
                    .collect()
            })
            .collect();
        let weight = if round == 0 { WISH.0 } else { WISH.0 * WISH.1 };
        let found = shared(&numbers, 4, |&k, out| {
            out.push(
                all[k]
                    .bends
                    .as_ref()
                    .map_or(wishes[k].clone(), |bends| best(bends, &wishes[k], weight)),
            );
        });
        all.iter_mut()
            .zip(found)
            .for_each(|(column, now)| column.now = now);
    }
    for (points, column) in columns.iter().zip(&all) {
        let far = shares(&column.cut, false);
        (1..=count)
            .for_each(|i| co[points[i]] = place_at(&column.cut, number(&far, column.now[i])));
    }
    Placed {
        lost: all.iter().filter(|column| column.bends.is_none()).count(),
        columns,
    }
}
