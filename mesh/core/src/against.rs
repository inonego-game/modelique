/* BLOCK_HEADER_BEGIN =======================================================================
File    : against.rs
Updated : 2026-12-31

# Description
What `mesh check --against source` finds: where the source is not covered by the mesh, and where the
mesh is off the source.

# Notes and constraints
None of it is a fault by itself, as parts of a source may be left out on purpose, so it is only told.
Sizes are counted in cells, the mean length of the edges around a place.
========================================================================= BLOCK_HEADER_END */

use std::collections::HashMap;

use serde_json::{Value, json};

use crate::boxes::{Boxes, span};
use crate::marks::{Color, Marks};
use crate::mesh::face_area;
use crate::shared;
use crate::surface::{BEYOND, Joined, Spot, Surface, areas, samples};
use crate::vec3::*;
use crate::working::{Body, Working};

const BARE: Color = [230, 60, 40];
const OFF: Color = [0, 120, 110];

// ----------------------------------------------------------------------
/// What the colours of these marks mean.
// ----------------------------------------------------------------------
pub(crate) const LEGEND: &str =
    "red dots: source covered by no face | teal on the mesh: off the source";

// Cells: how near a face has to be to cover a place of the source.
const COVERED: f64 = 0.5;
// Cells: how far from the source a place of the mesh is told.
const AWAY: f64 = 0.1;
// How many places are looked at in the room of one cell there, how many at most, and how many where
// there is no cell yet.
const DENSE: f64 = 16.0;
const MOST: usize = 200_000;
const FEW: usize = 4_000;
// Places up to this many times as far from each other as they lie are of one area.
const LINKED: f64 = 2.0;

// A place of the source that no face covers: how much of the area of the source it stands for, and
// how far apart the places lie there.
#[derive(Clone, Copy)]
struct Bare {
    at: V3,
    normal: V3,
    area: f64,
    apart: f64,
}

// A place of the mesh that is off the source, `far` cells, in the middle of the face or edge with
// the corners `of`.
#[derive(Clone)]
struct Off {
    at: V3,
    far: f64,
    of: Vec<usize>,
}

// ----------------------------------------------------------------------
/// Areas of the source that are not covered, the widest first, and areas
/// of the mesh that are off it, the furthest first.
// ----------------------------------------------------------------------
pub(crate) struct Against {
    bare: Vec<Vec<Bare>>,
    off: Vec<Vec<Off>>,
    // The area of the source, and how many cells a place of it stands for where there are any.
    area: f64,
    cells: Option<f64>,
}

impl Against {
    // ----------------------------------------------------------------------
    /// With `these` only what is at those points of the mesh, or nearer to
    /// them than to others.
    // ----------------------------------------------------------------------
    pub(crate) fn new(working: &Working, these: Option<&[bool]>) -> Result<Against, String> {
        let co = working.points_of(Body::Source)?;
        let triangles = working.triangles_of(Body::Source);
        let sizes = working.mesh.cell_size(&working.co);
        let own = working.triangles_of(Body::Mesh);
        let most = sizes.iter().copied().fold(0.0, f64::max);
        let empty = own.is_empty();
        let mesh = Surface::new(&working.co, own.iter().copied(), most);
        let joined = Joined::new(&working.co, own, median(&sizes));

        let area: Vec<f64> = areas(co, &triangles)
            .iter()
            .map(|twice| twice / 2.0)
            .collect();
        // The places lie as close as the cells there are small, so that no missing face falls between them.
        let own_cells = |k: &usize, out: &mut Vec<f64>| {
            let sum = triangles[*k].iter().fold(ZERO, |sum, &v| add(sum, co[v]));
            let hit = mesh.hit(scale(sum, 1.0 / 3.0), ZERO);
            let cell = cell_at(&sizes, &hit.spot.corners);
            out.push(area[*k] / (cell * cell));
        };
        let shares = match empty {
            true => area.clone(),
            false => shared(&(0..triangles.len()).collect::<Vec<_>>(), 500, own_cells),
        };
        let whole: f64 = shares.iter().sum();
        let count = match empty {
            true => FEW,
            false => ((DENSE * whole).ceil() as usize).clamp(FEW, MOST),
        };

        let places = spread(&triangles, &shares, &area, count);
        let look = |(spot, area): &(Spot, f64), out: &mut Vec<Bare>| {
            let (at, normal) = (spot.of(co), spot.normal(co));
            let of =
                |corners: [usize; 3]| these.is_none_or(|these| corners.iter().any(|&v| these[v]));
            let covered = mesh.alike(at, normal).is_some_and(|hit| {
                let cell = cell_at(&sizes, &hit.spot.corners);
                hit.distance <= COVERED * cell && joined.past(at, &hit) <= BEYOND * cell
            });
            if !covered && (empty || of(mesh.hit(at, normal).spot.corners)) {
                let apart = LINKED * area.sqrt();
                out.push(Bare {
                    at,
                    normal,
                    area: *area,
                    apart,
                });
            }
        };
        let bare: Vec<Bare> = shared(&places, 500, look);

        // Two places are near where the boxes halfway to the next ones touch.
        let around = |bare: &Bare| {
            let half = bare.apart / 2.0;
            (bare.at.map(|x| x - half), bare.at.map(|x| x + half))
        };
        let boxes = Boxes::new(bare.iter().map(around));
        let near = |k: usize| {
            let own = &bare[k];
            let one = |&other: &usize| {
                let other = &bare[other];
                // The two sides of a thin part are not one.
                distance(own.at, other.at) <= (own.apart + other.apart) / 2.0
                    && dot(own.normal, other.normal) > 0.0
            };
            boxes.beside(around(own)).into_iter().filter(one).collect()
        };
        let mut bare = clusters(&bare, near);
        bare.sort_by(|a, b| area_of(b).total_cmp(&area_of(a)));

        let off = off_the_source(working, co, &triangles, &sizes, these);
        Ok(Against {
            bare,
            off,
            area: area.iter().sum(),
            cells: (!empty).then_some(whole / count as f64),
        })
    }

    // ----------------------------------------------------------------------
    /// What was found in words, with no more than so many areas of each
    /// kind.
    // ----------------------------------------------------------------------
    pub(crate) fn said(&self, working: &Working, top: usize) -> Vec<String> {
        let shown = |at: V3, size: f64| {
            let shown = decimals(size);
            at.map(|x| format!("{x:.shown$}")).join(", ")
        };
        let count = |all: usize| match all {
            1 => "1 area".to_string(),
            _ => format!("{all} areas"),
        };

        let mut said = vec![format!(
            "source that no face covers: {:.1}% of it, in {}",
            self.bare_percent(),
            count(self.bare.len())
        )];
        for (k, part) in self.bare.iter().take(top).enumerate() {
            let places: Vec<V3> = part.iter().map(|bare| bare.at).collect();
            let (low, high) = span(&(0..places.len()).collect::<Vec<_>>(), &places, 0.0);
            let cells = self.cells.map_or(String::new(), |cells| {
                format!(", the room of {:.1} faces", cells * part.len() as f64)
            });
            let at = shown(amid(part), distance(low, high));
            said.push(format!(
                "  bare {}: {:.2}%{cells}, at {at}",
                k + 1,
                100.0 * area_of(part) / self.area
            ));
        }

        said.push(format!(
            "mesh off the source by more than {AWAY} cells: in {}",
            count(self.off.len())
        ));
        for (k, part) in self.off.iter().take(top).enumerate() {
            let Off { far, of, .. } = &part[0];
            let of = working.names(of).join("-");
            said.push(format!("  off {}: {far:.2} cells at {of}", k + 1));
        }
        said
    }

    fn bare_percent(&self) -> f64 {
        let whole = self.bare.iter().fold(0.0, |sum, part| sum + area_of(part));
        100.0 * whole / self.area
    }

    // ------------------------------------------------------------
    /// What was found, for programs.
    // ------------------------------------------------------------
    pub(crate) fn value(&self, working: &Working, top: usize) -> Value {
        let bare: Vec<Value> = self
            .bare
            .iter()
            .take(top)
            .map(|part| json!({"percent": 100.0 * area_of(part) / self.area, "at": amid(part)}))
            .collect();
        let off: Vec<Value> = self
            .off
            .iter()
            .take(top)
            .map(|part| json!({"cells": part[0].far, "points": working.names(&part[0].of)}))
            .collect();
        json!({
            "bare_percent": self.bare_percent(), "bare_areas": self.bare.len(), "bare": bare,
            "off_areas": self.off.len(), "off": off,
        })
    }

    // ----------------------------------------------------------------------
    /// What to paint: all of it, and the first areas with the names they are
    /// told by.
    // ----------------------------------------------------------------------
    pub(crate) fn marks(&self, top: usize) -> Marks {
        let mut marks = Marks::default();
        for (k, part) in self.bare.iter().enumerate() {
            marks.specks.extend(part.iter().map(|bare| (bare.at, BARE)));
            if k < top {
                marks
                    .places
                    .push((amid(part), format!("bare {}", k + 1), BARE));
            }
        }
        for (k, part) in self.off.iter().enumerate() {
            for Off { at, of, .. } in part {
                match of[..] {
                    [a, b] => marks.edges.push((a, b, OFF)),
                    _ => marks.specks.push((*at, OFF)),
                }
            }
            if k < top {
                marks
                    .places
                    .push((part[0].at, format!("off {}", k + 1), OFF));
            }
        }
        marks
    }
}

// The areas of the mesh that are off the source, by the middles of its faces and edges.
fn off_the_source(
    working: &Working,
    co: &[V3],
    triangles: &[[usize; 3]],
    sizes: &[f64],
    these: Option<&[bool]>,
) -> Vec<Vec<Off>> {
    let most = sizes.iter().copied().fold(0.0, f64::max);
    let source = Surface::new(co, triangles.iter().copied(), most);
    let normals = working.mesh.normals(&working.co);
    let faces = working
        .mesh
        .faces
        .iter()
        .map(|face| (face.clone(), face_area(&working.co, face)));
    let edges = working
        .mesh
        .edges
        .iter()
        .map(|&(a, b)| (vec![a, b], add(normals[a], normals[b])));
    let middles: Vec<(Vec<usize>, V3)> = faces.chain(edges).collect();

    let look = |(of, normal): &(Vec<usize>, V3), out: &mut Vec<Off>| {
        if these.is_some_and(|these| !of.iter().any(|&v| these[v])) {
            return;
        }
        let sum = of.iter().fold(ZERO, |sum, &v| add(sum, working.co[v]));
        let at = scale(sum, 1.0 / of.len() as f64);
        let far = source.hit(at, unit(*normal)).distance / cell_at(sizes, of);
        if far > AWAY {
            out.push(Off {
                at,
                far,
                of: of.clone(),
            });
        }
    };
    let off: Vec<Off> = shared(&middles, 500, look);

    let mut at: HashMap<usize, Vec<usize>> = HashMap::new();
    for (k, off) in off.iter().enumerate() {
        off.of
            .iter()
            .for_each(|&v| at.entry(v).or_default().push(k));
    }
    let mut off = clusters(&off, |k| {
        off[k].of.iter().flat_map(|v| &at[v]).copied().collect()
    });
    off.iter_mut()
        .for_each(|part| part.sort_by(|a, b| b.far.total_cmp(&a.far)));
    off.sort_by(|a, b| b[0].far.total_cmp(&a[0].far));
    off
}

// The things in groups, each of which holds all that are near to one of its own.
fn clusters<T: Clone>(all: &[T], near: impl Fn(usize) -> Vec<usize>) -> Vec<Vec<T>> {
    let (mut seen, mut out) = (vec![false; all.len()], Vec::new());
    for first in 0..all.len() {
        if std::mem::replace(&mut seen[first], true) {
            continue;
        }
        let (mut group, mut next) = (vec![first], 0);
        while next < group.len() {
            for k in near(group[next]) {
                if !std::mem::replace(&mut seen[k], true) {
                    group.push(k);
                }
            }
            next += 1;
        }
        out.push(group.into_iter().map(|k| all[k].clone()).collect());
    }
    out
}

// The mean size of the cells at some points.
fn cell_at(sizes: &[f64], corners: &[usize]) -> f64 {
    let sum: f64 = corners
        .iter()
        .map(|&v| sizes.get(v).copied().unwrap_or(1.0))
        .sum();
    sum / corners.len() as f64
}

// Places on triangles by their shares, each with how much of the area it stands for.
fn spread(
    triangles: &[[usize; 3]],
    shares: &[f64],
    area: &[f64],
    count: usize,
) -> Vec<(Spot, f64)> {
    let worth = area.iter().zip(shares).map(|(area, share)| area / share);
    let of: HashMap<[usize; 3], f64> = triangles.iter().copied().zip(worth).collect();
    let each = shares.iter().sum::<f64>() / count as f64;
    samples(triangles, shares, count)
        .into_iter()
        .map(|spot| (spot, each * of[&spot.corners]))
        .collect()
}

fn area_of(part: &[Bare]) -> f64 {
    part.iter().map(|bare| bare.area).sum()
}

// The place of an area that is the nearest to its middle.
fn amid(part: &[Bare]) -> V3 {
    let sum = part.iter().fold(ZERO, |sum, bare| add(sum, bare.at));
    let middle = scale(sum, 1.0 / part.len() as f64);
    let off = |bare: &&Bare| distance(bare.at, middle);
    part.iter()
        .min_by(|a, b| off(a).total_cmp(&off(b)))
        .map_or(middle, |bare| bare.at)
}
