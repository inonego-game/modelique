/* BLOCK_HEADER_BEGIN =======================================================================
File    : carry.rs
Updated : 2026-12-31

# Description
Where the elements of a changed mesh came from, and the one place that takes the values of the old
mesh over to the new one by that.

# Notes and constraints
Every computation that changes faces or adds points returns a `Change`. It does not move UVs,
colours, weights or shape keys itself.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::{Display, Formatter, Result as Written};

use crate::mesh::{Attribute, Domain, Mesh, Mix, Shape, Uv, Values, Weights};

// ================================================================================
/// The old elements that one new element came from, each with its share. None
/// for one made where there was nothing.
// ================================================================================
pub type Shares = Vec<(u32, f64)>;

// ================================================================================
/// For each element of a mesh, the elements of an earlier one that it
/// came from. All numbers are places in the arrays of the earlier mesh.
// ================================================================================
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Origin {
    // ------------------------------------------------------------
    /// For each point, the points it came from.
    // ------------------------------------------------------------
    pub points: Vec<Shares>,

    // ------------------------------------------------------------
    /// For each face, the face it was made of.
    // ------------------------------------------------------------
    pub faces: Vec<Option<u32>>,

    // ------------------------------------------------------------
    /// For each corner, the corners it came from.
    // ------------------------------------------------------------
    pub corners: Vec<Shares>,
}

// ============================================================
/// What a computation made of a mesh.
// ============================================================
#[derive(Clone, PartialEq, Debug)]
pub struct Change {
    // ------------------------------------------------------------
    /// Where each new point is.
    // ------------------------------------------------------------
    pub co: Vec<[f64; 3]>,

    // ------------------------------------------------------------
    /// The points of each new face, as places in `co`.
    // ------------------------------------------------------------
    pub faces: Vec<Vec<u32>>,

    // ----------------------------------------------------------------------
    /// For each new point, the old point that it still is and whose
    /// number it keeps; None for a new point, which gets a new number.
    // ----------------------------------------------------------------------
    pub keeps_points: Vec<Option<u32>>,

    // ------------------------------------------------------------
    /// The same for faces.
    // ------------------------------------------------------------
    pub keeps_faces: Vec<Option<u32>>,

    // ------------------------------------------------------------
    /// What everything came from.
    // ------------------------------------------------------------
    pub origin: Origin,
}

// ============================================================
/// Values that did not come along.
// ============================================================
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Lost {
    // ------------------------------------------------------------
    /// Which values.
    // ------------------------------------------------------------
    pub what: String,

    // ------------------------------------------------------------
    /// What they belong to.
    // ------------------------------------------------------------
    pub domain: Domain,

    // ------------------------------------------------------------
    /// How many elements are left without them.
    // ------------------------------------------------------------
    pub count: usize,
}

impl Display for Lost {
    fn fmt(&self, to: &mut Formatter) -> Written {
        let many = match self.domain {
            Domain::Point => "points",
            Domain::Edge => "edges",
            Domain::Face => "faces",
            Domain::Corner => "corners",
        };
        write!(to, "lost: {} on {} {many}", self.what, self.count)
    }
}

impl Origin {
    // region: construction

    // ----------------------------------------------------------------------
    /// Every element from itself, as for a model just read from a file.
    // ----------------------------------------------------------------------
    pub fn identity(mesh: &Mesh) -> Origin {
        let own = |count: usize| (0..count as u32).map(|i| vec![(i, 1.0)]).collect();
        Origin {
            points: own(mesh.co.len()),
            faces: (0..mesh.faces() as u32).map(Some).collect(),
            corners: own(mesh.corners.len()),
        }
    }

    // endregion: construction

    // region: chaining

    // ----------------------------------------------------------------------
    /// What the elements came from after a further step, `self` being
    /// what they came from before it.
    // ----------------------------------------------------------------------
    pub fn then(&self, step: &Origin) -> Origin {
        let through = |before: &[Shares], after: &[Shares]| {
            let one = |shares: &Shares| {
                if let [(only, _)] = shares[..] {
                    return before[only as usize].clone();
                }

                let all: f64 = shares.iter().map(|share| share.1).sum();
                let mut out = Shares::new();
                let mut at = HashMap::new();
                for &(middle, share) in shares {
                    for &(first, part) in &before[middle as usize] {
                        let place = *at.entry(first).or_insert_with(|| {
                            out.push((first, 0.0));
                            out.len() - 1
                        });
                        out[place].1 += share / all * part;
                    }
                }
                out
            };
            after.iter().map(one).collect::<Vec<_>>()
        };
        Origin {
            points: through(&self.points, &step.points),
            faces: step
                .faces
                .iter()
                .map(|face| face.and_then(|face| self.faces[face as usize]))
                .collect(),
            corners: through(&self.corners, &step.corners),
        }
    }

    // --------------------------------------------------------------------------------
    /// Whether it fits a mesh of these sizes that came from one of those.
    // --------------------------------------------------------------------------------
    pub(crate) fn check(&self, new: [usize; 3], old: Option<[usize; 3]>) -> Result<(), String> {
        let [points, faces, corners] = new;
        if (self.points.len(), self.faces.len(), self.corners.len()) != (points, faces, corners) {
            return Err("an origin table is not of the size of its mesh".into());
        }

        // A table that leads to a file is checked against that file by whoever reads it.
        let most = old.unwrap_or([usize::MAX; 3]);
        let fits = |shares: &[Shares], most: usize| {
            shares
                .iter()
                .flatten()
                .all(|&(from, share)| (from as usize) < most && share > 0.0 && share.is_finite())
        };
        let faces = self
            .faces
            .iter()
            .flatten()
            .all(|&face| (face as usize) < most[1]);
        match faces && fits(&self.points, most[0]) && fits(&self.corners, most[2]) {
            true => Ok(()),
            false => Err("an origin table names elements that are not there, or shares that are not positive".into()),
        }
    }

    // endregion: chaining
}

impl Change {
    // ----------------------------------------------------------------------
    /// The change that changes nothing, to start a computation from.
    // ----------------------------------------------------------------------
    pub fn none(mesh: &Mesh) -> Change {
        Change {
            co: mesh.co.clone(),
            faces: (0..mesh.faces())
                .map(|face| mesh.face(face).to_vec())
                .collect(),
            keeps_points: (0..mesh.co.len() as u32).map(Some).collect(),
            keeps_faces: (0..mesh.faces() as u32).map(Some).collect(),
            origin: Origin::identity(mesh),
        }
    }

    fn check(&self, old: &Mesh) -> Result<(), String> {
        let points = self.co.len();
        if self
            .faces
            .iter()
            .any(|face| face.len() < 3 || face.iter().any(|&point| point as usize >= points))
        {
            return Err(
                "a face of a change has fewer than three corners or a point that is not there"
                    .into(),
            );
        }

        let corners = self.faces.iter().map(Vec::len).sum();
        self.origin.check(
            [self.co.len(), self.faces.len(), corners],
            Some([old.co.len(), old.faces(), old.corners.len()]),
        )?;

        for (what, keeps, new, before) in [
            ("points", &self.keeps_points, self.co.len(), old.co.len()),
            ("faces", &self.keeps_faces, self.faces.len(), old.faces()),
        ] {
            let mut seen = HashSet::new();
            let once = keeps
                .iter()
                .flatten()
                .all(|&kept| (kept as usize) < before && seen.insert(kept));
            if keeps.len() != new || !once {
                return Err(format!(
                    "a change keeps {what} that are not there, or one of them twice"
                ));
            }
        }
        Ok(())
    }
}

// ============================================================
/// A number of an attribute, mixed by way of f64.
// ============================================================
trait Number: Copy + Default {
    fn real(self) -> f64;
    fn near(real: f64) -> Self;
}

macro_rules! number {
    ($($kind:ty),*) => {$(
        impl Number for $kind {
            fn real(self) -> f64 {
                self.into()
            }

            fn near(real: f64) -> $kind {
                real.round() as $kind
            }
        }
    )*};
}
number!(u8, u16, u32);

impl Number for f32 {
    fn real(self) -> f64 {
        self.into()
    }

    fn near(real: f64) -> f32 {
        real as f32
    }
}

impl Number for bool {
    fn real(self) -> f64 {
        f64::from(u8::from(self))
    }

    fn near(real: f64) -> bool {
        real >= 0.5
    }
}

// --------------------------------------------------------------------------------
/// The rows of the new elements, `width` numbers each, mixed out of the old
/// rows.
// --------------------------------------------------------------------------------
fn mixed<T: Number>(old: &[T], width: usize, shares: &[Shares], mix: Mix) -> Vec<T> {
    let mut out = Vec::with_capacity(shares.len() * width);
    let row = |at: u32| &old[at as usize * width..][..width];
    for shares in shares {
        match shares[..] {
            [] => out.resize(out.len() + width, T::default()),
            // What has one source is copied, so that nothing is rounded.
            [(only, _)] => out.extend_from_slice(row(only)),
            _ if mix == Mix::Nearest => out.extend_from_slice(row(nearest(shares))),
            _ => {
                let all: f64 = shares.iter().map(|share| share.1).sum();
                let mut sum = vec![0.0; width];
                for &(from, share) in shares {
                    for (sum, &value) in sum.iter_mut().zip(row(from)) {
                        *sum += share / all * value.real();
                    }
                }
                let total: f64 = sum.iter().sum();
                if mix == Mix::Normalized && total > 0.0 {
                    sum.iter_mut().for_each(|x| *x /= total);
                }
                out.extend(sum.into_iter().map(T::near));
            }
        }
    }
    out
}

// ----------------------------------------------------------------------
/// The source with the largest share; the first of equal ones.
// ----------------------------------------------------------------------
fn nearest(shares: &[(u32, f64)]) -> u32 {
    let best = |best: (u32, f64), next: &(u32, f64)| if next.1 > best.1 { *next } else { best };
    shares.iter().fold((0, f64::MIN), best).0
}

pub(crate) fn mixed_values(values: &Values, width: usize, shares: &[Shares], mix: Mix) -> Values {
    match values {
        Values::F32(old) => Values::F32(mixed(old, width, shares, mix)),
        Values::U8(old) => Values::U8(mixed(old, width, shares, mix)),
        Values::U16(old) => Values::U16(mixed(old, width, shares, mix)),
        Values::U32(old) => Values::U32(mixed(old, width, shares, mix)),
        Values::Bool(old) => Values::Bool(mixed(old, width, shares, mix)),
    }
}

// ------------------------------------------------------------
/// Mixed arrays of `N` numbers for each element.
// ------------------------------------------------------------
fn mixed_arrays<const N: usize>(old: &[[f32; N]], shares: &[Shares]) -> Vec<[f32; N]> {
    mixed(old.as_flattened(), N, shares, Mix::Linear)
        .as_chunks()
        .0
        .to_vec()
}

// Which way a face looks, also a bent one; a face without area looks up the z axis.
pub(crate) fn face_normal(co: &[[f64; 3]], face: &[u32]) -> [f32; 3] {
    let mut sum = [0.0f64; 3];
    for (&a, &b) in face.iter().zip(face.iter().cycle().skip(1)) {
        let (a, b) = (co[a as usize], co[b as usize]);
        for (axis, sum) in sum.iter_mut().enumerate() {
            let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
            *sum += (a[u] - b[u]) * (a[v] + b[v]);
        }
    }
    let length = sum.iter().map(|x| x * x).sum::<f64>().sqrt();
    if length > 0.0 {
        sum.map(|x| (x / length) as f32)
    } else {
        [0.0, 0.0, 1.0]
    }
}

fn unit(normal: [f32; 3]) -> [f32; 3] {
    let length = normal.iter().map(|x| x * x).sum::<f32>().sqrt();
    if length > 0.0 {
        normal.map(|x| x / length)
    } else {
        normal
    }
}

// --------------------------------------------------------------------------------
/// Weights of the new points. Each keeps every group of its sources, and the
/// sum of its weights is the mix of their sums, which is 1 where theirs is 1.
// --------------------------------------------------------------------------------
fn mixed_weights(old: &Weights, shares: &[Shares]) -> Weights {
    let rows: Vec<Vec<(i32, f32)>> = shares
        .iter()
        .map(|shares| {
            let row = |at: u32| {
                let span = at as usize * old.width..(at as usize + 1) * old.width;
                old.joints[span.clone()]
                    .iter()
                    .copied()
                    .zip(old.weights[span].iter().copied())
            };
            if let [(only, _)] = shares[..] {
                return row(only).collect();
            }

            let all: f64 = shares.iter().map(|share| share.1).sum();
            let mut sum = BTreeMap::new();
            for &(from, share) in shares {
                for (joint, weight) in row(from).filter(|place| place.0 >= 0) {
                    *sum.entry(joint).or_insert(0.0) += share / all * f64::from(weight);
                }
            }
            let mut sum: Vec<(i32, f32)> = sum
                .into_iter()
                .map(|(joint, weight)| (joint, weight as f32))
                .collect();
            sum.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
            sum
        })
        .collect();

    // No group is dropped; the points get more places where one of them needs more.
    let width = rows.iter().map(Vec::len).max().unwrap_or(0).max(old.width);
    let mut out = Weights {
        groups: old.groups.clone(),
        width,
        joints: Vec::new(),
        weights: Vec::new(),
    };
    for row in rows {
        for place in 0..width {
            let (joint, weight) = row.get(place).copied().unwrap_or((-1, 0.0));
            out.joints.push(joint);
            out.weights.push(weight);
        }
    }
    out
}

fn mixed_shape(old: &Shape, shares: &[Shares]) -> Shape {
    let moved: HashMap<u32, [f32; 3]> = old
        .at
        .iter()
        .copied()
        .zip(old.delta.iter().copied())
        .collect();
    let mut out = Shape {
        name: old.name.clone(),
        value: old.value,
        at: Vec::new(),
        delta: Vec::new(),
    };
    for (at, shares) in shares.iter().enumerate() {
        let delta = match shares[..] {
            [(only, _)] => moved.get(&only).copied(),
            _ => {
                let all: f64 = shares.iter().map(|share| share.1).sum();
                let mut sum = [0.0; 3];
                for &(from, share) in shares {
                    let delta = moved.get(&from).copied().unwrap_or_default();
                    (0..3).for_each(|i| sum[i] += share / all * f64::from(delta[i]));
                }
                Some(sum.map(|x| x as f32)).filter(|delta| *delta != [0.0; 3])
            }
        };
        if let Some(delta) = delta {
            out.at.push(at as u32);
            out.delta.push(delta);
        }
    }
    out
}

// --------------------------------------------------------------------------------
/// The edges of the new mesh with the old edges that each of them was, in the
/// order of the old ones.
// --------------------------------------------------------------------------------
fn edges(old: &Mesh, change: &Change) -> Vec<([u32; 2], Vec<u32>)> {
    if old.edges.is_empty() {
        return Vec::new();
    }

    let key = |a: u32, b: u32| (a.min(b), a.max(b));
    let known: HashMap<_, _> = old
        .edges
        .iter()
        .zip(0..)
        .map(|(&[a, b], at)| (key(a, b), at))
        .collect();
    let sides = |face: &[u32]| {
        let next = face.iter().cycle().skip(1);
        face.iter()
            .zip(next)
            .map(|(&a, &b)| [a, b])
            .collect::<Vec<_>>()
    };

    // A new point stands for the old point that it still is, and for those that went into it and are no longer
    // anywhere else.
    let still: HashSet<u32> = change.keeps_points.iter().flatten().copied().collect();
    let stands_for: Vec<Vec<u32>> = change
        .keeps_points
        .iter()
        .zip(&change.origin.points)
        .map(|(&kept, shares)| {
            let gone = shares.iter().map(|share| share.0);
            let gone = gone.filter(|from| !still.contains(from));
            kept.into_iter().chain(gone).collect()
        })
        .collect();

    // An edge was the old edges between what its ends stand for. Where there is none, it was one where its two
    // ends came from the two ends of that one, and from nothing else, as the halves of a cut edge do.
    let was = |[a, b]: [u32; 2]| -> Vec<u32> {
        let found: BTreeSet<u32> = stands_for[a as usize]
            .iter()
            .flat_map(|&x| {
                let others = stands_for[b as usize].iter();
                others.map(move |&y| key(x, y))
            })
            .filter_map(|ends| known.get(&ends).copied())
            .collect();
        if !found.is_empty() {
            return found.into_iter().collect();
        }

        let (a, b) = (
            &change.origin.points[a as usize],
            &change.origin.points[b as usize],
        );
        if a.is_empty() || b.is_empty() {
            return Vec::new();
        }
        let from: BTreeSet<u32> = a.iter().chain(b).map(|share| share.0).collect();
        match from.into_iter().collect::<Vec<_>>()[..] {
            [a, b] => known.get(&(a, b)).copied().into_iter().collect(),
            _ => Vec::new(),
        }
    };

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for edge in change.faces.iter().flat_map(|face| sides(face)) {
        if seen.insert(key(edge[0], edge[1])) {
            out.push((edge, was(edge)));
        }
    }

    // Edges without a face stay where both of their points do.
    let of_faces: HashSet<_> = (0..old.faces())
        .flat_map(|face| sides(old.face(face)))
        .map(|e| key(e[0], e[1]))
        .collect();
    let now: HashMap<u32, u32> = change
        .keeps_points
        .iter()
        .zip(0..)
        .filter_map(|(kept, new)| kept.map(|kept| (kept, new)))
        .collect();
    for (at, &[a, b]) in (0..).zip(&old.edges) {
        if !of_faces.contains(&key(a, b))
            && let (Some(&a), Some(&b)) = (now.get(&a), now.get(&b))
            && seen.insert(key(a, b))
        {
            out.push(([a, b], vec![at]));
        }
    }
    out.sort_by_key(|edge| edge.1.first().copied().unwrap_or(u32::MAX));
    out
}

// --------------------------------------------------------------------------------
/// The mesh of a change with the values of the old mesh taken over. Its
/// numbers are not given yet: each kept element has its old one and the
/// others have none.
// --------------------------------------------------------------------------------
pub(crate) fn carried(old: &Mesh, change: &Change) -> Result<(Mesh, Vec<Lost>), String> {
    change.check(old)?;
    let origin = &change.origin;
    let mut new = Mesh::new(change.co.clone(), &change.faces);
    let mut lost = Vec::new();
    let mut note = |what: String, domain: Domain, count: usize| {
        if count > 0 {
            lost.push(Lost {
                what,
                domain,
                count,
            });
        }
    };

    let without = |shares: &[Shares]| shares.iter().filter(|shares| shares.is_empty()).count();
    let (bare_points, bare_corners) = (without(&origin.points), without(&origin.corners));
    let bare_faces = origin.faces.iter().filter(|face| face.is_none()).count();
    let of_faces: Vec<Shares> = origin
        .faces
        .iter()
        .map(|face| face.map(|face| (face, 1.0)).into_iter().collect())
        .collect();

    new.slot = origin
        .faces
        .iter()
        .map(|face| face.map_or(0, |face| old.slot[face as usize]))
        .collect();
    new.smooth = origin
        .faces
        .iter()
        .map(|face| face.is_some_and(|face| old.smooth[face as usize]))
        .collect();
    note("material slot and shading".into(), Domain::Face, bare_faces);

    for uv in &old.uvs {
        new.uvs.push(Uv {
            name: uv.name.clone(),
            at: mixed_arrays(&uv.at, &origin.corners),
        });
        note(format!("UV set {}", uv.name), Domain::Corner, bare_corners);
    }

    if let Some(normal) = &old.normal {
        let mut out = mixed_arrays(normal, &origin.corners);
        for (normal, shares) in out.iter_mut().zip(&origin.corners) {
            if shares.len() > 1 {
                *normal = unit(*normal);
            }
        }
        // A corner made from nothing, or from normals that cancel out, takes the normal of its face: a normal
        // without length is no normal.
        for face in 0..new.faces() {
            let span = new.span(face);
            if out[span.clone()].contains(&[0.0; 3]) {
                let own = face_normal(&new.co, new.face(face));
                for normal in &mut out[span] {
                    if *normal == [0.0; 3] {
                        *normal = own;
                    }
                }
            }
        }
        new.normal = Some(out);
        note("normals".into(), Domain::Corner, bare_corners);
    }

    let edges = edges(old, change);
    new.edges = edges.iter().map(|edge| edge.0).collect();
    let came: HashSet<u32> = edges.iter().flat_map(|edge| &edge.1).copied().collect();
    // Where several old edges became one, it takes the values of one that carries a mark.
    let mark = |&at: &u32| {
        old.attributes
            .iter()
            .filter(|attribute| attribute.domain == Domain::Edge)
            .any(|attribute| {
                let one = [vec![(at, 1.0)]];
                let row = mixed_values(&attribute.values, attribute.width, &one, Mix::Nearest);
                marked(&row, attribute.width) > 0
            })
    };
    let of_edges: Vec<Shares> = edges
        .iter()
        .map(|(_, sources)| {
            let found = sources.iter().find(|at| mark(at)).or(sources.first());
            found.map(|&at| (at, 1.0)).into_iter().collect()
        })
        .collect();

    for attribute in &old.attributes {
        let (shares, bare) = match attribute.domain {
            Domain::Point => (&origin.points, bare_points),
            Domain::Edge => (&of_edges, 0),
            Domain::Face => (&of_faces, bare_faces),
            Domain::Corner => (&origin.corners, bare_corners),
        };
        let values = mixed_values(&attribute.values, attribute.width, shares, attribute.mix);
        new.attributes.push(Attribute {
            values,
            name: attribute.name.clone(),
            ..*attribute
        });
        let what = format!("attribute {}", attribute.name);
        note(what, attribute.domain, bare);

        // An edge that is gone takes its mark with it.
        if attribute.domain == Domain::Edge {
            let gone: Vec<Shares> = (0..old.edges.len() as u32)
                .filter(|at| !came.contains(at))
                .map(|at| vec![(at, 1.0)])
                .collect();
            let rows = mixed_values(&attribute.values, attribute.width, &gone, Mix::Nearest);
            note(
                format!("attribute {}", attribute.name),
                Domain::Edge,
                marked(&rows, attribute.width),
            );
        }
    }

    if let Some(weights) = &old.weights {
        new.weights = Some(mixed_weights(weights, &origin.points));
        note("weights".into(), Domain::Point, bare_points);
    }

    for shape in &old.shapes {
        new.shapes.push(mixed_shape(shape, &origin.points));
        note(
            format!("shape key {}", shape.name),
            Domain::Point,
            bare_points,
        );
    }
    Ok((new, lost))
}

// ------------------------------------------------------------
/// How many rows are not all zero.
// ------------------------------------------------------------
fn marked(values: &Values, width: usize) -> usize {
    fn rows<T: Number>(values: &[T], width: usize) -> usize {
        values
            .chunks(width)
            .filter(|row| row.iter().any(|x| x.real() != 0.0))
            .count()
    }

    match values {
        Values::F32(values) => rows(values, width),
        Values::U8(values) => rows(values, width),
        Values::U16(values) => rows(values, width),
        Values::U32(values) => rows(values, width),
        Values::Bool(values) => rows(values, width),
    }
}
