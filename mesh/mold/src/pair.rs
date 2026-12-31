/* BLOCK_HEADER_BEGIN =======================================================================
File    : pair.rs
Updated : 2026-12-31

# Description
Which place of one model is the same as which of another: points by their names, lines by how far
along them.
========================================================================= BLOCK_HEADER_END */

use modelique_mesh::length::{along, long, number, place_at, shares};
use modelique_mesh::surface::Spot;
use modelique_mesh::vec3::*;

use crate::marked::Marked;
use crate::rim::Ring;
use crate::rules::{Course, Rule, Rules};

// A place on the mesh, and where it shall be.
#[derive(Clone, Copy)]
pub(crate) struct Pin {
    pub(crate) spot: Spot,
    pub(crate) to: V3,
    pub(crate) weight: f64,
}

// What the two models have in common.
#[derive(Default)]
pub(crate) struct Pairs {
    pub(crate) points: Vec<Pin>,
    pub(crate) lines: Vec<Pin>,
    // The points of the mesh that are on lines.
    pub(crate) on_lines: Vec<usize>,
    // The rows of points along the edges of openings.
    pub(crate) edges: Vec<Vec<usize>>,
    // The openings that only the mesh has: the points along the edge, each with the one beside it
    // on the skin.
    pub(crate) lone: Vec<(String, Vec<(usize, usize)>)>,
    // Openings that only the mesh has, without a row of edges around them.
    pub(crate) rowless: Vec<String>,
    // Names that only one of the two has.
    pub(crate) alone: Vec<String>,
    // Points that are in an opening on only one of the two, by their names.
    pub(crate) swallowed: Vec<String>,
}

// Whether a point is at the same place on every model. The ends of rims and the corners of parts
// are not pulled at one by one. What lies as high as something else, or where the model ends as one
// sees it, only measures it.
fn same_place(rules: &Rules, name: &str) -> bool {
    let measures = |rule: &Rule| matches!(rule, Rule::Cross(..) | Rule::Outline(..));
    let mut parts = rules
        .lumps
        .iter()
        .flat_map(|lump| &lump.1)
        .chain(rules.rims.iter().flat_map(|rim| &rim.ends));
    !parts.any(|part| part == name)
        && !rules
            .points
            .iter()
            .any(|point| point.name == name && measures(&point.rule))
}

// Whether a place that is beside an opening on one model is in it on the other: then it is not the
// same place.
fn swallowed(mesh: &Marked, source: &Marked, spot: &Spot, other: &Spot) -> bool {
    mesh.finds.rings.iter().any(|(name, rings)| {
        let holds = |rings: &[Ring], marked: &Marked, spot: &Spot| {
            rings
                .iter()
                .any(|ring| ring.holds(marked.form.co, marked.at(spot)))
        };
        let others = source.finds.ring(name);
        others.is_some_and(|others| holds(rings, mesh, spot) != holds(others, source, other))
    })
}

// The places of the points that both models have. The names of those that are in an opening on only
// one of them are put to `lost`.
pub(crate) fn shared_points(
    rules: &Rules,
    mesh: &Marked,
    source: &Marked,
    lost: &mut Vec<String>,
) -> Vec<Pin> {
    let mut out = Vec::new();
    for (name, spots) in mesh
        .finds
        .points
        .iter()
        .filter(|(name, _)| same_place(rules, name))
    {
        let Some(others) = source.finds.point(name) else {
            continue;
        };
        // One that is in the middle here and on both sides there says nothing sure.
        if spots.len() == others.len() {
            if spots
                .iter()
                .zip(others)
                .any(|(spot, other)| swallowed(mesh, source, spot, other))
            {
                lost.push(name.clone());
                continue;
            }
            let one = |(spot, other): (&Spot, &Spot)| Pin {
                spot: *spot,
                to: source.at(other),
                weight: 1.0,
            };
            out.extend(spots.iter().zip(others).map(one));
        }
    }
    out
}

// A closed line with how far along it each place is.
struct Loop<'a> {
    points: &'a [V3],
    far: Vec<f64>,
}

impl Loop<'_> {
    fn new(points: &[V3]) -> Loop<'_> {
        Loop {
            points,
            far: along(points, true),
        }
    }

    fn long(&self) -> f64 {
        self.far[self.points.len()]
    }

    // How far along the nearest place to another is.
    fn near(&self, p: V3) -> f64 {
        let count = self.points.len();
        let part = |k: usize| {
            let (a, b) = (self.points[k], self.points[(k + 1) % count]);
            let share = share_to(p, a, b);
            (
                distance(p, add(a, scale(sub(b, a), share))),
                self.far[k] + share * (self.far[k + 1] - self.far[k]),
            )
        };
        (0..count)
            .map(part)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map_or(0.0, |found| found.1)
    }

    // The number of the place that is so far along, with the share of the way to the next one.
    fn number(&self, far: f64) -> (usize, f64) {
        number(&self.far, far.rem_euclid(self.long()))
    }
}

// For each place of a closed line of the mesh the number of the place of the source that is the
// same: each half between the inner end of the opening and its outer one is as far through as the
// other.
fn around(row: &[V3], ring: &Ring, co: &[V3], other: &Ring, other_co: &[V3]) -> Vec<(usize, f64)> {
    let (own, theirs) = (Loop::new(row), Loop::new(&other.points));
    let ends = |of: &Loop, ring: &Ring, co: &[V3]| [1, 0].map(|end| of.near(ring.ends[end].of(co)));
    let nearest = |far: f64| {
        let off = |k: &usize| {
            let off = (own.far[*k] - far).abs();
            off.min(own.long() - off)
        };
        (0..row.len())
            .min_by(|a, b| off(a).total_cmp(&off(b)))
            .unwrap_or(0)
    };
    // At the ends of the mesh there are points, so the halves begin at these.
    let [a, b] = ends(&own, ring, co).map(|far| own.far[nearest(far)]);
    let [c, d] = ends(&theirs, other, other_co);
    let (half, their_half) = (
        (b - a).rem_euclid(own.long()),
        (d - c).rem_euclid(theirs.long()),
    );
    let one = |k: usize| {
        let far = (own.far[k] - a).rem_euclid(own.long());
        let far = match far <= half {
            true => c + their_half * far / half.max(1e-300),
            false => {
                d + (theirs.long() - their_half) * (far - half) / (own.long() - half).max(1e-300)
            }
        };
        theirs.number(far)
    };
    (0..row.len()).map(one).collect()
}

// All that is the same on the mesh and on the source. `cell` is how long an edge of the mesh is.
pub(crate) fn pairs(
    rules: &Rules,
    mesh: &Marked,
    source: &Marked,
    cell: f64,
) -> Result<Pairs, String> {
    let mut out = Pairs::default();
    out.points = shared_points(rules, mesh, source, &mut out.swallowed);
    let net = mesh.form.net.as_ref().ok_or("the mesh has no edges")?;
    let co = mesh.form.co;

    for (name, rings) in &mesh.finds.rings {
        let Some(others) = source.finds.ring(name) else {
            for ring in rings {
                match mesh.form.band(net, &ring.points) {
                    Some(row) => out.lone.push((name.clone(), row)),
                    None => out.rowless.push(name.clone()),
                }
            }
            continue;
        };
        let is_outer = |course: &Course| matches!(course, Course::Outer(rim) if rim == name);
        let banded = rules.curves.iter().any(|curve| is_outer(&curve.course));
        for (ring, other) in rings.iter().zip(others) {
            let row = mesh.form.band(net, &ring.points).ok_or_else(|| {
                format!(
                    "nothing was changed: on the mesh no row of edges goes around {name} where its ends are marked; \
                     look with modelique render --marks mold, and pick them again right on the edge"
                )
            })?;
            let places: Vec<V3> = row.iter().map(|&(v, _)| co[v]).collect();
            for (&(v, next), there) in
                row.iter()
                    .zip(around(&places, ring, co, other, source.form.co))
            {
                out.lines.push(Pin {
                    spot: Spot::at(v),
                    to: place_at(&other.points, there),
                    weight: 1.0,
                });
                if banded && !other.outer.is_empty() {
                    out.lines.push(Pin {
                        spot: Spot::at(next),
                        to: place_at(&other.outer, there),
                        weight: 1.0,
                    });
                    out.on_lines.push(next);
                }
            }
            out.on_lines.extend(row.iter().map(|row| row.0));
            out.edges.push(row.into_iter().map(|row| row.0).collect());
        }
    }
    let open = rules
        .curves
        .iter()
        .filter(|curve| matches!(curve.course, Course::Edge(..) | Course::Here));
    for curve in open {
        let Some((lines, others)) = mesh
            .finds
            .curve(&curve.name)
            .zip(source.finds.curve(&curve.name))
        else {
            continue;
        };
        for (line, other) in lines.iter().zip(others) {
            let [own, theirs] = [(line, co), (other, source.form.co)]
                .map(|(line, co)| line.iter().map(|spot| spot.of(co)).collect::<Vec<V3>>());
            // Beside a groove the places of both go in from the same places of the line it is found
            // from.
            let by_hand = [mesh, source]
                .iter()
                .any(|marked| marked.finds.by_hand.contains(&curve.name));
            let even = |line: &[V3]| {
                (0..line.len())
                    .map(|k| k as f64 / (line.len() - 1) as f64)
                    .collect()
            };
            let [own_shares, their_shares]: [Vec<f64>; 2] = match curve.course {
                Course::Edge(..) if !by_hand => [even(&own), even(&theirs)],
                _ => [shares(&own, false), shares(&theirs, false)],
            };
            // However many places a line has, it pulls as much as one point in each cell would.
            let weight = (long(&own, false) / cell / own.len() as f64).min(1.0);
            let to = |share: f64| place_at(&theirs, number(&their_shares, share));
            let one = |(spot, share): (&Spot, &f64)| Pin {
                spot: *spot,
                to: to(*share),
                weight,
            };
            out.lines.extend(line.iter().zip(&own_shares).map(one));
            out.on_lines
                .extend(net.trail(co, &own, false).unwrap_or_default());
        }
    }
    let named = |marked: &Marked| -> Vec<String> {
        let points = marked.finds.points.iter().map(|point| &point.0);
        points
            .chain(marked.finds.curves.iter().map(|curve| &curve.0))
            .cloned()
            .collect()
    };
    let (own, theirs) = (named(mesh), named(source));
    let only = |a: &[String], b: &[String]| {
        a.iter()
            .filter(|name| !b.contains(name))
            .cloned()
            .collect::<Vec<_>>()
    };
    out.alone = [only(&own, &theirs), only(&theirs, &own)].concat();
    Ok(out)
}
