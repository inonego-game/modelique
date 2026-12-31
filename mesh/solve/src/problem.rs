/* BLOCK_HEADER_BEGIN =======================================================================
File    : problem.rs
Updated : 2026-12-31

# Description
Writes the aim and its limits out for the graphics card.

# Notes and constraints
The card takes faces of up to four corners with up to four faces beside them.
========================================================================= BLOCK_HEADER_END */

use modelique_mesh::faces::{Among, Parts};
use modelique_mesh::mesh::steps;
use modelique_mesh::vec3::*;

use crate::aim::{Aim, Within};
use crate::card::{self, NONE, Problem};
use crate::limits::{LESS, Tangle, corner_arc, fold_arc, reaches};

// How many corners a face can have for the card, and how many faces beside it.
const MOST: usize = 4;
// Cells: parts nearer than this are kept from each other. A point goes half of it at most in a
// round, as nothing joins on the way.
const NEAR: f64 = 0.6;

fn small(v: V3) -> [f32; 3] {
    v.map(|part| part as f32)
}

fn with(v: V3, last: f32) -> [f32; 4] {
    let [x, y, z] = small(v);
    [x, y, z, last]
}

// All that `within` keeps on the way `to` the aim, or nothing where the mesh has faces that the
// card has no room for. `most` is how far each face among others may turn.
pub(crate) fn written(
    within: &Within,
    to: &Aim,
    parts: &Parts,
    (among, most): (&[Among], &[f64]),
    tangle: &Tangle,
) -> Option<Problem> {
    let Within {
        working,
        size,
        moving,
        opened,
        shapes,
        ..
    } = *within;
    let (mesh, system) = (&working.mesh, &to.system);
    let fits = |f: usize| mesh.faces[f].len() <= MOST;
    if !(0..mesh.faces.len()).all(fits) || among.iter().any(|among| among.beside.len() > MOST) {
        return None;
    }
    // The card has only small numbers, which are the more exact the nearer they are to nothing.
    let middle = scale(
        system.from.iter().fold(ZERO, |sum, &c| add(sum, c)),
        1.0 / mesh.count as f64,
    );
    let rows = system.points.len();

    // A point and its image go as far as each other.
    let mut reach = reaches(parts, opened, size, NEAR);
    let mut twin = vec![NONE; rows];
    for (v, seat) in system.seat.iter().enumerate() {
        if let Some(seat) = seat.filter(|seat| seat.image) {
            let own = system.points[seat.row];
            twin[seat.row] = v as u32;
            let least = reach[v].min(reach[own]);
            (reach[v], reach[own]) = (least, least);
        }
    }
    let seat = |v: usize| card::Seat {
        row: system.seat[v].map_or(-1, |seat| seat.row as i32),
        reach: reach[v] as f32,
        turn: small(system.seat[v].map_or([1.0; 3], |seat| seat.turn)),
        own: tangle.own[v] as u32,
        others: tangle.others[v] as u32,
        piece: mesh.piece[v] as u32,
    };
    let mut out = Problem {
        hold: to.hold as f32,
        from: (0..mesh.count)
            .map(|v| with(sub(system.from[v], middle), size[v] as f32))
            .collect(),
        seat: (0..mesh.count).map(seat).collect(),
        ..Default::default()
    };

    // Which corners each row is. Only quads with a point that moves push on them; the others are
    // there to be met.
    let mut uses: Vec<Vec<u32>> = vec![Vec::new(); rows];
    for (f, corners) in mesh.faces.iter().enumerate() {
        let mut face = card::Face {
            points: [NONE; 4],
            arc: [0.0; 4],
            cell: [1.0; 4],
            fold: [0.0; 4],
        };
        for (i, &v) in corners.iter().enumerate() {
            face.points[i] = v as u32;
            if let Some(seat) = system.seat[v] {
                uses[seat.row].push(((f * MOST + i) as u32) << 1 | seat.image as u32);
            }
        }
        if let &[p, q, r, s] = corners.as_slice() {
            let quad = [p, q, r, s];
            face.cell = quad.map(|v| size[v] as f32);
            if shapes && quad.iter().any(|&v| moving[v]) {
                let corner = |i: usize| [0, 1, 3].map(|k| quad[(i + k) % 4]);
                face.arc =
                    [0, 1, 2, 3].map(|i| corner_arc(opened, corner(i), size[quad[i]]) as f32);
                if !tangle.holds(&quad) {
                    let cell = quad.iter().map(|&v| size[v]).fold(f64::MAX, f64::min);
                    face.fold = [fold_arc(opened, quad, cell) as f32, cell as f32, 0.0, 0.0];
                }
            }
        }
        out.face.push(face);
    }

    // Which limits turn each face.
    let mut turned: Vec<Vec<u32>> = vec![Vec::new(); mesh.faces.len()];
    for (k, (among, &most)) in among.iter().zip(most).enumerate() {
        let cell = mesh.faces[among.face]
            .iter()
            .map(|&v| size[v])
            .fold(f64::MAX, f64::min);
        let allowed = most - LESS;
        let mut beside = [0; MOST];
        turned[among.face].push(2 * k as u32);
        for (i, &f) in among.beside.iter().enumerate() {
            beside[i] = f as u32;
            turned[f].push(2 * k as u32 + 1);
        }
        out.among.push(card::Among {
            face: among.face as u32,
            count: among.beside.len() as u32,
            cell: cell as f32,
            allowed: allowed.to_radians() as f32,
            beside,
            held: (among.away(mesh, opened) > allowed) as u32,
            free: [0; 3],
        });
    }

    for i in 0..rows {
        let blocks = out.blocks.len() as u32 / 3;
        for (j, block) in &system.blocks[i] {
            // The first line of a block has its column, as it is.
            let column = f32::from_bits(*j as u32);
            out.blocks
                .extend([0, 1, 2].map(|k| with(block[k], if k == 0 { column } else { 0.0 })));
        }
        let first = out.uses.len() as u32;
        out.uses.extend(&uses[i]);
        let (mut line, mut hold) = ([NONE, NONE], 0.0);
        if let Some((rail, weight)) = to.on[i] {
            hold = weight as f32;
            line[0] = out.line.len() as u32 / 2;
            for (a, b) in steps(&to.rails[rail].line, to.rails[rail].closed) {
                out.line
                    .extend([with(sub(a, middle), 0.0), with(sub(b, a), 0.0)]);
            }
            line[1] = out.line.len() as u32 / 2;
        }
        // A row goes everywhere or stays in the mirror plane, across one axis.
        let shut = [0, 1, 2].map(|k| 1.0 - system.open[i][k][k]);
        out.row.push(card::Row {
            point: system.points[i] as u32,
            twin: twin[i],
            blocks: [blocks, out.blocks.len() as u32 / 3],
            uses: [first, out.uses.len() as u32],
            line,
            right: with(system.right[i], hold),
            shut: with(shut, shut.iter().sum::<f64>() as f32),
        });
    }
    out.turned = out.uses.len();
    let mut at = out.turned + turned.len() + 1;
    for uses in &turned {
        out.uses.push(at as u32);
        at += uses.len();
    }
    out.uses.push(at as u32);
    out.uses.extend(turned.iter().flatten());

    // What is near each other stands beside each other, so that many can be passed over at once.
    let mut faces: Vec<usize> = parts.faces.clone();
    let along = Along::new(parts, opened);
    faces.sort_by_cached_key(|&f| along.place(&mesh.faces[f]));
    let quads = faces
        .iter()
        .map(|&f| &mesh.faces[f])
        .filter(|face| face.len() == 4);
    let mut diagonals: Vec<_> = quads
        .flat_map(|face| [(face[0], face[2]), (face[1], face[3])])
        .collect();
    let mut edges = parts.edges.clone();
    for edges in [&mut edges, &mut diagonals] {
        edges.sort_by_cached_key(|&(a, b)| along.place(&[a, b]));
    }
    out.can_meet.extend(faces.iter().map(|&f| f as u32));
    out.can_meet.extend(
        edges
            .iter()
            .chain(&diagonals)
            .flat_map(|&(a, b)| [a as u32, b as u32]),
    );
    (out.met_faces, out.edges) = (faces.len(), edges.len());
    Some(out)
}

// One way through all of space that stays near where it is for as long as it can (Morton order).
struct Along<'a> {
    co: &'a [V3],
    low: V3,
    // How many of its steps a length is.
    by: f64,
}

impl<'a> Along<'a> {
    // Bits of each axis.
    const FINE: usize = 10;

    fn new(parts: &Parts, co: &'a [V3]) -> Along<'a> {
        let least = |low: V3, &v: &usize| [0, 1, 2].map(|k| low[k].min(co[v][k]));
        let most = |high: V3, &v: &usize| [0, 1, 2].map(|k| high[k].max(co[v][k]));
        let low = parts.points.iter().fold([f64::MAX; 3], least);
        let size = sub(parts.points.iter().fold([f64::MIN; 3], most), low);
        Along {
            co,
            low,
            by: ((1 << Self::FINE) - 1) as f64 / size.into_iter().fold(1e-12, f64::max),
        }
    }

    // How far along it the middle of these points is.
    fn place(&self, points: &[usize]) -> u32 {
        let middle = scale(
            points.iter().fold(ZERO, |sum, &v| add(sum, self.co[v])),
            1.0 / points.len() as f64,
        );
        let at = sub(middle, self.low).map(|part| (part * self.by) as u32);
        (0..3 * Self::FINE).fold(0, |place, bit| {
            place | (at[bit % 3] >> (bit / 3) & 1) << bit
        })
    }
}
