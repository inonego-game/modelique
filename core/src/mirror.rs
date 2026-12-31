/* BLOCK_HEADER_BEGIN =======================================================================
File    : mirror.rs
Updated : 2026-12-31

# Description
Makes a half part whole: the points and faces on one side of a plane through the origin of the
part are made again on the other side, with all that they hold.

# Notes and constraints
This is a change of the mesh, not a modifier: afterwards both sides are edited on their own. Only
what the part holds is mirrored, so a part of an opened file has to be given its values first.
Points on the plane stay one point for both sides. A face that lies in the plane would be inside the
whole, so it goes; its points stay. Vertex groups named for a side go over to the group of the other
side where the part has one, and points on the plane take half of each, as Blender's mirror does.
Normals are joined where a smooth surface runs across the plane, and stay apart at a sharp edge and
on faces that a file shades flat.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::Value;

use crate::carry::{Change, Origin, face_normal, mixed_values};
use crate::mesh::{Attribute, Domain, Mesh, Values, Weights};
use crate::model::Model;
use crate::select::Selection;
use crate::symmetry::{Axis, tolerance};

// ------------------------------------------------------------
/// The most that a point of the plane may be off it, in metres.
// ------------------------------------------------------------
const MERGE: f64 = 1e-3;

// ------------------------------------------------------------
/// Words that name a side, and the word for the other one.
// ------------------------------------------------------------
const SIDES: [(&str, &str); 3] = [("Left", "Right"), ("left", "right"), ("LEFT", "RIGHT")];

// ============================================================
/// What a mirror modifier of Blender does beyond mirroring. By default
/// the UVs of the new side are as those they are made of, and groups
/// named for a side go over to the other.
// ============================================================
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Modifier {
    // ------------------------------------------------------------
    /// Whether u and v are turned over.
    // ------------------------------------------------------------
    pub flip: [bool; 2],

    // ------------------------------------------------------------
    /// What is added to a turned u and v, in Blender's directions.
    // ------------------------------------------------------------
    pub turned: [f32; 2],

    // ------------------------------------------------------------
    /// What is added to u and v in either case.
    // ------------------------------------------------------------
    pub offset: [f32; 2],

    // ----------------------------------------------------------------------
    /// Whether a value is turned over inside its UDIM tile, not about the
    /// first one.
    // ----------------------------------------------------------------------
    pub udim: bool,

    // ------------------------------------------------------------
    /// Whether both sides stay in the same vertex groups.
    // ------------------------------------------------------------
    pub same_groups: bool,
}

impl Modifier {
    // ----------------------------------------------------------------------
    /// From what a .blend says of a mirror modifier: flip u, flip v, the two
    /// added to what is turned, the two added in any case, UDIM, and whether
    /// the groups stay. Nothing said is the default.
    // ----------------------------------------------------------------------
    pub fn of(values: &Value) -> Modifier {
        let number = |i: usize| values[i].as_f64().unwrap_or(0.0) as f32;
        Modifier {
            flip: [number(0) != 0.0, number(1) != 0.0],
            turned: [number(2), number(3)],
            offset: [number(4), number(5)],
            udim: number(6) != 0.0,
            same_groups: number(7) != 0.0,
        }
    }

    fn moves_uvs(&self) -> bool {
        self.flip != [false; 2] || self.offset != [0.0; 2]
    }

    // Models count v downwards, Blender upwards.
    fn apply(&self, [u, v]: [f32; 2]) -> [f32; 2] {
        let turn = |x: f32, axis: usize| {
            if !self.flip[axis] {
                return x + self.offset[axis];
            }

            let turned = match self.udim {
                true => x.ceil() - x % 1.0,
                false => 1.0 - x,
            };
            turned + self.turned[axis] + self.offset[axis]
        };
        let v = match self.flip[1] || self.offset[1] != 0.0 {
            true => 1.0 - turn(1.0 - v, 1),
            false => v,
        };
        [turn(u, 0), v]
    }
}

// ============================================================
/// What was made when a part was mirrored.
// ============================================================
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Mirrored {
    // ------------------------------------------------------------
    /// The number of each mirrored point and of its new twin.
    // ------------------------------------------------------------
    pub points: BTreeMap<u32, u32>,

    // ------------------------------------------------------------
    /// The same for faces.
    // ------------------------------------------------------------
    pub faces: BTreeMap<u32, u32>,

    // ------------------------------------------------------------
    /// The numbers of the points that lie on the plane.
    // ------------------------------------------------------------
    pub middle: HashSet<u32>,

    // ------------------------------------------------------------
    /// The faces that lay in the plane and are gone.
    // ------------------------------------------------------------
    pub dropped: Vec<u32>,

    // ----------------------------------------------------------------------
    /// Groups named for a side that have no group for the other side.
    // ----------------------------------------------------------------------
    pub unpaired: Vec<String>,
}

// --------------------------------------------------------------------------------
/// Whether the points of a mesh are on one side of the plane only, and
/// some of them off it.
// --------------------------------------------------------------------------------
pub fn half(mesh: &Mesh, axis: Axis) -> bool {
    let (axis, near) = (axis as usize, near(mesh));
    let has = |sign: f64| mesh.co.iter().any(|p| p[axis] * sign > near);
    has(1.0) != has(-1.0)
}

fn near(mesh: &Mesh) -> f64 {
    tolerance(mesh).min(MERGE)
}

impl Model {
    // ----------------------------------------------------------------------
    /// Makes the half part whole across the plane of `axis`, as `modifier`
    /// says beyond that. On an error nothing changes.
    // ----------------------------------------------------------------------
    pub fn mirror(&mut self, id: u32, axis: Axis, modifier: Modifier) -> Result<Mirrored, String> {
        let part = self.part(id).ok_or("there is no such part")?;
        let old = part.mesh.clone();
        let at = axis as usize;
        if !half(&old, axis) {
            return Err(format!(
                "part {} is no half across {}: its points are on both sides of the plane through \
                 its origin, or all on it",
                part.name,
                axis.name()
            ));
        }

        let near = near(&old);
        let count = old.co.len() as u32;
        let mut co = old.co.clone();
        let mut twin: Vec<u32> = (0..count).collect();
        for v in 0..old.co.len() {
            if co[v][at].abs() <= near {
                co[v][at] = 0.0;
            } else {
                let mut there = co[v];
                there[at] = -there[at];
                twin[v] = co.len() as u32;
                co.push(there);
            }
        }

        let (kept, dropped): (Vec<usize>, Vec<usize>) =
            (0..old.faces()).partition(|&f| old.face(f).iter().any(|&v| twin[v as usize] != v));

        let mut faces: Vec<Vec<u32>> = kept.iter().map(|&f| old.face(f).to_vec()).collect();
        let mut origin = Origin {
            points: (0..count).map(|v| vec![(v, 1.0)]).collect(),
            faces: kept.iter().map(|&f| Some(f as u32)).collect(),
            corners: Vec::new(),
        };
        origin.points.extend(
            (0..count)
                .filter(|&v| twin[v as usize] != v)
                .map(|v| vec![(v, 1.0)]),
        );
        for &f in &kept {
            origin
                .corners
                .extend(old.span(f).map(|c| vec![(c as u32, 1.0)]));
        }
        // The new faces are wound the other way round, from the same corner on.
        for &f in &kept {
            let span = old.span(f);
            let length = span.len();
            let back = (0..length).map(|k| span.start + (length - k) % length);
            faces.push(
                back.clone()
                    .map(|c| twin[old.corners[c] as usize])
                    .collect(),
            );
            origin.corners.extend(back.map(|c| vec![(c as u32, 1.0)]));
            origin.faces.push(Some(f as u32));
        }

        let mut keeps_points: Vec<Option<u32>> = (0..count).map(Some).collect();
        keeps_points.resize(co.len(), None);
        let mut keeps_faces: Vec<Option<u32>> = kept.iter().map(|&f| Some(f as u32)).collect();
        keeps_faces.resize(faces.len(), None);

        let change = Change {
            co,
            faces,
            keeps_points,
            keeps_faces,
            origin,
        };
        self.reshape(id, &change)?;

        let part = self.part_mut(id).ok_or("there is no such part")?;
        let mesh = &mut part.mesh;
        let first_corner = kept.iter().map(|&f| old.span(f).len()).sum::<usize>();
        if let Some(normals) = &mut mesh.normal {
            for normal in &mut normals[first_corner..] {
                normal[at] = -normal[at];
            }
        }
        if modifier.moves_uvs() {
            for layer in &mut mesh.uvs {
                for at in &mut layer.at[first_corner..] {
                    *at = modifier.apply(*at);
                }
            }
        }
        for shape in &mut mesh.shapes {
            for (&v, delta) in shape.at.iter().zip(&mut shape.delta) {
                if v >= count {
                    delta[at] = -delta[at];
                } else if twin[v as usize] == v {
                    delta[at] = 0.0;
                }
            }
        }

        let middle: Vec<usize> = (0..count)
            .filter(|&v| twin[v as usize] == v)
            .map(|v| v as usize)
            .collect();
        let unpaired = match modifier.same_groups {
            true => Vec::new(),
            false => other_groups(mesh, count as usize, &middle),
        };
        mirror_edges(mesh, &old, &twin);
        join_normals(mesh, at, kept.len(), &middle);

        let number = |v: usize| mesh.point_id[v];
        let mut made = Mirrored {
            unpaired,
            dropped: dropped.iter().map(|&f| old.face_id[f]).collect(),
            ..Default::default()
        };
        for (v, &there) in twin.iter().enumerate() {
            match there as usize {
                there if there == v => drop(made.middle.insert(number(v))),
                there => drop(made.points.insert(number(v), number(there))),
            }
        }
        for (k, &f) in kept.iter().enumerate() {
            made.faces
                .insert(old.face_id[f], mesh.face_id[kept.len() + k]);
        }
        Ok(made)
    }
}

impl Mirrored {
    // --------------------------------------------------------------------------------
    /// Adds the other side to a selection of the part. A selection that
    /// follows a rim stays one line: a rim that ends on the plane goes on
    /// across it. Returns false, and leaves the selection as it was, where
    /// the two sides would not be one line: where they do not meet at an end
    /// of the rim, or the rim touches the plane elsewhere too.
    // --------------------------------------------------------------------------------
    pub fn extend(&self, selection: &mut Selection) -> bool {
        let there = |v: &u32| self.points.get(v).copied();
        let on_plane = |v: Option<&u32>| v.is_some_and(|v| self.middle.contains(v));
        let has_rim = !selection.rim.is_empty();
        if has_rim {
            let (first, last) = (selection.rim.first(), selection.rim.last());
            let all_there = selection.rim.iter().all(|v| self.middle.contains(v));
            if !all_there {
                let inner = selection.rim.len().saturating_sub(1).max(1);
                let touches = selection
                    .rim
                    .get(1..inner)
                    .is_some_and(|inner| inner.iter().any(|v| self.middle.contains(v)));
                if selection.closed || touches || !(on_plane(first) || on_plane(last)) {
                    return false;
                }
                if on_plane(first) && on_plane(last) {
                    let inner = &selection.rim[1..selection.rim.len() - 1];
                    let back: Vec<u32> = inner.iter().rev().filter_map(there).collect();
                    selection.rim.extend(back);
                    selection.closed = true;
                } else if on_plane(first) {
                    let mut whole: Vec<u32> =
                        selection.rim[1..].iter().rev().filter_map(there).collect();
                    whole.extend(&selection.rim);
                    selection.rim = whole;
                } else {
                    let inner = &selection.rim[..selection.rim.len() - 1];
                    let back: Vec<u32> = inner.iter().rev().filter_map(there).collect();
                    selection.rim.extend(back);
                }
            }
        }

        for points in [&mut selection.points, &mut selection.joints] {
            let new: Vec<u32> = points.iter().filter_map(there).collect();
            points.extend(new);
        }
        for faces in [&mut selection.faces, &mut selection.other_side] {
            faces.retain(|f| !self.dropped.contains(f));
            let new: Vec<u32> = faces
                .iter()
                .filter_map(|f| self.faces.get(f).copied())
                .collect();
            faces.extend(new);
        }
        true
    }
}

// --------------------------------------------------------------------------------
/// The name of the group on the other side, if the name is for a side:
/// `.L`, `_R`, `l.`, `Left` and the like, a number at the end aside.
// --------------------------------------------------------------------------------
pub fn other_side_name(name: &str) -> Option<String> {
    let (stem, number) = match name.rsplit_once('.') {
        Some((stem, number))
            if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) =>
        {
            (stem, &name[stem.len()..])
        }
        _ => (name, ""),
    };
    let swap = |letter: char| match letter {
        'l' => Some('r'),
        'r' => Some('l'),
        'L' => Some('R'),
        'R' => Some('L'),
        _ => None,
    };
    let apart = |c: char| matches!(c, '.' | '_' | '-' | ' ');
    let letters: Vec<char> = stem.chars().collect();
    let length = letters.len();

    let letter = |at: usize, sign: usize| {
        let other = swap(letters[at]).filter(|_| apart(letters[sign]))?;
        let mut out = letters.clone();
        out[at] = other;
        Some(out.into_iter().collect::<String>())
    };
    if length > 2
        && let Some(found) = letter(length - 1, length - 2).or_else(|| letter(0, 1))
    {
        return Some(found + number);
    }

    for (left, right) in SIDES {
        for (from, to) in [(left, right), (right, left)] {
            if let Some(rest) = stem.strip_suffix(from) {
                return Some(format!("{rest}{to}{number}"));
            }
            if let Some(rest) = stem.strip_prefix(from) {
                return Some(format!("{to}{rest}{number}"));
            }
        }
    }
    None
}

// Weights of the new points go to the groups of their side; those of the plane are of both.
fn other_groups(mesh: &mut Mesh, first_new: usize, middle: &[usize]) -> Vec<String> {
    let Some(weights) = &mut mesh.weights else {
        return Vec::new();
    };
    let places: HashMap<&str, i32> = weights.groups.iter().map(String::as_str).zip(0..).collect();
    let mut unpaired = Vec::new();
    let to: Vec<i32> = weights
        .groups
        .iter()
        .zip(0..)
        .map(|(name, own)| match other_side_name(name) {
            Some(other) => places.get(other.as_str()).copied().unwrap_or_else(|| {
                unpaired.push(name.clone());
                own
            }),
            None => own,
        })
        .collect();
    for joint in &mut weights.joints[first_new * weights.width..] {
        if *joint >= 0 {
            *joint = to[*joint as usize];
        }
    }
    halve(weights, &to, middle);
    unpaired
}

// Each of the points gets half of what it has and half of what it has on the other side, where `to`
// says which group is that of which.
fn halve(weights: &mut Weights, to: &[i32], points: &[usize]) {
    let width = weights.width;
    let mut found = Vec::new();
    for &v in points {
        let row = v * width..(v + 1) * width;
        let mut both: Vec<(i32, f32)> = Vec::new();
        let mut paired = false;
        for i in row {
            let (joint, weight) = (weights.joints[i], weights.weights[i]);
            if joint < 0 {
                continue;
            }

            let there = to[joint as usize];
            paired |= there != joint;
            for side in [joint, there] {
                match both.iter_mut().find(|(group, _)| *group == side) {
                    Some((_, sum)) => *sum += weight / 2.0,
                    None => both.push((side, weight / 2.0)),
                }
            }
        }
        if paired {
            found.push((v, both));
        }
    }

    // A point in both may need more places than there were.
    let needed = found.iter().map(|(_, both)| both.len()).max();
    if let Some(needed) = needed.filter(|&needed| needed > width) {
        let points = weights.joints.len() / width;
        let (mut joints, mut values) = (vec![-1; points * needed], vec![0.0; points * needed]);
        for v in 0..points {
            let (from, to) = (v * width, v * needed);
            joints[to..to + width].copy_from_slice(&weights.joints[from..from + width]);
            values[to..to + width].copy_from_slice(&weights.weights[from..from + width]);
        }
        (weights.joints, weights.weights, weights.width) = (joints, values, needed);
    }

    let width = weights.width;
    for (v, both) in found {
        for i in 0..width {
            let (joint, weight) = both.get(i).copied().unwrap_or((-1, 0.0));
            weights.joints[v * width + i] = joint;
            weights.weights[v * width + i] = weight;
        }
    }
}

// Whether two normals are one.
fn same(a: [f32; 3], b: [f32; 3]) -> bool {
    (0..3).all(|k| (a[k] - b[k]).abs() < 1e-4)
}

// The fan that a corner is of, in a list where each names one that it is of one fan with.
fn root(fan: &mut [usize], mut at: usize) -> usize {
    while fan[at] != at {
        fan[at] = fan[fan[at]];
        at = fan[at];
    }
    at
}

// The faces that a file shades flat and apart from the rest, as a faceted model has them: every
// corner has the normal of its face, and among such faces in one plane some point has two normals.
// Where a mesh marks edges sharp or faces flat the marks say it themselves, so this is for one that
// marks none.
fn faceted(mesh: &Mesh, normals: &[[f32; 3]], first_new: usize) -> Vec<bool> {
    let near = |a: [f32; 3], b: [f32; 3]| (0..3).map(|k| a[k] * b[k]).sum::<f32>() > 0.9999;
    let own: Vec<[f32; 3]> = (0..mesh.faces())
        .map(|f| face_normal(&mesh.co, mesh.face(f)))
        .collect();
    let flat: Vec<bool> = (0..mesh.faces())
        .map(|f| mesh.span(f).all(|c| near(normals[c], own[f])))
        .collect();

    let mut first = HashMap::new();
    let mut split = HashSet::new();
    for f in 0..mesh.faces() {
        for c in mesh.span(f) {
            let at = (mesh.corners[c], f >= first_new);
            if !same(*first.entry(at).or_insert(normals[c]), normals[c]) {
                split.insert(at);
            }
        }
    }

    // The flat faces at each edge of one side, to spread from one face over those in its plane.
    let edges = |f: usize| {
        let face = mesh.face(f);
        let next = face.iter().cycle().skip(1);
        let pairs = face.iter().zip(next);
        pairs.map(move |(&a, &b)| (a.min(b), a.max(b), f >= first_new))
    };
    let mut along: HashMap<(u32, u32, bool), Vec<usize>> = HashMap::new();
    for f in (0..mesh.faces()).filter(|&f| flat[f]) {
        for edge in edges(f) {
            along.entry(edge).or_default().push(f);
        }
    }

    let mut found: Vec<bool> = (0..mesh.faces())
        .map(|f| {
            let split = |&v: &u32| split.contains(&(v, f >= first_new));
            flat[f] && mesh.face(f).iter().any(split)
        })
        .collect();
    let mut spread: Vec<usize> = (0..mesh.faces()).filter(|&f| found[f]).collect();
    while let Some(f) = spread.pop() {
        for edge in edges(f) {
            for &g in along.get(&edge).into_iter().flatten() {
                if !found[g] && near(own[f], own[g]) {
                    found[g] = true;
                    spread.push(g);
                }
            }
        }
    }
    found
}

// Where a smooth surface runs across the plane, the normals of its two sides become one. Those of a
// half lean to its own side at the open border, which mirrored as they are would show as a crease.
// The first `first_new` faces are those there were.
fn join_normals(mesh: &mut Mesh, at: usize, first_new: usize, middle: &[usize]) {
    let Some(mut normals) = mesh.normal.take() else {
        return;
    };

    let key = |a: u32, b: u32| (a.min(b), a.max(b));
    let marked = mesh
        .attributes
        .iter()
        .find(|own| own.domain == Domain::Edge && own.name == "sharp_edge");
    let sharp: HashSet<(u32, u32)> = match marked.map(|own| &own.values) {
        Some(Values::Bool(values)) => mesh
            .edges
            .iter()
            .zip(values)
            .filter(|(_, sharp)| **sharp)
            .map(|(&[a, b], _)| key(a, b))
            .collect(),
        _ => HashSet::new(),
    };
    // As in Blender, where nothing is sharp a point has one normal, also between faces that only
    // meet there.
    let all_smooth = sharp.is_empty() && !mesh.smooth.contains(&false);
    let faceted = match all_smooth {
        true => faceted(mesh, &normals, first_new),
        false => vec![false; mesh.faces()],
    };

    // The corners at each point of the plane, each with its face and the two points beside it.
    let mut at_points: HashMap<u32, Vec<(usize, usize, [u32; 2])>> =
        middle.iter().map(|&v| (v as u32, Vec::new())).collect();
    for f in 0..mesh.faces() {
        let span = mesh.span(f);
        let length = span.len();
        for k in 0..length {
            let Some(found) = at_points.get_mut(&mesh.corners[span.start + k]) else {
                continue;
            };
            let beside = [(k + length - 1) % length, (k + 1) % length];
            found.push((
                span.start + k,
                f,
                beside.map(|j| mesh.corners[span.start + j]),
            ));
        }
    }

    for (v, corners) in at_points {
        let new = |i: usize| corners[i].1 >= first_new;
        let normal = |i: usize| normals[corners[i].0];
        // Which fan each corner is of: those of one fan are one smooth surface around the point.
        let mut fan: Vec<usize> = (0..corners.len()).collect();
        let mut along: HashMap<u32, Vec<usize>> = HashMap::new();
        for (i, (_, _, beside)) in corners.iter().enumerate() {
            for &w in beside {
                along.entry(w).or_default().push(i);
            }
        }
        for (w, found) in along {
            // An edge of more than two faces is sharp.
            let [a, b] = found[..] else {
                continue;
            };
            let smooth = mesh.smooth[corners[a].1] && mesh.smooth[corners[b].1];
            // On one side two normals mean a split that a file made; across the plane they differ,
            // and only a faceted face keeps to its own side.
            let apart = match new(a) == new(b) {
                true => !same(normal(a), normal(b)),
                false => faceted[corners[a].1] || faceted[corners[b].1],
            };
            if smooth && !apart && !sharp.contains(&key(v, w)) {
                let (a, b) = (root(&mut fan, a), root(&mut fan, b));
                fan[b] = a;
            }
        }
        let mut old = (0..corners.len()).filter(|&i| !new(i));
        let first = old.next();
        let whole = all_smooth && !corners.iter().any(|&(_, f, _)| faceted[f]);
        if whole && first.is_some_and(|a| old.all(|b| same(normal(a), normal(b)))) {
            fan.fill(0);
        }

        let fan: Vec<usize> = (0..corners.len()).map(|i| root(&mut fan, i)).collect();
        let side = |of_new: bool| -> HashSet<usize> {
            let corners = (0..corners.len()).filter(|&i| new(i) == of_new);
            corners.map(|i| fan[i]).collect()
        };
        let crosses: HashSet<usize> = side(false).intersection(&side(true)).copied().collect();
        for (i, &(corner, f, _)) in corners.iter().enumerate() {
            let mut joined = normals[corner];
            joined[at] = 0.0;
            let length = joined.iter().map(|x| x * x).sum::<f32>().sqrt();
            if mesh.smooth[f] && crosses.contains(&fan[i]) && length > 1e-6 {
                normals[corner] = joined.map(|x| x / length);
            }
        }
    }
    mesh.normal = Some(normals);
}

// The edges and their values: those there were, and their twins.
fn mirror_edges(mesh: &mut Mesh, old: &Mesh, twin: &[u32]) {
    let key = |a: u32, b: u32| (a.min(b), a.max(b));
    let sides = |mesh: &Mesh| -> HashSet<(u32, u32)> {
        (0..mesh.faces())
            .flat_map(|f| {
                let face = mesh.face(f);
                let next = face.iter().cycle().skip(1);
                face.iter().zip(next).map(|(&a, &b)| key(a, b))
            })
            .collect()
    };
    let (before, now) = (sides(old), sides(mesh));

    let mut edges = Vec::new();
    let mut sources = Vec::new();
    let mut seen = HashSet::new();
    for mirrored in [false, true] {
        for (at, &[a, b]) in old.edges.iter().enumerate() {
            let [a, b] = match mirrored {
                true => [twin[a as usize], twin[b as usize]],
                false => [a, b],
            };
            // An edge of a face that is gone goes with it; a loose one stays.
            let loose = !before.contains(&key(old.edges[at][0], old.edges[at][1]));
            if (loose || now.contains(&key(a, b))) && seen.insert(key(a, b)) {
                edges.push([a, b]);
                sources.push(vec![(at as u32, 1.0)]);
            }
        }
    }

    let attributes = old.attributes.iter().filter(|a| a.domain == Domain::Edge);
    for attribute in attributes {
        let values = mixed_values(&attribute.values, attribute.width, &sources, attribute.mix);
        if let Some(own) = mesh
            .attributes
            .iter_mut()
            .find(|own| own.domain == Domain::Edge && own.name == attribute.name)
        {
            *own = Attribute {
                values,
                name: attribute.name.clone(),
                ..*attribute
            };
        }
    }
    mesh.edges = edges;
}
