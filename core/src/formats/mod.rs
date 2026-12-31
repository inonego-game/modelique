/* BLOCK_HEADER_BEGIN =======================================================================
File    : mod.rs
Updated : 2026-12-31

# Description
What the file formats have in common: which formats there are, the turn between axes, the cutting of
faces into triangles, the values that a changed mesh takes over from the file it came from, and the
comparison of a written file with what it was to hold.

# Notes and constraints
Inside the program Z is up, lengths are metres, and (0, 0) of a UV is its top left with v running
down. Each reader turns its file into that and each writer turns it back.

A vertex colour of real numbers is amounts of light (linear), one of bytes is sRGB encoded, as
Blender's byte colour is; alpha is a plain fraction in both. A .glb holds linear numbers, an .obj and
a .ply sRGB ones whatever their type, a .blend what the model does.
========================================================================= BLOCK_HEADER_END */

// ============================================================
/// Meshes as arrays in an .npz.
// ============================================================
pub mod arrays;

// ============================================================
/// .blend, through Blender run without a window.
// ============================================================
pub mod blend;

// ============================================================
/// Reading .glb and .gltf.
// ============================================================
pub mod glb;

// ============================================================
/// Writing .glb.
// ============================================================
pub mod glb_write;

// ============================================================
/// .obj.
// ============================================================
pub mod obj;

// ============================================================
/// .ply, which is only read.
// ============================================================
pub mod ply;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use crate::carry::{Change, Lost, Origin, carried};
use crate::mesh::{Attribute, Domain, Mesh, Values};
use crate::model::{Model, Part, Place, Up};
use crate::vec3::{add, cross, dot, sub};

// ============================================================
/// A kind of file that models are read from or written to.
// ============================================================
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    // ------------------------------------------------------------
    /// Blender's own files.
    // ------------------------------------------------------------
    Blend,

    // ------------------------------------------------------------
    /// glTF in one binary file.
    // ------------------------------------------------------------
    Glb,

    // ------------------------------------------------------------
    /// glTF as text with its data beside it; read only.
    // ------------------------------------------------------------
    Gltf,

    // ------------------------------------------------------------
    /// Wavefront OBJ.
    // ------------------------------------------------------------
    Obj,

    // ------------------------------------------------------------
    /// Stanford PLY; read only.
    // ------------------------------------------------------------
    Ply,

    // ------------------------------------------------------------
    /// Plain arrays, as a program writes them.
    // ------------------------------------------------------------
    Npz,
}

// ============================================================
/// How a file is to be read.
// ============================================================
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Options {
    // ------------------------------------------------------------
    /// What one unit of the file is in metres.
    // ------------------------------------------------------------
    pub scale: f64,

    // ------------------------------------------------------------
    /// Which way is up in a file that does not say it.
    // ------------------------------------------------------------
    pub up: Option<Up>,
}

// ============================================================
/// What a reader found in a file.
// ============================================================
#[derive(Debug, Default)]
pub struct Reading {
    // ----------------------------------------------------------------------
    /// The parts with everything the file has of them, in an order that
    /// is the same each time the same file is read.
    // ----------------------------------------------------------------------
    pub model: Model,

    // ------------------------------------------------------------
    /// What was not taken over.
    // ------------------------------------------------------------
    pub notes: Vec<String>,
}

// ================================================================================
/// What a part became, compared with the part of the file it came from.
// ================================================================================
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Degree {
    // ------------------------------------------------------------
    /// Nothing that a file holds is different.
    // ------------------------------------------------------------
    Same,

    // ------------------------------------------------------------
    /// Only places of points and shape keys are different.
    // ------------------------------------------------------------
    Points,

    // ------------------------------------------------------------
    /// Faces or what hangs on them are different.
    // ------------------------------------------------------------
    Mesh,
}

// ================================================================================
/// What a file is to hold after a write, for comparing it with what is read
/// back.
// ================================================================================
#[derive(Clone, Copy, Debug)]
pub struct Kept {
    // ------------------------------------------------------------
    /// How many UV sets the format holds.
    // ------------------------------------------------------------
    pub uvs: usize,

    // ------------------------------------------------------------
    /// Whether it holds weights.
    // ------------------------------------------------------------
    pub weights: bool,

    // ------------------------------------------------------------
    /// Whether it holds shape keys.
    // ------------------------------------------------------------
    pub shapes: bool,
}

impl Format {
    // ------------------------------------------------------------
    /// The format of a file, by how its name ends.
    // ------------------------------------------------------------
    pub fn of(path: &Path) -> Result<Format, String> {
        let ending = path.extension().and_then(|ending| ending.to_str());
        match ending.map(str::to_ascii_lowercase).as_deref() {
            Some("blend") => Ok(Format::Blend),
            Some("glb") => Ok(Format::Glb),
            Some("gltf") => Ok(Format::Gltf),
            Some("obj") => Ok(Format::Obj),
            Some("ply") => Ok(Format::Ply),
            Some("npz") => Ok(Format::Npz),
            Some("fbx" | "usd" | "usda" | "usdc" | "usdz") => {
                Err(format!("{}: FBX and USD are not handled", path.display()))
            }
            _ => Err(format!(
                "{}: not a .blend, .glb, .gltf, .obj, .ply or .npz file",
                path.display()
            )),
        }
    }
}

// region: axes

// ------------------------------------------------------------
/// A place or direction of a Y-up file, with Z up.
// ------------------------------------------------------------
pub fn z_up<T: Copy + std::ops::Neg<Output = T>>(p: [T; 3]) -> [T; 3] {
    [p[0], -p[2], p[1]]
}

// ------------------------------------------------------------
/// The way back.
// ------------------------------------------------------------
pub fn y_up<T: Copy + std::ops::Neg<Output = T>>(p: [T; 3]) -> [T; 3] {
    [p[0], p[2], -p[1]]
}

// endregion: axes

// region: faces

// --------------------------------------------------------------------------------
/// The triangles of a face, as places within the face, as it is shown and
/// written: a quad is cut from its first corner, or the other way where it
/// would fold like that, and a larger face ear by ear.
// --------------------------------------------------------------------------------
pub fn triangles(co: &[[f64; 3]], face: &[u32]) -> Vec<[usize; 3]> {
    cut(face.len(), |i| co[face[i] as usize], false)
}

// --------------------------------------------------------------------------------
/// The same for a face that is measured: a quad is cut along its shorter
/// diagonal and a larger face from its first corner to all others. A quad
/// that is merely bent keeps that diagonal; only where it leaves the outline
/// or a triangle without area, as in a dented face, is it cut the other way.
/// A larger face is then cut as `triangles` does.
// --------------------------------------------------------------------------------
pub fn measured_triangles(co: &[[f64; 3]], face: &[usize]) -> Vec<[usize; 3]> {
    cut(face.len(), |i| co[face[i]], true)
}

// The triangles of a face of `count` corners, `at` giving where each is.
fn cut(count: usize, at: impl Fn(usize) -> [f64; 3], measured: bool) -> Vec<[usize; 3]> {
    let turn = |a: usize, b: usize, c: usize| cross(sub(at(b), at(a)), sub(at(c), at(a)));
    match count {
        0..3 => Vec::new(),
        3 => vec![[0, 1, 2]],
        4 => {
            // Both triangles of a cut have area and face the same way.
            let good = |a: [f64; 3], b: [f64; 3]| dot(a, b) > 1e-9 * (dot(a, a) + dot(b, b));
            let length = |a: usize, b: usize| dot(sub(at(b), at(a)), sub(at(b), at(a)));
            let (first, second) = (turn(0, 1, 2), turn(0, 2, 3));
            let (keeps, crosses) = (good(first, second), good(turn(0, 1, 3), turn(1, 2, 3)));
            // A triangle within the outline faces the way of the whole face; that of a bent one does too.
            let normal = cross(sub(at(2), at(0)), sub(at(3), at(1)));
            let inside = |a: [f64; 3]| dot(a, normal) > 1e-9 * dot(normal, normal);
            let other = match measured {
                false => !keeps && (crosses || dot(first, second) < 0.0),
                // The shorter diagonal, unless it leaves the outline and the other one will do.
                true => match length(1, 3) < length(0, 2) {
                    true => !keeps || inside(turn(0, 1, 3)) && inside(turn(1, 2, 3)),
                    false => crosses && !(inside(first) && inside(second)),
                },
            };
            match other {
                true => vec![[0, 1, 3], [1, 2, 3]],
                false => vec![[0, 1, 2], [0, 2, 3]],
            }
        }
        _ => {
            let mut normal = [0.0; 3];
            // Counted from the first corner: far from the origin, products of the places themselves lose a small
            // face in their rounding.
            for i in 0..count {
                let (a, b) = (sub(at(i), at(0)), sub(at((i + 1) % count), at(0)));
                normal = add(normal, cross(a, b));
            }
            // A corner on a straight side gives a triangle without area.
            let turned = |a: usize, b: usize, c: usize| {
                dot(turn(a, b, c), normal) > 1e-9 * dot(normal, normal)
            };

            if measured && (1..count - 1).all(|i| turned(0, i, i + 1)) {
                return (1..count - 1).map(|i| [0, i, i + 1]).collect();
            }

            let mut left: Vec<usize> = (0..count).collect();
            let mut out = Vec::new();
            while left.len() > 3 {
                let n = left.len();
                let corner = |k: usize| (left[(k + n - 1) % n], left[k], left[(k + 1) % n]);
                let ear = (0..n).find(|&k| {
                    let (a, b, c) = corner(k);
                    let inside = |p: usize| {
                        let side = |u: usize, v: usize| {
                            dot(cross(sub(at(v), at(u)), sub(at(p), at(u))), normal)
                        };
                        side(a, b) >= 0.0 && side(b, c) >= 0.0 && side(c, a) >= 0.0
                    };
                    let others = left.iter().filter(|&&p| p != a && p != b && p != c);
                    turned(a, b, c) && !others.copied().any(inside)
                });

                // A face that crosses itself has no ear; any cut is as good then.
                let k = ear.unwrap_or(0);
                let (a, b, c) = corner(k);
                out.push([a, b, c]);
                left.remove(k);
            }
            out.push([left[0], left[1], left[2]]);
            out
        }
    }
}

pub(crate) fn normalized(a: [f64; 3]) -> [f64; 3] {
    let length = dot(a, a).sqrt();
    match length > 0.0 {
        true => a.map(|x| x / length),
        false => a,
    }
}

// endregion: faces

// region: places

// ----------------------------------------------------------------------
/// A point of a part, where it is in the world: its own place and
/// those of the parts above it applied.
// ----------------------------------------------------------------------
pub fn in_world(model: &Model, part: &Part, point: [f64; 3]) -> [f64; 3] {
    let mut out = point;
    let mut now = Some(part);
    for _ in 0..model.parts.len() {
        let Some(part) = now else { break };
        out = placed(&part.place, out);
        now = part.parent.and_then(|id| model.part(id));
    }
    out
}

fn placed(place: &Place, p: [f64; 3]) -> [f64; 3] {
    let scaled = [0, 1, 2].map(|i| p[i] * place.scale[i]);
    let [x, y, z, w] = place.rotation;
    let q = [x, y, z];
    let twice = cross(q, scaled).map(|x| 2.0 * x);
    let turned = add(add(scaled, twice.map(|x| w * x)), cross(q, twice));
    add(turned, place.translation)
}

// ----------------------------------------------------------------------
/// Where the axes of a part point in the world, with their lengths.
// ----------------------------------------------------------------------
pub(crate) fn axes(model: &Model, part: &Part) -> [[f64; 3]; 3] {
    let origin = in_world(model, part, [0.0; 3]);
    [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        .map(|axis| sub(in_world(model, part, axis), origin))
}

// --------------------------------------------------------------------------------
/// Whether a part stands mirrored, so that its faces are seen from the
/// other side.
// --------------------------------------------------------------------------------
pub(crate) fn mirrored(model: &Model, part: &Part) -> bool {
    let [x, y, z] = axes(model, part);
    let lengths = [x, y, z].map(|axis| dot(axis, axis).sqrt());
    let longest = lengths.into_iter().fold(0.0, f64::max);
    // A flattened part has no other side: the sign that rounding leaves of its volume says nothing.
    let size: f64 = lengths
        .map(|length| length.max(longest * 1e-6))
        .into_iter()
        .product();
    dot(x, cross(y, z)) < -1e-9 * size
}

// ================================================================================
/// The names that parts have, for giving each new one a name of its own.
// ================================================================================
#[derive(Default)]
pub(crate) struct Names {
    taken: HashSet<String>,

    // ------------------------------------------------------------
    /// The number to try next after a name that was taken.
    // ------------------------------------------------------------
    next: HashMap<String, usize>,
}

impl Names {
    // ------------------------------------------------------------
    /// The names of the parts of a model.
    // ------------------------------------------------------------
    pub fn of(model: &Model) -> Names {
        Names {
            taken: model.parts.iter().map(|part| part.name.clone()).collect(),
            next: HashMap::new(),
        }
    }

    // ------------------------------------------------------------
    /// The wanted name, with a number where it is taken.
    // ------------------------------------------------------------
    pub fn free(&mut self, wanted: &str) -> String {
        let wanted = if wanted.is_empty() { "part" } else { wanted };
        let mut name = wanted.to_string();
        while !self.taken.insert(name.clone()) {
            let number = self.next.entry(wanted.into()).or_insert(1);
            name = format!("{wanted}.{number:03}");
            *number += 1;
        }
        name
    }
}

// endregion: places

// region: values from the file

// ----------------------------------------------------------------------
/// The part as it is now, with what only the file it came from holds
/// moved onto it by its origin table. What the part holds itself
/// stays as it is. Also returns what did not come along.
// ----------------------------------------------------------------------
pub fn filled(part: &Part, source: &Mesh) -> Result<(Mesh, Vec<Lost>), String> {
    let own = &part.mesh;
    let Some(origin) = &part.origin else {
        return Ok((own.clone(), Vec::new()));
    };

    let mut used = HashSet::new();
    let keeps_points = origin
        .points
        .iter()
        .map(|shares| match shares[..] {
            [(from, _)] if used.insert(from) => Some(from),
            _ => None,
        })
        .collect();
    let change = Change {
        co: own.co.clone(),
        faces: (0..own.faces())
            .map(|face| own.face(face).to_vec())
            .collect(),
        keeps_points,
        keeps_faces: vec![None; own.faces()],
        origin: origin.clone(),
    };
    let (mut out, lost) = carried(source, &change)
        .map_err(|e| format!("part {} does not fit its file any more: {e}", part.name))?;

    let carried_edges = std::mem::replace(&mut out.edges, own.edges.clone());
    let key = |[a, b]: [u32; 2]| (a.min(b), a.max(b));
    let at: HashMap<_, _> = carried_edges.iter().map(|&e| key(e)).zip(0..).collect();
    let mut attributes = own.attributes.clone();
    for mut attribute in std::mem::take(&mut out.attributes) {
        if own.attributes.iter().any(|a| a.name == attribute.name) {
            continue;
        }
        if attribute.domain == Domain::Edge {
            attribute.values =
                reordered(&attribute, &own.edges, |edge| at.get(&key(edge)).copied());
        }
        attributes.push(attribute);
    }

    out.attributes = attributes;
    out.point_id = own.point_id.clone();
    out.face_id = own.face_id.clone();
    out.slot = own.slot.clone();
    out.smooth = own.smooth.clone();
    for uv in &own.uvs {
        match out.uvs.iter_mut().find(|other| other.name == uv.name) {
            Some(other) => *other = uv.clone(),
            None => out.uvs.push(uv.clone()),
        }
    }
    for shape in &own.shapes {
        match out.shapes.iter_mut().find(|other| other.name == shape.name) {
            Some(other) => *other = shape.clone(),
            None => out.shapes.push(shape.clone()),
        }
    }
    match &own.normal {
        Some(normal) => out.normal = Some(normal.clone()),
        None => turn_normals(&mut out, source, origin),
    }
    if own.weights.is_some() {
        out.weights = own.weights.clone();
    }
    Ok((out, lost))
}

// --------------------------------------------------------------------------------
/// Turn the normals that came from the file as the surface turned at their
/// points since. Corners that shared a point and a normal turn together;
/// where nothing moved, the numbers stay as they are.
// --------------------------------------------------------------------------------
pub fn turn_normals(mesh: &mut Mesh, source: &Mesh, origin: &Origin) {
    if mesh.normal.is_none() {
        return;
    }

    let before: Vec<[f64; 3]> = origin
        .points
        .iter()
        .zip(&mesh.co)
        .map(|(shares, &now)| {
            let all: f64 = shares.iter().map(|share| share.1).sum();
            match shares[..] {
                [] => now,
                [(only, _)] => source.co[only as usize],
                _ => shares.iter().fold([0.0; 3], |sum, &(from, share)| {
                    add(sum, source.co[from as usize].map(|x| x * share / all))
                }),
            }
        })
        .collect();
    let Some(normals) = mesh.normal.take() else {
        return;
    };

    let key = |mesh: &Mesh, corner: usize, n: [f32; 3]| (mesh.corners[corner], n.map(f32::to_bits));
    let mut sums: HashMap<_, [[f64; 3]; 4]> = HashMap::new();
    for face in 0..mesh.faces() {
        let span = mesh.span(face);
        for triangle in triangles(&mesh.co, mesh.face(face)) {
            let points = triangle.map(|k| mesh.corners[span.start + k] as usize);
            let turned = [points.map(|p| before[p]), points.map(|p| mesh.co[p])]
                .map(|[a, b, c]| cross(sub(b, a), sub(c, a)));
            let edge = sub(before[points[1]], before[points[0]]);
            let moved = sub(mesh.co[points[1]], mesh.co[points[0]]);
            for k in triangle {
                let corner = span.start + k;
                let sum = sums
                    .entry(key(mesh, corner, normals[corner]))
                    .or_insert([[0.0; 3], [0.0; 3], edge, moved]);
                (sum[0], sum[1]) = (add(sum[0], turned[0]), add(sum[1], turned[1]));
            }
        }
    }

    let out = normals
        .iter()
        .enumerate()
        .map(|(corner, &normal)| {
            let Some(&[then, now, edge, moved]) = sums.get(&key(mesh, corner, normal)) else {
                return normal;
            };

            let (a, b) = (normalized(then), normalized(now));
            let (mut axis, mut w) = (cross(a, b), 1.0 + dot(a, b));
            if w < 1e-9 {
                // Turned right round: of all the axes across the face, the one that takes an edge where it went.
                let both = add(edge, moved);
                let across = sub(both, a.map(|x| x * dot(a, both)));
                // An edge without length says nothing; any axis across the face does then.
                let others = [edge, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]].map(|e| cross(a, e));
                axis = std::iter::once(across)
                    .filter(|&u| dot(u, u) > 1e-12 * dot(edge, edge))
                    .chain(others)
                    .find(|&u| dot(u, u) > 0.0)
                    .map_or(across, normalized);
                w = 0.0;
            } else if dot(axis, axis) < 1e-12 {
                return normal;
            }

            let length = (dot(axis, axis) + w * w).sqrt();
            let q = axis.map(|x| x / length);
            let v = normal.map(f64::from);
            let twice = cross(q, v).map(|x| 2.0 * x);
            let turned = add(add(v, twice.map(|x| w / length * x)), cross(q, twice));
            normalized(turned).map(|x| x as f32)
        })
        .collect();
    mesh.normal = Some(out);
}

// --------------------------------------------------------------------------------
/// The values of an edge attribute in the order of another edge list; zero
/// where an edge was not there.
// --------------------------------------------------------------------------------
fn reordered(
    attribute: &Attribute,
    edges: &[[u32; 2]],
    at: impl Fn([u32; 2]) -> Option<usize>,
) -> Values {
    fn rows<T: Copy + Default>(values: &[T], width: usize, rows: &[Option<usize>]) -> Vec<T> {
        rows.iter()
            .flat_map(|row| {
                (0..width).map(move |i| row.map_or_else(T::default, |row| values[row * width + i]))
            })
            .collect()
    }

    let found: Vec<Option<usize>> = edges.iter().map(|&edge| at(edge)).collect();
    let width = attribute.width;
    match &attribute.values {
        Values::F32(values) => Values::F32(rows(values, width, &found)),
        Values::U8(values) => Values::U8(rows(values, width, &found)),
        Values::U16(values) => Values::U16(rows(values, width, &found)),
        Values::U32(values) => Values::U32(rows(values, width, &found)),
        Values::Bool(values) => Values::Bool(rows(values, width, &found)),
    }
}

// --------------------------------------------------------------------------------
/// Every part with the values of the file it was opened from; parts
/// that were not opened from it are as they are. Returns the model and
/// what was lost, by part.
// --------------------------------------------------------------------------------
pub fn filled_model(model: &Model, source: &Model) -> Result<(Model, Vec<String>), String> {
    let mut out = model.clone();
    let mut notes = Vec::new();
    for part in &mut out.parts {
        if part.origin.is_none() {
            continue;
        }

        let from = source
            .part(part.id())
            .ok_or_else(|| format!("part {} is not in the file it was opened from", part.name))?;
        let (mesh, lost) = filled(part, &from.mesh)?;
        notes.extend(lost.iter().map(|lost| format!("{}: {lost}", part.name)));
        part.mesh = mesh;
    }
    Ok((out, notes))
}

// ------------------------------------------------------------
/// How far a filled mesh is from the mesh of the file.
// ------------------------------------------------------------
pub fn degree(now: &Mesh, then: &Mesh) -> Degree {
    let faces = now.co.len() == then.co.len()
        && now.corners == then.corners
        && now.ends == then.ends
        && now.slot == then.slot
        && now.smooth == then.smooth
        && now.uvs == then.uvs
        && now.weights == then.weights
        && now.attributes.len() == then.attributes.len()
        && now.attributes.iter().all(|a| then.attributes.contains(a))
        && now.shapes.len() == then.shapes.len()
        && now
            .shapes
            .iter()
            .zip(&then.shapes)
            .all(|(a, b)| a.name == b.name);
    match (faces, now.co == then.co && now.shapes == then.shapes) {
        (false, _) => Degree::Mesh,
        (true, false) => Degree::Points,
        (true, true) => Degree::Same,
    }
}

// endregion: values from the file

// region: comparison

// ----------------------------------------------------------------------
/// Whether what was read back holds the surface that was to be
/// written: every corner of every triangle with its place, UVs,
/// weights and shape keys. The first difference is the error.
// ----------------------------------------------------------------------
pub fn compare(want: &Model, got: &Model, kept: Kept) -> Result<(), String> {
    let size = want
        .parts
        .iter()
        .flat_map(|part| {
            let world = |&point: &[f64; 3]| in_world(want, part, point);
            part.mesh.co.iter().map(world)
        })
        .flatten()
        .fold(1.0f64, |size, x| size.max(x.abs()));
    let near = size * 1e-5;

    for part in want.parts.iter().filter(|part| part.mesh.faces() > 0) {
        let fail = |what: String| Err(format!("part {}: {what}", part.name));
        let Some(other) = got.part_named(&part.name) else {
            return fail("it is not in the written file".into());
        };

        // A .glb keeps the faces of each material together, so what it was given may come back in that order.
        let as_is: Vec<usize> = (0..part.mesh.faces()).collect();
        let mut by_slot = as_is.clone();
        by_slot.sort_by_key(|&face| part.mesh.slot.get(face).copied());
        let read_order: Vec<usize> = (0..other.mesh.faces()).collect();

        let in_order = |order: &[usize]| -> Result<(), String> {
            // Where the faces came back as they were, their corners are compared; else those of their triangles.
            let sizes = |mesh: &Mesh, order: &[usize]| -> Vec<usize> {
                order.iter().map(|&face| mesh.span(face).len()).collect()
            };
            let whole = sizes(&part.mesh, order) == sizes(&other.mesh, &read_order);
            // A file without places of parts has a mirrored part with its faces turned round.
            let turned = mirrored(want, part) != mirrored(got, other);
            let a = corners(&part.mesh, whole, order, turned);
            let b = corners(&other.mesh, whole, &read_order, false);
            if a.len() != b.len() {
                return fail(format!(
                    "{} corners were written, {} read back",
                    a.len(),
                    b.len()
                ));
            }

            let weights = |mesh: &Mesh, point: usize| {
                let mut out = BTreeMap::new();
                if let Some(weights) = &mesh.weights {
                    for i in point * weights.width..(point + 1) * weights.width {
                        if weights.joints[i] >= 0 && weights.weights[i] > 1e-6 {
                            let group = weights.groups[weights.joints[i] as usize].clone();
                            *out.entry(group).or_insert(0.0) += weights.weights[i];
                        }
                    }
                }
                out
            };
            let shapes = |mesh: &Mesh| {
                mesh.shapes
                    .iter()
                    .map(|shape| {
                        let moved: HashMap<u32, [f32; 3]> = shape
                            .at
                            .iter()
                            .copied()
                            .zip(shape.delta.iter().copied())
                            .collect();
                        (shape.name.clone(), moved)
                    })
                    .collect::<BTreeMap<_, _>>()
            };
            let (own_shapes, read_shapes) = (shapes(&part.mesh), shapes(&other.mesh));
            if kept.shapes && own_shapes.len() != read_shapes.len() {
                return fail("the number of shape keys differs".into());
            }

            for shape in part.mesh.shapes.iter().filter(|_| kept.shapes) {
                let read = other.mesh.shapes.iter().find(|s| s.name == shape.name);
                if let Some(read) = read.filter(|read| (read.value - shape.value).abs() > 1e-5) {
                    let (name, u, v) = (&shape.name, shape.value, read.value);
                    return fail(format!("shape key {name} has the value {v} instead of {u}"));
                }
            }

            let sets = part.mesh.uvs.len().min(kept.uvs);
            if other.mesh.uvs.len() < sets {
                return fail("a UV set is missing".into());
            }

            for (&(point, corner), &(found, at)) in a.iter().zip(&b) {
                // Where a point stands in the world, so that a part placed wrongly is found too.
                let p = in_world(want, part, part.mesh.co[point]);
                let q = in_world(got, other, other.mesh.co[found]);
                if (0..3).any(|i| (p[i] - q[i]).abs() > near) {
                    return fail(format!("a point is at {q:?} instead of {p:?}"));
                }
                for set in 0..sets {
                    let (u, v) = (part.mesh.uvs[set].at[corner], other.mesh.uvs[set].at[at]);
                    if (u[0] - v[0]).abs() > 1e-5 || (u[1] - v[1]).abs() > 1e-5 {
                        return fail(format!("a UV is {v:?} instead of {u:?}"));
                    }
                }
                if kept.weights {
                    let (u, v) = (weights(&part.mesh, point), weights(&other.mesh, found));
                    let same = u.keys().eq(v.keys())
                        && u.values()
                            .zip(v.values())
                            .all(|(a, b)| (a - b).abs() < 1e-4);
                    if !same {
                        return fail(format!("weights are {v:?} instead of {u:?}"));
                    }
                }
                if kept.shapes {
                    for (name, moved) in &own_shapes {
                        let Some(read) = read_shapes.get(name) else {
                            return fail(format!("the shape key {name} is missing"));
                        };
                        let u = moved.get(&(point as u32)).copied().unwrap_or_default();
                        let v = read.get(&(found as u32)).copied().unwrap_or_default();
                        if (0..3).any(|i| f64::from((u[i] - v[i]).abs()) > near) {
                            return fail(format!(
                                "shape key {name} moves by {v:?} instead of {u:?}"
                            ));
                        }
                    }
                }
            }
            Ok(())
        };
        in_order(&as_is).or_else(|first| in_order(&by_slot).map_err(|_| first))?;
    }
    Ok(())
}

// --------------------------------------------------------------------------------
/// The point and the corner of every corner of the faces in an order: of the
/// faces as they are, or of their triangles. Turned round, each face goes
/// the other way from its first corner.
// --------------------------------------------------------------------------------
fn corners(mesh: &Mesh, whole: bool, order: &[usize], turned: bool) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    for &face in order {
        let mut at: Vec<usize> = mesh.span(face).collect();
        if turned {
            at[1..].reverse();
        }
        let points: Vec<u32> = at.iter().map(|&corner| mesh.corners[corner]).collect();
        let pair = |k: usize| (points[k] as usize, at[k]);
        match whole {
            true => out.extend((0..at.len()).map(pair)),
            false => out.extend(triangles(&mesh.co, &points).into_iter().flatten().map(pair)),
        }
    }
    out
}

// endregion: comparison
