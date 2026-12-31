/* BLOCK_HEADER_BEGIN =======================================================================
File    : lumps.rs
Updated : 2026-12-31

# Description
Parts that stick out and go to those of the source as they are, each as one.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, HashSet};

use modelique_mesh::pose::onto;
use modelique_mesh::vec3::*;
use modelique_mesh::working::Working;

use crate::cut;
use crate::dense::solve;
use crate::marked::Marked;
use crate::net::{Net, span};
use crate::parts::selected;
use crate::proud::Patch;
use crate::rules::Rules;

// How much of a part's own form is kept against how well its points meet.
const FORM: f64 = 0.15;
// A part that sticks out: units that its box is larger than the places around it, where the skin
// around it is looked at, and how far under the skin it reaches on the source.
const PART: (f64, [f64; 2], f64) = (0.03, [1.1, 1.7], 0.15);

// The points of each part, by the names of the parts.
pub(crate) type Lumps<'a> = BTreeMap<&'a str, Vec<usize>>;

// Where the parts go: put into `by`. Also what there is to say about it.
pub(crate) fn lumps<'a>(
    working: &Working,
    rules: &'a Rules,
    (mesh, source): (&Marked, &Marked),
    net: &Net,
    by: &mut [V3],
) -> (Lumps<'a>, Vec<String>) {
    let (mut out, mut said) = (Lumps::new(), Vec::new());
    for (name, places) in &rules.lumps {
        let lacking = |marked: &Marked| {
            places
                .iter()
                .find(|place| !marked.finds.has(place))
                .cloned()
        };
        if let Some((of, lacking)) = [mesh, source]
            .iter()
            .find_map(|of| Some((of, lacking(of)?)))
        {
            let on = of.body.name();
            said.push(format!("{name}: {lacking} is not marked on the {on}, so it is put on like the skin around it"));
            continue;
        }
        let (own, theirs) = (corners(mesh, places), corners(source, places));
        let sides = own.len();
        for (side, (own, theirs)) in own.iter().zip(&theirs).enumerate() {
            let mut these = part(
                working,
                mesh,
                net,
                name,
                own,
                (sides > 1).then_some(side == 1),
            );
            let to = straight(own, theirs);
            these
                .iter()
                .for_each(|&v| by[v] = sub(to(working.co[v]), working.co[v]));
            let off = own
                .iter()
                .zip(theirs)
                .map(|(&p, &q)| distance(to(p), q))
                .sum::<f64>()
                / own.len() as f64;
            if side == 0 {
                let (count, off) = (these.len(), off / mesh.form.frame.unit);
                said.push(format!("{name}: {count} points go as one part; its marked places end {off:.3} units off"));
            }
            let all: &mut Vec<usize> = out.entry(name).or_default();
            all.append(&mut these);
            all.sort_unstable();
        }
    }
    (out, said)
}

// Part of a surface between places around it: seen from outside, and only what is on their side.
fn patch(marked: &Marked, places: &[V3]) -> Patch {
    let frame = &marked.form.frame;
    let count = places.len();
    let middle = |all: &mut dyn Iterator<Item = V3>, count: usize| {
        scale(all.fold(ZERO, add), 1.0 / count as f64)
    };
    let center = middle(&mut places.iter().copied(), count);
    let whole = middle(
        &mut marked
            .form
            .skin
            .iter()
            .map(|corners| marked.form.co[corners[0]]),
        marked.form.skin.len(),
    );
    let turn = |k: usize| cross(sub(places[k], center), sub(places[(k + 1) % count], center));
    let out = unit((0..count).fold(ZERO, |sum, k| add(sum, turn(k))));
    let out = if dot(out, sub(center, whole)) < 0.0 {
        scale(out, -1.0)
    } else {
        out
    };
    let across = frame.across(out);
    let (low, high) = span(
        places
            .iter()
            .map(|&p| [dot(p, across[0]), dot(p, across[1]), dot(p, out)]),
    );
    let at = |k: usize| (low[k] + high[k]) / 2.0;
    let center = add(
        add(scale(across[0], at(0)), scale(across[1], at(1))),
        scale(out, at(2)),
    );
    let half = [0, 1].map(|k| (high[k] - low[k]) / 2.0 + PART.0 * frame.unit);
    Patch {
        center,
        across,
        out,
        half,
        around: PART.1,
    }
}

// The places around a part, on every side that has them all.
fn corners(marked: &Marked, names: &[String]) -> Vec<Vec<V3>> {
    let all: Option<Vec<Vec<V3>>> = names
        .iter()
        .map(|name| marked.finds.places(name, marked.form.co))
        .collect();
    let all = all.unwrap_or_default();
    let sides = all.iter().map(Vec::len).min().unwrap_or(0);
    (0..sides)
        .map(|side| all.iter().map(|places| places[side]).collect())
        .collect()
}

// The one straight change of a part that brings its places near to where they shall be: alike in
// form as far as they let it. It takes a place to its new one.
fn straight(from: &[V3], to: &[V3]) -> impl Fn(V3) -> V3 {
    let middle = |all: &[V3]| {
        scale(
            all.iter().fold(ZERO, |sum, &p| add(sum, p)),
            1.0 / all.len() as f64,
        )
    };
    let (a, b) = (middle(from), middle(to));
    let alike = onto(from, to, None);
    let whole: f64 = from.iter().map(|&p| dot(sub(p, a), sub(p, a))).sum();
    let keep = FORM * whole / 3.0;
    let mut left = vec![vec![0.0; 3]; 3];
    let mut right = [0, 1, 2].map(|k| scale(alike.turn.map(|row| row[k]), alike.size * keep));
    for (&p, &q) in from.iter().zip(to) {
        let (p, q) = (sub(p, a), sub(q, b));
        for i in 0..3 {
            (0..3).for_each(|j| left[i][j] += p[i] * p[j]);
            right[i] = add(right[i], scale(q, p[i]));
        }
    }
    (0..3).for_each(|k| left[k][k] += keep);
    let found = solve(left, right.to_vec());
    move |p| match &found {
        Some(ways) => {
            let p = sub(p, a);
            (0..3).fold(b, |sum, k| add(sum, scale(ways[k], p[k])))
        }
        None => alike.at(p),
    }
}

// The skin of the source that the mesh is put on: without the parts that go along as they are.
pub(crate) fn bare(rules: &Rules, source: &Marked) -> Vec<[usize; 3]> {
    let form = &source.form;
    let unit = form.frame.unit;
    let mut stays = vec![true; form.skin.len()];
    for places in rules
        .lumps
        .iter()
        .flat_map(|(_, names)| corners(source, names))
    {
        let patch = patch(source, &places);
        let Some(over) = patch.over(form.co, &form.skin, form.outward, 1e-3 * unit) else {
            continue;
        };
        for (stays, corners) in stays.iter_mut().zip(&form.skin) {
            let (off, high) = over(corners);
            *stays &= off >= 1.0 || high <= -PART.2 * unit;
        }
    }
    let kept = form
        .skin
        .iter()
        .zip(stays)
        .filter(|(_, stays)| *stays)
        .map(|(corners, _)| *corners);
    // Outside is where the triangles look, on the mesh as on the source.
    kept.map(|[a, b, c]| {
        if form.outward < 0.0 {
            [a, c, b]
        } else {
            [a, b, c]
        }
    })
    .collect()
}

// The points of a part that sticks out, without those that also are on the skin around it.
fn part(
    working: &Working,
    mesh: &Marked,
    net: &Net,
    name: &str,
    places: &[V3],
    side: Option<bool>,
) -> Vec<usize> {
    let form = &mesh.form;
    if let Some(mut these) = selected(working, net, name) {
        these.retain(|&v| side.is_none_or(|second| (form.frame.side(form.co[v]) < 0.0) == second));
        return these;
    }
    let of = |v: &usize| net.first[*v];
    let faces: Vec<Vec<usize>> = working
        .mesh
        .faces
        .iter()
        .map(|face| face.iter().map(of).collect())
        .collect();
    let patch = patch(mesh, places);
    let Some(over) = patch.over(form.co, &form.skin, form.outward, 1e-3 * form.frame.unit) else {
        return Vec::new();
    };
    let heights: Vec<(f64, f64)> = faces.iter().map(|face| over(face)).collect();
    let most = heights
        .iter()
        .filter(|(off, _)| *off < 1.0)
        .map(|(_, high)| *high)
        .fold(0.0, f64::max);
    // What stands out half as far as anything there is of the part, and what is beyond its box is
    // not.
    let sure = |&(off, high): &(f64, f64)| match off < 1.0 {
        true => (high > most / 2.0).then_some(true),
        false => (off > PART.1[0]).then_some(false),
    };
    let belongs = cut::part(
        form.co,
        &faces,
        form.outward,
        &heights.iter().map(sure).collect::<Vec<_>>(),
    );
    let points = |on: bool| -> HashSet<usize> {
        let these = faces
            .iter()
            .zip(&belongs)
            .filter(|(_, belongs)| **belongs == on);
        these.flat_map(|(face, _)| face.iter().copied()).collect()
    };
    let around = points(false);
    let mut out: Vec<usize> = points(true)
        .into_iter()
        .filter(|v| !around.contains(v))
        .collect();
    out.sort_unstable();
    out
}
