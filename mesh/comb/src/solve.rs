/* BLOCK_HEADER_BEGIN =======================================================================
File    : solve.rs
Updated : 2026-12-31

# Description
The places of all free points of an area.

# Notes and constraints
One system holds everything that the points shall come to: the flow of all lines, the thickness
of narrow bands, and the places the points are held on. The points go there without breaking
anything (`modelique_mesh_solve::aim`), and what was broken before comes apart on the way.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, BTreeSet};

use modelique_mesh::faces::{Faults, Parts, itself};
use modelique_mesh::matrix::{ALL, M3, part, scaled};
use modelique_mesh::mesh::Mesh;
use modelique_mesh::vec3::*;
use modelique_mesh_solve::aim::{Aim, OnRails, Rail, Reached, STAY, TURNS, Within};
use modelique_mesh_solve::card::Card;
use modelique_mesh_solve::limits::FIRM;
use modelique_mesh_solve::system::System;

use crate::area::Area;
use crate::curve::{THIRD, stiffness};
use crate::outline::{settled, thickness};

// Cells: shorter waves than this go from lines, outlines and thicknesses.
pub(crate) const WAVES: f64 = 8.0;
// Cells: how short waves in the form have to be to go.
const FORM: f64 = 4.0;
// How many rings around what is broken are laid anew at most.
const RINGS: usize = 4;
// How many steps the middle of a patch that is laid anew may be from what is around it. Further in, too little says
// how the form goes on, and it would get lost.
const DEEP: usize = 4;
// How many points such a patch may have for the square of how many are around it: as many as a flat one has at most.
// One with less around it bulges, and would be drawn together to where it hangs.
const FLAT: f64 = 1.0 / 8.0;

// What holds each free point: the place, and the directions in which it is held there.
type Holds = BTreeMap<usize, (V3, M3)>;

// What the free points are held on, and the outlines of openings.
fn held(
    area: &Area,
    co: &[V3],
    free: &[usize],
    hold: f64,
    system: &System,
) -> (Holds, Vec<Rail>, OnRails) {
    let working = area.working;
    let size = &area.size;
    let normal = working.mesh.normals(co);
    let mut hold_on: Holds = BTreeMap::new();
    for &v in free {
        let hit = area.reference.nearest(v, co[v], normal[v]);
        hold_on.insert(v, (hit.place, part(hit.normal, false)));
    }
    let mut rails: Vec<Rail> = Vec::new();
    let mut on = vec![None; system.points.len()];
    for chain in &area.flow.chains {
        let own: Vec<V3> = chain.points.iter().map(|&v| co[v]).collect();
        let line = if chain.opening {
            settled(&own, chain.closed)
        } else {
            own
        };
        let n = line.len();
        for (i, &v) in chain.points.iter().enumerate() {
            let Some(seat) = system.seat[v] else { continue };
            let (before, after) = if chain.closed {
                ((i + n - 1) % n, (i + 1) % n)
            } else {
                (i.saturating_sub(1), (i + 1).min(n - 1))
            };
            let along = if chain.opening {
                ZERO
            } else {
                unit(sub(line[after], line[before]))
            };
            hold_on.insert(v, (line[i], part(along, true)));
            if chain.opening && !seat.image {
                // A row stands for its image too.
                let both = if system.paired[seat.row] { 2.0 } else { 1.0 };
                on[seat.row] = Some((rails.len(), both * FIRM * hold / size[v].powi(2)));
            }
        }
        if chain.opening {
            rails.push(Rail {
                line,
                closed: chain.closed,
            });
        }
    }
    (hold_on, rails, on)
}

// The flow of an area.
fn flow(area: &Area, co: &[V3], free: &[usize]) -> Aim {
    let working = area.working;
    let (mesh, size, flow) = (&working.mesh, &area.size, &area.flow);
    let hold = stiffness(WAVES) / stiffness(FORM);
    let mut system = System::starting(working, co, free);
    let mut on_rail = vec![false; mesh.count];
    for chain in &flow.chains {
        for &v in &chain.points {
            on_rail[v] |= chain.opening && system.seat[v].is_some();
        }
    }

    let (hold_on, rails, on) = held(area, co, free, hold, &system);
    // The flow: every four points in a row change evenly.
    for run in &flow.lines {
        let n = run.items.len();
        let starts = if run.closed && n >= 4 {
            n
        } else {
            n.saturating_sub(3)
        };
        for i in 0..starts {
            let four = [0, 1, 2, 3].map(|k| run.items[(i + k) % n]);
            let cell = four.iter().map(|&v| size[v].powi(2)).sum::<f64>() / 4.0;
            system.relate(&four, &THIRD, &scaled(&ALL, stiffness(WAVES) / cell), ZERO);
        }
    }
    // The thickness of narrow bands.
    for (a, b, way) in thickness(flow, co, |v| system.seat[v].is_some()) {
        let weight = hold / ((size[a] + size[b]) / 2.0).powi(2);
        system.relate(&[a, b], &[-1.0, 1.0], &scaled(&ALL, weight), way);
    }
    // The form: each point stays on its place, or, where it is loose, with its neighbours.
    for (v, (place, directions)) in hold_on {
        let cell = size[v].powi(2);
        let weak = scaled(&ALL, (1.0 + hold * area.margin[v].powi(2)) / cell);
        let firm = scaled(&directions, hold / cell);
        if on_rail[v] || !area.reference.loose[v] {
            system.relate(&[v], &[1.0], &weak, co[v]);
            system.relate(&[v], &[1.0], &firm, place);
            continue;
        }
        let near = &mesh.neighbors[v];
        let points: Vec<usize> = [v].into_iter().chain(near.iter().copied()).collect();
        let share = 1.0 / near.len() as f64;
        let shares: Vec<f64> = [1.0]
            .into_iter()
            .chain(near.iter().map(|_| -share))
            .collect();
        let middle = scale(near.iter().fold(ZERO, |sum, &w| add(sum, co[w])), share);
        system.relate(
            &points,
            &shares,
            &scaled(&ALL, hold / cell),
            sub(co[v], middle),
        );
    }
    // Off its form a point is held so much firmer than in the flow.
    Aim::new(system, hold, rails, on)
}

// Where the free points of the area belong, with both halves of a mirrored mesh alike.
//
// Parts that are looped through each other do not come apart bit by bit: what frees one of them drives the other in
// deeper. So what is broken is first laid anew between the points around it, further around each time that does not
// help, and all go on from there. What does not come apart altogether so was made like that, and starts from where it
// is. What is broken then is laid anew the same way.
//
// Where the card is ready, it finds the way. What comes back tells why it did not, if it did not once.
pub(crate) fn tidy(area: &Area, free: &[usize], card: &Card) -> Result<Reached, String> {
    let opened = &area.working.co;
    let (mut start, mut there, mut rings) = (opened.clone(), Broken::new(area, opened)?, 0);
    while there.count != [0; 3] && rings < RINGS {
        let next = laid(area, &start, free, &there.points, rings)?;
        let now = Broken::new(area, &next)?;
        if now.less(&there) {
            (start, there, rings) = (next, now, 0);
        } else {
            rings += 1;
        }
    }
    let mut best = once(
        area,
        if there.count[0] == 0 { &start } else { opened },
        free,
        card,
    )?;
    let mut trouble = best.trouble.clone();
    let mut left = Broken::new(area, &best.co)?;
    let mut rings = 0;
    while left.count != [0; 3] && !best.short && rings < RINGS {
        let start = laid(area, &best.co, free, &left.points, rings)?;
        rings += 1;
        // Where that is no better to begin with, it is not in the end either.
        if !Broken::new(area, &start)?.less(&left) {
            continue;
        }
        let next = once(area, &start, free, card)?;
        trouble = trouble.or_else(|| next.trouble.clone());
        let now = Broken::new(area, &next.co)?;
        if now.less(&left) {
            (best, left, rings) = (next, now, 0);
        }
    }
    best.trouble = trouble;
    Ok(best)
}

// What is broken in an area.
struct Broken {
    // How many edges run through a face of their own piece, faces are turned over and quads folded: the first counts
    // most.
    count: [usize; 3],
    // How many times edges run through faces, those of other pieces too.
    through: usize,
    // The points of all that is counted.
    points: Vec<bool>,
}

impl Broken {
    fn new(area: &Area, co: &[V3]) -> Result<Broken, String> {
        let mesh = &area.working.mesh;
        let faults = Faults::new(mesh, co, &area.moving);
        let parts = Parts::new(mesh, &area.moving);
        let through = parts.through(co)?;
        let mut points = parts.around(&itself(mesh, &through));
        faults.over.iter().flatten().for_each(|&v| points[v] = true);
        faults
            .folded
            .iter()
            .flat_map(|fold| fold.quad)
            .for_each(|v| points[v] = true);
        let count = [faults.crossed.len(), faults.over.len(), faults.folded.len()];
        Ok(Broken {
            count,
            through: through.len(),
            points,
        })
    }

    // Whether less is broken than in another, and pieces do not run through each other more for it.
    fn less(&self, than: &Broken) -> bool {
        self.count < than.count && self.through <= than.through
    }
}

// Those of the points that lie in patches with enough around them to lay them anew between.
fn patches(mesh: &Mesh, points: &[bool]) -> Vec<bool> {
    let mut near: Vec<bool> = points.iter().map(|inside| !inside).collect();
    for _ in 0..DEEP {
        near = (0..mesh.count)
            .map(|v| near[v] || mesh.neighbors[v].iter().any(|&w| near[w]))
            .collect();
    }
    let mut kept = vec![false; mesh.count];
    let mut seen = vec![false; mesh.count];
    for first in (0..mesh.count).filter(|&v| points[v]) {
        if seen[first] {
            continue;
        }
        seen[first] = true;
        let (mut patch, mut around, mut at) = (vec![first], BTreeSet::new(), 0);
        while let Some(&v) = patch.get(at) {
            at += 1;
            for &w in &mesh.neighbors[v] {
                if !points[w] {
                    around.insert(w);
                } else if !seen[w] {
                    seen[w] = true;
                    patch.push(w);
                }
            }
        }
        let most = FLAT * (around.len() as f64).powi(2);
        if patch.len() as f64 <= most && patch.iter().all(|&v| near[v]) {
            patch.iter().for_each(|&v| kept[v] = true);
        }
    }
    kept
}

// The places with the free ones of `these` points, and so many rings around them, spread evenly between the others.
fn laid(
    area: &Area,
    co: &[V3],
    free: &[usize],
    these: &[bool],
    rings: usize,
) -> Result<Vec<V3>, String> {
    let (working, mesh) = (area.working, &area.working.mesh);
    let these = (0..rings).fold(these.to_vec(), |these, _| mesh.spread(&these));
    let mut inside = vec![false; mesh.count];
    free.iter().for_each(|&v| inside[v] = these[v]);
    let inside = patches(mesh, &inside);
    let points: Vec<usize> = free.iter().copied().filter(|&v| inside[v]).collect();
    let mut system = System::starting(working, co, &points);
    for &v in &points {
        // An edge between two of them counts once, as any other.
        let once = |&&w: &&usize| system.seat[w].is_none() || v < w;
        let beside: Vec<usize> = mesh.neighbors[v].iter().filter(once).copied().collect();
        for w in beside {
            system.relate(&[v, w], &[1.0, -1.0], &ALL, ZERO);
        }
    }
    let order = system.order();
    let ways = system
        .factored(&vec![STAY; system.points.len()], &system.open, &order)?
        .solve(&system.right);
    Ok(working.mirrored(system.places(&ways)))
}

// Where the free points come to from the places `opened`.
fn once(area: &Area, opened: &[V3], free: &[usize], card: &Card) -> Result<Reached, String> {
    let (working, size, moving) = (area.working, &area.size, &area.moving);
    let within = Within {
        working,
        size,
        moving,
        opened,
        shapes: true,
        turns: TURNS,
        card,
    };
    within.reach(&flow(area, opened, free))
}
