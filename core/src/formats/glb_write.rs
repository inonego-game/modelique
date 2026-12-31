/* BLOCK_HEADER_BEGIN =======================================================================
File    : glb_write.rs
Updated : 2026-12-31

# Description
Writing .glb files: putting changed meshes into a file that was read, and making a new file of a
model.

# Notes and constraints
Saving changes only the meshes that changed; all else in the file stays, also what is not understood.
No material, texture or node is given another number. New data goes behind the old; an accessor is
never written over, as others may use it. A mesh that came without normals and has smooth faces gets
them worked out, as glTF shows a mesh without any as flat.
========================================================================= BLOCK_HEADER_END */

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};

use gltf::Document;
use serde_json::{Map, Value, json};

use super::glb::{Glb, MeshMap, Shear, accessor, list, worlds};
use super::{Degree, add, cross, degree, dot, normalized, sub, triangles, y_up};
use crate::mesh::{Domain, Mesh, Values};
use crate::model::{Model, Part};
use crate::srgb::byte_to_linear;

const FLOAT: u64 = 5126;
const UNSIGNED_SHORT: u64 = 5123;
const UNSIGNED_INT: u64 = 5125;

// ------------------------------------------------------------
/// What a buffer view holds, for the graphics card.
// ------------------------------------------------------------
const VERTICES: u64 = 34962;
const INDICES: u64 = 34963;

// ------------------------------------------------------------
/// What a changed part puts into its mesh; None as it was read.
// ------------------------------------------------------------
type Held = Option<(Mesh, Option<Shear>)>;

// region: saving

// --------------------------------------------------------------------------------
/// The bytes of the file with the meshes of `now` in the place of those
/// that were read as `then`. `scale` is what one unit of the file was
/// taken to be in metres. Returns them and what did not come along.
// --------------------------------------------------------------------------------
pub fn save(
    file: Glb,
    original: &[u8],
    then: &Model,
    now: &Model,
    scale: f64,
) -> Result<(Vec<u8>, Vec<String>), String> {
    let Glb {
        json,
        document,
        binary,
        maps,
    } = file;
    let mut out = Writer {
        json: json.clone(),
        document,
        binary,
        notes: BTreeSet::new(),
    };

    let mut touched = HashSet::new();
    for (id, map) in maps.iter().enumerate() {
        let Some(map) = map else { continue };
        let (old, new) = meshes(then, now, id as u32)?;
        if degree(new, old) != Degree::Same {
            touched.insert(map.mesh);
        }
    }

    // Parts that had one mesh between them: each that became something else than the first gets its own.
    let mut used: HashMap<usize, Vec<(usize, Held)>> = HashMap::new();
    let mut changed = false;
    for (id, map) in maps.iter().enumerate() {
        let Some(map) = map.as_ref().filter(|map| touched.contains(&map.mesh)) else {
            continue;
        };
        let (old, new) = meshes(then, now, id as u32)?;
        let made = degree(new, old);
        // Unchanged parts all hold the mesh of the file; others share one where the same numbers go into it.
        let holds = (made != Degree::Same).then(|| {
            // A save writes no default weights into a mesh and each node keeps its own, so they do not part the two.
            let mut numbers = new.clone();
            numbers
                .shapes
                .iter_mut()
                .for_each(|shape| shape.value = 0.0);
            (numbers, map.shear)
        });
        let earlier = used.entry(map.mesh).or_default();
        let target = match earlier.iter().find(|(_, other)| *other == holds) {
            Some(&(target, _)) => {
                out.json["nodes"][map.node]["mesh"] = json!(target);
                continue;
            }
            None if earlier.is_empty() => map.mesh,
            None => {
                // From the mesh as it was read: the first may have been written over by now.
                let mut copy = json["meshes"][map.mesh].clone();
                copy["name"] = json!(now.part(id as u32).map_or("part", |part| &part.name));
                let target = push(&mut out.json, "meshes", copy);
                out.json["nodes"][map.node]["mesh"] = json!(target);
                changed = true;
                target
            }
        };
        earlier.push((target, holds));
        if made == Degree::Same {
            continue;
        }

        changed = true;
        match made {
            Degree::Points if out.even_targets(target, map, new) => {
                out.move_points(target, map, old, new, scale)?;
            }
            _ => out.replace_mesh(target, map, new, scale)?,
        }
    }

    for part in now
        .parts
        .iter()
        .filter(|part| then.part(part.id()).is_none())
    {
        out.add_node(part, scale)?;
        changed = true;
    }

    if changed {
        out.note_left_behind(original);
    }
    match changed {
        true => Ok((out.bytes()?, out.notes.into_iter().collect())),
        false => Ok((original.to_vec(), Vec::new())),
    }
}

fn meshes<'a>(then: &'a Model, now: &'a Model, id: u32) -> Result<(&'a Mesh, &'a Mesh), String> {
    let old = then.part(id).ok_or("a part of the file is missing")?;
    let new = now
        .part(id)
        .ok_or_else(|| format!("part {} of the file is no longer in the model", old.name))?;
    Ok((&old.mesh, &new.mesh))
}

// endregion: saving

// region: a new file

// --------------------------------------------------------------------------------
/// A new file of the model, with Y up as glTF has it. Returns the bytes
/// and what the format does not hold.
// --------------------------------------------------------------------------------
pub fn export(model: &Model) -> Result<(Vec<u8>, Vec<String>), String> {
    let mut out = Writer {
        json: json!({
            "asset": {"version": "2.0", "generator": "modelique"},
            "scene": 0,
            "scenes": [{"nodes": []}],
            "nodes": [],
        }),
        binary: Vec::new(),
        document: Document::from_json_without_validation(Default::default()),
        notes: BTreeSet::new(),
    };

    for part in &model.parts {
        if part.mesh.faces() == 0 && !part.mesh.co.is_empty() {
            out.notes.insert(format!(
                "part {} has no faces; its points and edges are not written",
                part.name
            ));
        }
    }

    let mut materials: Vec<&str> = Vec::new();
    let mut skins: Vec<(usize, &[String])> = Vec::new();
    for (at, part) in model.parts.iter().enumerate() {
        let slots: Vec<Option<usize>> = part
            .materials
            .iter()
            .map(|name| {
                Some(match materials.iter().position(|known| known == name) {
                    Some(at) => at,
                    None => {
                        materials.push(name);
                        materials.len() - 1
                    }
                })
            })
            .collect();
        let mut node = out.node(part, &slots, 1.0)?;
        let joints = part.mesh.weights.as_ref().map(|weights| &weights.groups);
        if let Some(groups) = joints.filter(|groups| !groups.is_empty() && part.mesh.faces() > 0) {
            node["skin"] = json!(skins.len());
            // The node of a part has the number of the part.
            skins.push((at, groups.as_slice()));
            out.notes
                .insert("bones are written without their places, all at the origin".into());
        }
        push(&mut out.json, "nodes", node);
    }

    hang(&mut out.json, &model.parts);
    // The joints stand behind the nodes of the parts. Viewers do not move a skinned mesh by its node, so the
    // bones, which are all at the origin, are bound to hold it where the node stands.
    let worlds = worlds(&out.json)?;
    for (node, groups) in skins {
        let world: Vec<f32> = worlds[node].iter().map(|&x| x as f32).collect();
        let binds = world.repeat(groups.len());
        let binds = out.matrices(&binds);
        let joints: Vec<usize> = groups
            .iter()
            .map(|name| {
                let node = push(&mut out.json, "nodes", json!({"name": name}));
                if let Some(roots) = out.json["scenes"][0]["nodes"].as_array_mut() {
                    roots.push(json!(node));
                }
                node
            })
            .collect();
        push(
            &mut out.json,
            "skins",
            json!({"joints": joints, "inverseBindMatrices": binds}),
        );
    }
    if !materials.is_empty() {
        out.json["materials"] = materials.iter().map(|name| json!({"name": name})).collect();
        out.notes
            .insert("materials carry their names only, not their looks".into());
    }
    Ok((out.bytes()?, out.notes.into_iter().collect()))
}

// ----------------------------------------------------------------------
/// Put each node under the node of its parent, or into the scene.
// ----------------------------------------------------------------------
fn hang(json: &mut Value, parts: &[Part]) {
    let mut roots = Vec::new();
    let mut children: HashMap<usize, Vec<usize>> = HashMap::new();
    for (at, part) in parts.iter().enumerate() {
        match part
            .parent
            .and_then(|id| parts.iter().position(|other| other.id() == id))
        {
            Some(above) => children.entry(above).or_default().push(at),
            None => roots.push(at),
        }
    }
    for (above, below) in children {
        json["nodes"][above]["children"] = json!(below);
    }
    json["scenes"][0]["nodes"] = json!(roots);
}

// endregion: a new file

// ============================================================
/// What goes into the primitives of one mesh.
// ============================================================
struct Form<'a> {
    // ------------------------------------------------------------
    /// The material of the file for each slot.
    // ------------------------------------------------------------
    slots: &'a [Option<usize>],

    // ----------------------------------------------------------------------
    /// The primitive of the file that each new one is made after.
    // ----------------------------------------------------------------------
    templates: &'a [(Option<usize>, Value)],

    // --------------------------------------------------------------------------------
    /// The names of the joints of the skin, in its order; None without one.
    // --------------------------------------------------------------------------------
    joints: Option<&'a [String]>,

    // ------------------------------------------------------------
    /// Whether the numbers of the points are written.
    // ------------------------------------------------------------
    numbered: bool,
    scale: f64,

    // ------------------------------------------------------------
    /// The shear to take out of the points again.
    // ------------------------------------------------------------
    shear: Option<Shear>,
}

// ----------------------------------------------------------------------
/// A point or a move of a part, as the file holds it.
// ----------------------------------------------------------------------
fn in_file(p: [f64; 3], scale: f64, shear: Option<Shear>) -> [f32; 3] {
    let p = y_up(p).map(|x| x / scale);
    shear.map_or(p, |shear| shear.undo(p)).map(|x| x as f32)
}

// And a normal.
fn normal_in_file(normal: [f32; 3], shear: Option<Shear>) -> [f32; 3] {
    let normal = y_up(normal);
    shear.map_or(normal, |shear| shear.turn_back(normal))
}

struct Writer {
    json: Value,
    binary: Vec<u8>,
    // The file as it was read, to read its tables again.
    document: Document,
    notes: BTreeSet<String>,
}

impl Writer {
    // region: data

    // ----------------------------------------------------------------------
    /// Put a table behind the data and give the number of its accessor.
    // ----------------------------------------------------------------------
    fn table(
        &mut self,
        bytes: &[u8],
        kind: u64,
        shape: &str,
        count: usize,
        target: Option<u64>,
    ) -> usize {
        self.binary.resize(self.binary.len().next_multiple_of(4), 0);
        let mut view = json!({
            "buffer": 0,
            "byteOffset": self.binary.len(),
            "byteLength": bytes.len(),
        });
        if let Some(target) = target {
            view["target"] = json!(target);
        }
        self.binary.extend_from_slice(bytes);
        let view = push(&mut self.json, "bufferViews", view);
        let accessor = json!({
            "bufferView": view,
            "componentType": kind,
            "count": count,
            "type": shape,
        });
        push(&mut self.json, "accessors", accessor)
    }

    fn floats(&mut self, rows: &[f32], width: usize, target: Option<u64>) -> usize {
        let bytes: Vec<u8> = rows.iter().flat_map(|x| x.to_le_bytes()).collect();
        let shape = ["SCALAR", "VEC2", "VEC3", "VEC4"][width - 1];
        self.table(&bytes, FLOAT, shape, rows.len() / width, target)
    }

    fn matrices(&mut self, numbers: &[f32]) -> usize {
        let bytes: Vec<u8> = numbers.iter().flat_map(|x| x.to_le_bytes()).collect();
        self.table(&bytes, FLOAT, "MAT4", numbers.len() / 16, None)
    }

    // --------------------------------------------------------------------------------
    /// A table of places, with the lowest and highest of them, which the format
    /// asks for.
    // --------------------------------------------------------------------------------
    fn places(&mut self, rows: &[[f32; 3]]) -> usize {
        let accessor = self.floats(rows.as_flattened(), 3, Some(VERTICES));
        let bound = |pick: fn(f32, f32) -> f32| {
            [0, 1, 2].map(|i| rows.iter().map(|row| row[i]).reduce(pick).unwrap_or(0.0))
        };
        let (low, high) = (bound(f32::min), bound(f32::max));
        self.json["accessors"][accessor]["min"] = json!(low);
        self.json["accessors"][accessor]["max"] = json!(high);
        accessor
    }

    // ------------------------------------------------------------
    /// Read a table of the file again, three numbers in a row.
    // ------------------------------------------------------------
    fn read3(&self, number: &Value) -> Result<Vec<[f32; 3]>, String> {
        let number = number.as_u64().ok_or("a table has no number")?;
        let (numbers, _) = accessor(&self.document, &self.binary, number as usize)?;
        Ok(numbers
            .as_chunks::<3>()
            .0
            .iter()
            .map(|row| row.map(|x| x as f32))
            .collect())
    }

    // endregion: data

    // region: points moved

    // --------------------------------------------------------------------------------
    /// Whether every primitive has a morph target for each shape key, so that
    /// moves can be put where they are.
    // --------------------------------------------------------------------------------
    fn even_targets(&self, mesh: usize, map: &MeshMap, new: &Mesh) -> bool {
        let primitives = &self.json["meshes"][mesh]["primitives"];
        map.primitives
            .iter()
            .all(|primitive| list(&primitives[primitive.at], "targets").len() == new.shapes.len())
    }

    // ----------------------------------------------------------------------
    /// Say what a file written anew does not take from the old one.
    // ----------------------------------------------------------------------
    fn note_left_behind(&mut self, original: &[u8]) {
        let apart = list(&self.json, "images").iter().any(|image| {
            image["uri"]
                .as_str()
                .is_some_and(|uri| !uri.starts_with("data:"))
        });
        if apart {
            self.notes
                .insert("images that are separate files are not copied beside the new file".into());
        }

        // A .glb is a header of 12 bytes and chunks, each with its length and kind before it.
        let mut rest = original.get(12..).unwrap_or_default();
        while let Some((header, after)) = rest.split_first_chunk::<8>() {
            let [a, b, c, d, kind @ ..] = *header;
            if &kind != b"JSON" && &kind != b"BIN\0" {
                self.notes
                    .insert("chunks of the file that glTF does not name are left out".into());
            }
            let length = u32::from_le_bytes([a, b, c, d]) as usize;
            rest = after.get(length..).unwrap_or_default();
        }
    }

    fn move_points(
        &mut self,
        mesh: usize,
        map: &MeshMap,
        old: &Mesh,
        new: &Mesh,
        scale: f64,
    ) -> Result<(), String> {
        let file = |p: [f64; 3]| in_file(p, scale, map.shear);
        let mut first_corner = 0;
        for primitive in &map.primitives {
            let corners = first_corner;
            first_corner += primitive.triangles.len() * 3;
            let entry = self.json["meshes"][mesh]["primitives"][primitive.at].clone();
            let attributes = &entry["attributes"];
            let mut co = self.read3(&attributes["POSITION"])?;
            let mut moved = false;
            for (row, point) in co.iter_mut().zip(&primitive.point) {
                let Some(point) = point.map(|p| p as usize) else {
                    continue;
                };
                if new.co[point] != old.co[point] {
                    *row = file(new.co[point]);
                    moved = true;
                }
            }
            let mut set = Vec::new();
            if moved {
                set.push(("POSITION", self.places(&co)));
            }

            if let Some(normal) = &new.normal
                && old.normal.as_ref() != Some(normal)
                && !attributes["NORMAL"].is_null()
            {
                let mut rows = self.read3(&attributes["NORMAL"])?;
                for (corner, &vertex) in primitive.triangles.iter().flatten().enumerate() {
                    if let Some(row) = rows.get_mut(vertex as usize) {
                        *row = normal_in_file(normal[corners + corner], map.shear);
                    }
                }
                set.push((
                    "NORMAL",
                    self.floats(rows.as_flattened(), 3, Some(VERTICES)),
                ));
            }
            if !attributes["TANGENT"].is_null() && moved {
                self.notes.insert("tangents are kept as they were".into());
            }
            for (name, accessor) in set {
                self.json["meshes"][mesh]["primitives"][primitive.at]["attributes"][name] =
                    json!(accessor);
            }

            for (t, (before, after)) in old.shapes.iter().zip(&new.shapes).enumerate() {
                if before == after {
                    continue;
                }

                let moved = |shape: &crate::mesh::Shape| {
                    shape
                        .at
                        .iter()
                        .copied()
                        .zip(shape.delta.iter().copied())
                        .collect::<HashMap<u32, [f32; 3]>>()
                };
                let (before, after) = (moved(before), moved(after));
                let rows: Vec<[f32; 3]> = primitive
                    .point
                    .iter()
                    .map(|point| {
                        let delta = point
                            .and_then(|p| after.get(&p))
                            .copied()
                            .unwrap_or_default();
                        file(delta.map(f64::from))
                    })
                    .collect();
                if primitive
                    .point
                    .iter()
                    .flatten()
                    .any(|p| before.get(p) != after.get(p))
                {
                    let accessor = self.places(&rows);
                    self.json["meshes"][mesh]["primitives"][primitive.at]["targets"][t]["POSITION"] =
                        json!(accessor);
                }
            }
        }
        Ok(())
    }

    // endregion: points moved

    // region: meshes made anew

    fn replace_mesh(
        &mut self,
        mesh: usize,
        map: &MeshMap,
        new: &Mesh,
        scale: f64,
    ) -> Result<(), String> {
        let entry = self.json["meshes"][mesh].clone();
        let primitives = list(&entry, "primitives");
        let templates: Vec<(Option<usize>, Value)> = map
            .primitives
            .iter()
            .filter_map(|p| primitives.get(p.at))
            .map(|p| (p["material"].as_u64().map(|m| m as usize), p.clone()))
            .collect();
        let numbered = templates
            .iter()
            .any(|(_, p)| !p["attributes"]["_POINT_ID"].is_null());
        // Primitives of one material become one, with what the first of them carries beside its values.
        let beside = |p: &Value| [p["extras"].clone(), p["extensions"].clone()];
        let lost = templates
            .iter()
            .enumerate()
            .any(|(at, (material, primitive))| {
                templates[..at]
                    .iter()
                    .find(|(earlier, _)| earlier == material)
                    .is_some_and(|(_, first)| beside(first) != beside(primitive))
            });
        if lost {
            self.notes.insert(
                "primitives of one material are written as one; extras and extensions that only the \
                 others had are left out"
                    .into(),
            );
        }

        let form = Form {
            slots: &map.materials,
            templates: &templates,
            joints: map.joints.as_deref(),
            numbered,
            scale,
            shear: map.shear,
        };
        let mut built = self.primitives(new, &form)?;

        // Points and lines of the old mesh, which the model did not take, stay.
        let taken: Vec<usize> = map.primitives.iter().map(|p| p.at).collect();
        built.extend(
            primitives
                .iter()
                .enumerate()
                .filter(|(at, p)| !taken.contains(at) && p["mode"].as_u64().is_some_and(|m| m < 4))
                .map(|(_, p)| p.clone()),
        );
        self.json["meshes"][mesh]["primitives"] = json!(built);
        Ok(())
    }

    fn primitives(&mut self, mesh: &Mesh, form: &Form) -> Result<Vec<Value>, String> {
        let colors: Vec<_> = mesh
            .attributes
            .iter()
            .filter(|a| a.width == 4 && matches!(a.domain, Domain::Point | Domain::Corner))
            .collect();
        for attribute in &mesh.attributes {
            let color = colors.iter().any(|c| c.name == attribute.name);
            if !color && attribute.name != "seam" {
                self.notes
                    .insert(format!("the attribute {} is not written", attribute.name));
            }
        }

        // 32 bit reals hold whole numbers exactly up to 2^24.
        let renumbered = form.numbered && mesh.point_id.iter().any(|&id| id > 1 << 24);
        if renumbered {
            self.notes.insert(
                "point numbers over 16777216 do not go into a .glb; the points are numbered anew"
                    .into(),
            );
        }
        let mut by_slot: Vec<Vec<usize>> = Vec::new();
        for (face, &slot) in mesh.slot.iter().enumerate().take(mesh.faces()) {
            let slot = usize::from(slot);
            if by_slot.len() <= slot {
                by_slot.resize(slot + 1, Vec::new());
            }
            by_slot[slot].push(face);
        }

        let normals = match &mesh.normal {
            Some(normals) => Some(Cow::Borrowed(normals.as_slice())),
            None => smooth_normals(mesh).map(Cow::Owned),
        };
        let mut out = Vec::new();
        for (slot, faces) in by_slot.iter().enumerate().filter(|(_, f)| !f.is_empty()) {
            let material = form.slots.get(slot).copied().flatten();
            let template = form
                .templates
                .iter()
                .find(|(m, _)| *m == material)
                .or(form.templates.first())
                .map(|(_, p)| p);

            // A point is split where its corners differ in what goes with a vertex.
            let mut known: HashMap<Vec<u64>, u32> = HashMap::new();
            let (mut vertex, mut indices) = (Vec::new(), Vec::new());
            for &face in faces {
                let start = mesh.span(face).start;
                for triangle in triangles(&mesh.co, mesh.face(face)) {
                    for k in triangle {
                        let corner = start + k;
                        let point = mesh.corners[corner] as usize;
                        let mut key = vec![point as u64];
                        for uv in &mesh.uvs {
                            key.extend(uv.at[corner].map(|x| u64::from(x.to_bits())));
                        }
                        if let Some(normal) = &normals {
                            key.extend(normal[corner].map(|x| u64::from(x.to_bits())));
                        }
                        for color in &colors {
                            let at = match color.domain {
                                Domain::Point => point,
                                _ => corner,
                            };
                            key.extend(rgba(&color.values, at).map(|x| u64::from(x.to_bits())));
                        }
                        let next = vertex.len() as u32;
                        let found = *known.entry(key).or_insert(next);
                        if found == next {
                            vertex.push((point, corner));
                        }
                        indices.push(found);
                    }
                }
            }

            let mut attributes = Map::new();
            let file = |p: [f64; 3]| in_file(p, form.scale, form.shear);
            let co: Vec<[f32; 3]> = vertex.iter().map(|&(p, _)| file(mesh.co[p])).collect();
            attributes.insert("POSITION".into(), json!(self.places(&co)));
            if let Some(normal) = &normals {
                let rows: Vec<[f32; 3]> = vertex
                    .iter()
                    .map(|&(_, c)| normal_in_file(normal[c], form.shear))
                    .collect();
                let accessor = self.floats(rows.as_flattened(), 3, Some(VERTICES));
                attributes.insert("NORMAL".into(), json!(accessor));
            }
            for (set, uv) in mesh.uvs.iter().enumerate() {
                let rows: Vec<[f32; 2]> = vertex.iter().map(|&(_, c)| uv.at[c]).collect();
                let accessor = self.floats(rows.as_flattened(), 2, Some(VERTICES));
                attributes.insert(format!("TEXCOORD_{set}"), json!(accessor));
            }
            for (set, color) in colors.iter().enumerate() {
                let rows: Vec<[f32; 4]> = vertex
                    .iter()
                    .map(|&(p, c)| {
                        let at = match color.domain {
                            Domain::Point => p,
                            _ => c,
                        };
                        rgba(&color.values, at)
                    })
                    .collect();
                let accessor = self.floats(rows.as_flattened(), 4, Some(VERTICES));
                attributes.insert(format!("COLOR_{set}"), json!(accessor));
            }
            if form.numbered {
                let rows: Vec<f32> = vertex
                    .iter()
                    .map(|&(p, _)| match renumbered {
                        true => p as f32,
                        false => mesh.point_id[p] as f32,
                    })
                    .collect();
                let accessor = self.floats(&rows, 1, Some(VERTICES));
                attributes.insert("_POINT_ID".into(), json!(accessor));
            }
            if let (Some(joints), Some(weights)) = (form.joints, &mesh.weights) {
                let numbers: Vec<Option<u16>> = weights
                    .groups
                    .iter()
                    .map(|g| joints.iter().position(|j| j == g).map(|j| j as u16))
                    .collect();
                let width = weights.width.next_multiple_of(4).max(4);
                for set in 0..width / 4 {
                    let (mut which, mut much) = (Vec::new(), Vec::new());
                    for &(point, _) in &vertex {
                        for place in set * 4..set * 4 + 4 {
                            let at = point * weights.width + place;
                            let found = (place < weights.width)
                                .then(|| weights.joints[at])
                                .filter(|&j| j >= 0)
                                .and_then(|j| {
                                    numbers[j as usize].map(|n| (n, weights.weights[at]))
                                });
                            let (joint, weight) = found.unwrap_or((0, 0.0));
                            which.extend(joint.to_le_bytes());
                            much.push(weight);
                        }
                    }
                    let accessor =
                        self.table(&which, UNSIGNED_SHORT, "VEC4", vertex.len(), Some(VERTICES));
                    attributes.insert(format!("JOINTS_{set}"), json!(accessor));
                    let accessor = self.floats(&much, 4, Some(VERTICES));
                    attributes.insert(format!("WEIGHTS_{set}"), json!(accessor));
                }
                if numbers.iter().any(Option::is_none) {
                    self.notes.insert(
                        "vertex groups that are no bone of the skin are not written".into(),
                    );
                }
            }

            let targets: Vec<Value> = mesh
                .shapes
                .iter()
                .map(|shape| {
                    let moved: HashMap<u32, [f32; 3]> = shape
                        .at
                        .iter()
                        .copied()
                        .zip(shape.delta.iter().copied())
                        .collect();
                    let rows: Vec<[f32; 3]> = vertex
                        .iter()
                        .map(|&(p, _)| {
                            let delta = moved.get(&(p as u32)).copied().unwrap_or_default();
                            file(delta.map(f64::from))
                        })
                        .collect();
                    json!({"POSITION": self.places(&rows)})
                })
                .collect();

            let bytes: Vec<u8> = indices.iter().flat_map(|i| i.to_le_bytes()).collect();
            let indices = self.table(&bytes, UNSIGNED_INT, "SCALAR", indices.len(), Some(INDICES));

            let mut primitive = template.cloned().unwrap_or_else(|| json!({}));
            if let Some(old) = primitive["attributes"].as_object() {
                for name in old.keys().filter(|&name| !attributes.contains_key(name)) {
                    self.notes
                        .insert(format!("{name} of the old mesh is not written"));
                }
            }
            if list(&primitive, "targets")
                .iter()
                .any(|t| !t["NORMAL"].is_null())
            {
                self.notes
                    .insert("the normals of morph targets are not written".into());
            }
            primitive["attributes"] = Value::Object(attributes);
            primitive["indices"] = json!(indices);
            primitive["mode"] = json!(4);
            if let Some(object) = primitive.as_object_mut() {
                object.shift_remove("targets");
                object.shift_remove("material");
            }
            if !targets.is_empty() {
                primitive["targets"] = json!(targets);
            }
            if let Some(material) = material {
                primitive["material"] = json!(material);
            }
            out.push(primitive);
        }
        Ok(out)
    }

    // endregion: meshes made anew

    // region: nodes made

    // ----------------------------------------------------------------------
    /// The node of a part, its mesh written when it has faces. `slots` are
    /// the materials of the file that its slots stand for.
    // ----------------------------------------------------------------------
    fn node(&mut self, part: &Part, slots: &[Option<usize>], scale: f64) -> Result<Value, String> {
        let [x, y, z] = y_up([
            part.place.rotation[0],
            part.place.rotation[1],
            part.place.rotation[2],
        ]);
        let mut node = json!({
            "name": part.name,
            "translation": y_up(part.place.translation).map(|x| x / scale),
            "rotation": [x, y, z, part.place.rotation[3]],
            "scale": [part.place.scale[0], part.place.scale[2], part.place.scale[1]],
        });

        if part.mesh.faces() == 0 {
            return Ok(node);
        }

        let form = Form {
            slots,
            templates: &[],
            joints: part
                .mesh
                .weights
                .as_ref()
                .map(|weights| weights.groups.as_slice()),
            numbered: true,
            scale,
            shear: None,
        };
        let mut mesh = json!({"name": part.name});
        mesh["primitives"] = json!(self.primitives(&part.mesh, &form)?);
        if !part.mesh.shapes.is_empty() {
            let names: Vec<&str> = part.mesh.shapes.iter().map(|s| s.name.as_str()).collect();
            mesh["extras"] = json!({"targetNames": names});
            let values: Vec<f32> = part.mesh.shapes.iter().map(|s| s.value).collect();
            mesh["weights"] = json!(values);
        }
        node["mesh"] = json!(push(&mut self.json, "meshes", mesh));
        Ok(node)
    }

    // --------------------------------------------------------------------------------
    /// Add a part that was made in the folder to the scene of a file that was
    /// read. A material that the file has is taken by its name.
    // --------------------------------------------------------------------------------
    fn add_node(&mut self, part: &Part, scale: f64) -> Result<(), String> {
        let slots: Vec<Option<usize>> = part
            .materials
            .iter()
            .map(|name| {
                let found = list(&self.json, "materials")
                    .iter()
                    .position(|material| material["name"] == name.as_str());
                Some(found.unwrap_or_else(|| {
                    self.notes
                        .insert("materials carry their names only, not their looks".into());
                    push(&mut self.json, "materials", json!({"name": name}))
                }))
            })
            .collect();
        let node = self.node(part, &slots, scale)?;
        let node = push(&mut self.json, "nodes", node);
        let scene = self.json["scene"].as_u64().unwrap_or(0) as usize;
        if self.json["scenes"][scene].is_null() {
            push(&mut self.json, "scenes", json!({"nodes": []}));
        }
        let roots = &mut self.json["scenes"][scene]["nodes"];
        if roots.is_null() {
            *roots = json!([]);
        }
        roots
            .as_array_mut()
            .ok_or("the scene of the file has no list of nodes")?
            .push(json!(node));
        Ok(())
    }

    // endregion: nodes made

    // region: the container

    fn bytes(&mut self) -> Result<Vec<u8>, String> {
        self.binary.resize(self.binary.len().next_multiple_of(4), 0);
        if !self.binary.is_empty() {
            if self.json["buffers"][0].is_null() {
                self.json["buffers"] = json!([{}]);
            }
            self.json["buffers"][0]["byteLength"] = json!(self.binary.len());
            if let Some(buffer) = self.json["buffers"][0].as_object_mut() {
                buffer.shift_remove("uri");
            }
        }

        let mut text = serde_json::to_vec(&self.json).map_err(|e| e.to_string())?;
        text.resize(text.len().next_multiple_of(4), b' ');
        let chunk = |out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]| {
            out.extend((data.len() as u32).to_le_bytes());
            out.extend(kind);
            out.extend(data);
        };
        let mut body = Vec::new();
        chunk(&mut body, b"JSON", &text);
        if !self.binary.is_empty() {
            chunk(&mut body, b"BIN\0", &self.binary);
        }
        let total = u32::try_from(body.len() + 12).map_err(|_| "the file would be over 4 GiB")?;
        let mut out = Vec::with_capacity(total as usize);
        out.extend(b"glTF");
        out.extend(2u32.to_le_bytes());
        out.extend(total.to_le_bytes());
        out.extend(body);
        Ok(out)
    }

    // endregion: the container
}

// --------------------------------------------------------------------------------
/// The normals of a mesh that has none of its own. None where all its faces
/// are flat, which a file says by holding no normals.
// --------------------------------------------------------------------------------
fn smooth_normals(mesh: &Mesh) -> Option<Vec<[f32; 3]>> {
    mesh.smooth.contains(&true).then(|| surface_normals(mesh))
}

// --------------------------------------------------------------------------------
/// The normal that the surface has at every corner.
/// A flat face gives its own normal; a smooth face takes that of its point,
/// where each smooth face counts by its angle.
// --------------------------------------------------------------------------------
pub(super) fn surface_normals(mesh: &Mesh) -> Vec<[f32; 3]> {
    let mut faces = Vec::with_capacity(mesh.faces());
    let mut around = vec![[0.0; 3]; mesh.co.len()];
    for face in 0..mesh.faces() {
        let points = mesh.face(face);
        let count = points.len();
        let at = |k: usize| mesh.co[points[k % count] as usize];
        // Newell's way, from the first corner.
        let normal = normalized((1..count).fold([0.0; 3], |sum, k| {
            add(sum, cross(sub(at(k), at(0)), sub(at(k + 1), at(0))))
        }));
        faces.push(normal);
        if !mesh.smooth[face] {
            continue;
        }

        for k in 0..count {
            let [a, b] = [1, count - 1].map(|to| normalized(sub(at(k + to), at(k))));
            let angle = dot(a, b).clamp(-1.0, 1.0).acos();
            let point = &mut around[points[k] as usize];
            *point = add(*point, normal.map(|x| x * angle));
        }
    }

    let mut out = Vec::with_capacity(mesh.corners.len());
    for (face, &flat) in faces.iter().enumerate() {
        for &point in mesh.face(face) {
            let sum = around[point as usize];
            // Faces that look opposite ways cancel at the points they share; there each keeps its own.
            let way = match mesh.smooth[face] && dot(sum, sum) > 1e-12 {
                true => normalized(sum),
                false => flat,
            };
            // A face without area looks no way; the format asks for a direction all the same.
            let way = if way == [0.0; 3] {
                [0.0, 0.0, 1.0]
            } else {
                way
            };
            out.push(way.map(|x| x as f32));
        }
    }

    out
}

// --------------------------------------------------------------------------------
/// Put a value at the end of a list of the file, and give its number.
// --------------------------------------------------------------------------------
fn push(json: &mut Value, name: &str, value: Value) -> usize {
    if !json[name].is_array() {
        json[name] = json!([]);
    }
    let list = json[name].as_array_mut();
    list.map_or(0, |list| {
        list.push(value);
        list.len() - 1
    })
}

// --------------------------------------------------------------------------------
/// The colour of one element in amounts of light, as glTF holds it, whatever
/// its numbers are kept as.
// --------------------------------------------------------------------------------
fn rgba(values: &Values, at: usize) -> [f32; 4] {
    [0, 1, 2, 3].map(|i| match values {
        Values::F32(v) => v[at * 4 + i],
        Values::U8(v) if i < 3 => byte_to_linear(v[at * 4 + i]),
        Values::U8(v) => f32::from(v[at * 4 + i]) / 255.0,
        Values::U16(v) => f32::from(v[at * 4 + i]) / 65535.0,
        Values::U32(v) => v[at * 4 + i] as f32,
        Values::Bool(v) => f32::from(u8::from(v[at * 4 + i])),
    })
}
