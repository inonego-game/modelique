/* BLOCK_HEADER_BEGIN =======================================================================
File    : obj.rs
Updated : 2026-12-31

# Description
Reading and writing .obj files. Each object with faces becomes a part. Saving keeps the lines of the
file as they were and changes only those of the parts that changed.

# Notes and constraints
A file has Y up unless told otherwise. One UV set goes into it. The materials it names are described
in other files, which go along with it. The colour behind a point is sRGB encoded.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write;

use super::glb_write::surface_normals;
use super::{
    Degree, Names, Options, Reading, add, axes, degree, in_world, mirrored, normalized, y_up, z_up,
};
use crate::mesh::{Attribute, Domain, Mesh, Mix, Uv, Values};
use crate::model::{Model, Part, Up};
use crate::srgb::{from_linear, to_linear};

// ================================================================================
/// The numbers of the point, UV and normal of one corner, from 0 on, in the
/// order of the file.
// ================================================================================
#[derive(Clone, Copy)]
struct Corner {
    point: usize,
    uv: Option<usize>,
    normal: Option<usize>,
}

// ============================================================
/// A face of the file, and what was said before it.
// ============================================================
struct Face {
    line: usize,
    object: usize,
    corners: Vec<Corner>,
    material: String,
    group: String,
    smooth: String,
}

// ================================================================================
/// An .obj that was read: its lines, and where each part of the reading was
/// in them.
// ================================================================================
pub struct Obj {
    lines: Vec<String>,
    faces: Vec<Face>,

    // ------------------------------------------------------------
    /// The line of each point, UV and normal.
    // ------------------------------------------------------------
    at: [Vec<usize>; 3],

    // ----------------------------------------------------------------------
    /// For each part its faces and the point of the file that each
    /// of its points is.
    // ----------------------------------------------------------------------
    parts: Vec<(Vec<usize>, Vec<usize>)>,

    // ------------------------------------------------------------
    /// The files that describe the materials.
    // ------------------------------------------------------------
    pub libraries: Vec<String>,

    up: Up,
}

impl Obj {
    // region: reading

    // ------------------------------------------------------------
    /// Read the bytes of a file.
    // ------------------------------------------------------------
    pub fn read(bytes: &[u8], options: Options) -> Result<(Obj, Reading), String> {
        let text = std::str::from_utf8(bytes).map_err(|_| "it is not text in UTF-8".to_string())?;
        let up = options.up.unwrap_or(Up::Y);
        let turn = |p: [f64; 3]| match up {
            Up::Y => z_up(p),
            Up::Z => p,
        };

        let lines: Vec<String> = text
            .trim_start_matches('\u{feff}')
            .lines()
            .map(String::from)
            .collect();
        let mut file = Obj {
            lines,
            faces: Vec::new(),
            at: Default::default(),
            parts: Vec::new(),
            libraries: Vec::new(),
            up,
        };
        let (mut co, mut colors, mut uvs, mut normals) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut objects: Vec<String> = Vec::new();
        let mut known: HashMap<String, usize> = HashMap::new();
        let (mut object, mut material, mut group, mut smooth) =
            (None, String::new(), String::new(), String::new());
        let mut skipped = BTreeSet::new();
        for (at, line) in file.lines.iter().enumerate() {
            let line = line.trim();
            if line.ends_with('\\') {
                return Err(format!(
                    "line {} goes on over the next, which is not read",
                    at + 1
                ));
            }
            let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            let rest = rest.trim();
            let odd = || format!("line {} cannot be read: {line}", at + 1);
            match word {
                "v" => {
                    let numbers = numbers(rest).ok_or_else(odd)?;
                    let [x, y, z] = *numbers.first_chunk().ok_or_else(odd)?;
                    co.push(turn([x, y, z]).map(|x| x * options.scale));
                    colors.push(match numbers[3..] {
                        [r, g, b, ..] => {
                            let [r, g, b] = [r, g, b].map(|x| to_linear(x as f32));
                            Some([r, g, b, 1.0])
                        }
                        _ => None,
                    });
                    file.at[0].push(at);
                }
                "vt" => {
                    let numbers = numbers(rest).ok_or_else(odd)?;
                    let u = *numbers.first().ok_or_else(odd)?;
                    let v = numbers.get(1).copied().unwrap_or(0.0);
                    // An .obj has V up; here (0, 0) is the top left and V runs down.
                    uvs.push([u as f32, (1.0 - v) as f32]);
                    file.at[1].push(at);
                }
                "vn" => {
                    let numbers = numbers(rest).ok_or_else(odd)?;
                    let [x, y, z] = *numbers.first_chunk().ok_or_else(odd)?;
                    normals.push(turn([x, y, z]).map(|x| x as f32));
                    file.at[2].push(at);
                }
                "f" => {
                    let counts = [co.len(), uvs.len(), normals.len()];
                    let corner = |word: &str| -> Option<Corner> {
                        let mut fields = word.split('/');
                        let mut next = |kind: usize| match fields.next().unwrap_or_default() {
                            "" => Some(None),
                            field => number(field, counts[kind]).map(Some),
                        };
                        Some(Corner {
                            point: next(0)??,
                            uv: next(1)?,
                            normal: next(2)?,
                        })
                    };
                    let corners: Vec<Corner> = rest
                        .split('#')
                        .next()
                        .unwrap_or_default()
                        .split_whitespace()
                        .map(corner)
                        .collect::<Option<_>>()
                        .ok_or_else(odd)?;
                    if corners.len() < 3 {
                        skipped.insert("faces with less than three corners");
                        continue;
                    }

                    let object = *object.get_or_insert_with(|| {
                        *known.entry(String::new()).or_insert_with(|| {
                            objects.push(String::new());
                            objects.len() - 1
                        })
                    });
                    file.faces.push(Face {
                        line: at,
                        object,
                        corners,
                        material: material.clone(),
                        group: group.clone(),
                        smooth: smooth.clone(),
                    });
                }
                "o" => {
                    object = Some(*known.entry(rest.into()).or_insert_with(|| {
                        objects.push(rest.into());
                        objects.len() - 1
                    }));
                }
                "usemtl" => material = rest.into(),
                "g" => group = rest.into(),
                "s" => smooth = rest.into(),
                "mtllib" => {
                    if !file.libraries.iter().any(|library| library == rest) {
                        file.libraries.push(rest.into());
                    }
                }
                "l" | "p" => {
                    skipped.insert("lines and lone points are not taken");
                }
                "" => {}
                _ if word.starts_with('#') => {}
                _ => {
                    skipped.insert("curves, surfaces and other statements are not taken");
                }
            }
        }

        let mut reading = Reading {
            model: Model {
                up,
                ..Model::default()
            },
            notes: skipped.into_iter().map(String::from).collect(),
        };
        let mut of_object = vec![Vec::new(); objects.len()];
        for (f, face) in file.faces.iter().enumerate() {
            of_object[face.object].push(f);
        }
        let mut names = Names::default();
        let mut filled_in = false;
        for (name, faces) in objects.iter().zip(of_object) {
            if faces.is_empty() {
                continue;
            }

            let corners = || faces.iter().flat_map(|&f| file.faces[f].corners.iter());
            let used: BTreeSet<usize> = corners().map(|corner| corner.point).collect();
            let points: Vec<usize> = used.into_iter().collect();
            let local: HashMap<usize, u32> = points.iter().copied().zip(0..).collect();
            let mut mesh = Mesh::new(points.iter().map(|&p| co[p]).collect(), &[]);
            let mut materials: Vec<&str> = Vec::new();
            for &f in &faces {
                let face = &file.faces[f];
                let slot = match materials.iter().position(|&m| m == face.material) {
                    Some(slot) => slot,
                    None => {
                        materials.push(&face.material);
                        materials.len() - 1
                    }
                };
                mesh.corners
                    .extend(face.corners.iter().map(|corner| local[&corner.point]));
                mesh.ends.push(mesh.corners.len() as u32);
                mesh.slot.push(slot as u16);
                // Faces are flat until the file says otherwise.
                mesh.smooth
                    .push(!matches!(face.smooth.as_str(), "" | "off" | "0"));
            }
            mesh.face_id = (0..mesh.ends.len() as u32).collect();

            if corners().any(|corner| corner.uv.is_some()) {
                mesh.uvs.push(Uv {
                    name: "UVMap".into(),
                    at: corners()
                        .map(|c| c.uv.map_or([0.0; 2], |i| uvs[i]))
                        .collect(),
                });
            }
            if corners().any(|corner| corner.normal.is_some()) {
                // A corner that the file gives none has that of the surface, so that the given ones stay.
                let surface = match corners().all(|corner| corner.normal.is_some()) {
                    true => Vec::new(),
                    false => {
                        filled_in = true;
                        surface_normals(&mesh)
                    }
                };
                mesh.normal = Some(
                    corners()
                        .enumerate()
                        .map(|(at, c)| c.normal.map_or_else(|| surface[at], |i| normals[i]))
                        .collect(),
                );
            }
            if points.iter().any(|&p| colors[p].is_some()) {
                mesh.attributes.push(Attribute {
                    name: "Color".into(),
                    domain: Domain::Point,
                    mix: Mix::Linear,
                    width: 4,
                    values: Values::F32(
                        points
                            .iter()
                            .flat_map(|&p| colors[p].unwrap_or([1.0; 4]))
                            .collect(),
                    ),
                });
            }

            let materials: Vec<String> = match materials[..] {
                [""] => Vec::new(),
                _ => materials
                    .iter()
                    .map(|&m| {
                        if m.is_empty() {
                            "default".into()
                        } else {
                            m.into()
                        }
                    })
                    .collect(),
            };
            let name = names.free(name);
            let id = reading.model.add_part(&name, mesh);
            if let Some(part) = reading.model.part_mut(id) {
                part.materials = materials;
            }
            file.parts.push((faces, points));
        }

        if reading.model.parts.is_empty() {
            return Err("it has no faces".into());
        }

        if filled_in {
            let note =
                "some corners have no normal beside ones that do; they get that of the surface";
            reading.notes.push(note.into());
        }

        Ok((file, reading))
    }

    // endregion: reading

    // region: saving

    // ----------------------------------------------------------------------
    /// The text of the file with the meshes of `now` in the place of
    /// those that were read as `then`.
    // ----------------------------------------------------------------------
    pub fn save(
        &self,
        original: &[u8],
        then: &Model,
        now: &Model,
        scale: f64,
    ) -> Result<(Vec<u8>, Vec<String>), String> {
        let turn = |p: [f64; 3]| match self.up {
            Up::Y => y_up(p),
            Up::Z => p,
        };
        let mut lines: Vec<Option<String>> = self.lines.iter().cloned().map(Some).collect();
        let mut remade: Vec<(usize, &Mesh)> = Vec::new();
        // The new normal of each corner of the file that only turned with its points, by face and corner.
        let mut turned: BTreeMap<(usize, usize), [f32; 3]> = BTreeMap::new();
        let mut changed = false;
        // A point that several parts share is not moved where it stands.
        let mut users: HashMap<usize, usize> = HashMap::new();
        for &point in self.parts.iter().flat_map(|(_, points)| points) {
            *users.entry(point).or_default() += 1;
        }
        for (id, (faces, points)) in self.parts.iter().enumerate() {
            let old = &then
                .part(id as u32)
                .ok_or("a part of the file is missing")?
                .mesh;
            let part = now
                .part(id as u32)
                .ok_or("a part of the file is no longer in the model")?;
            let made = degree(&part.mesh, old);
            if made == Degree::Same {
                continue;
            }

            changed = true;
            let alone = points
                .iter()
                .enumerate()
                .all(|(p, point)| part.mesh.co.get(p) == old.co.get(p) || users[point] == 1);
            let normals = part.mesh.normal.as_ref().zip(old.normal.as_ref());
            if made == Degree::Points && alone && part.mesh.normal.is_some() == old.normal.is_some()
            {
                for (p, &point) in points.iter().enumerate() {
                    if part.mesh.co[p] != old.co[p] {
                        lines[self.at[0][point]] = Some(vertex(
                            &self.lines[self.at[0][point]],
                            turn(part.mesh.co[p]).map(|x| x / scale),
                        ));
                    }
                }
                if let Some((new, was)) = normals {
                    let corners = faces
                        .iter()
                        .flat_map(|&f| (0..self.faces[f].corners.len()).map(move |k| (f, k)));
                    for (at, (f, k)) in corners.enumerate() {
                        if new[at] != was[at] && self.faces[f].corners[k].normal.is_some() {
                            let n = turn(new[at].map(f64::from)).map(|x| x as f32);
                            turned.insert((f, k), n);
                        }
                    }
                }
            } else {
                remade.push((id, &part.mesh));
            }
        }
        // Parts that were made in the folder go behind what the file has.
        let added: Vec<Part> = now
            .parts
            .iter()
            .filter(|part| then.part(part.id()).is_none())
            .cloned()
            .collect();
        if !changed && added.is_empty() {
            return Ok((original.to_vec(), Vec::new()));
        }

        self.turn_in_place(&mut lines, &remade, &mut turned);
        let (lines, mut notes) = match remade.is_empty() && turned.is_empty() {
            true => (lines.into_iter().flatten().collect(), Vec::new()),
            false => self.rewrite(&lines, &remade, &turned, then, now, scale)?,
        };
        let mut out: String = lines.join("\n");
        out.push('\n');
        if !added.is_empty() {
            let count = |kind: &str| 1 + out.lines().filter(|l| l.starts_with(kind)).count();
            let start = [count("v "), count("vt "), count("vn ")];
            // A material holds until another is named, and a part without one takes none over.
            let named = out.lines().any(|line| line.starts_with("usemtl"));
            let model = Model {
                up: now.up,
                parts: added,
                ..Model::default()
            };
            let (text, more) = written(&model, self.up, scale, start, named);
            out.push_str(&text);
            notes.extend(more);
        }

        Ok((out.into_bytes(), notes))
    }

    // --------------------------------------------------------------------------------
    /// Write a turned normal into its own line where all corners that name the
    /// line turned alike. What is left in `turned` needs a line of its own.
    // --------------------------------------------------------------------------------
    fn turn_in_place(
        &self,
        lines: &mut [Option<String>],
        remade: &[(usize, &Mesh)],
        turned: &mut BTreeMap<(usize, usize), [f32; 3]>,
    ) {
        let redone: BTreeSet<usize> = remade
            .iter()
            .flat_map(|&(id, _)| self.parts[id].0.iter().copied())
            .collect();
        // The corners that name each line, outside the parts that are written anew.
        let mut users: BTreeMap<usize, Vec<(usize, usize)>> = BTreeMap::new();
        for (f, face) in self.faces.iter().enumerate() {
            if redone.contains(&f) {
                continue;
            }
            for (k, corner) in face.corners.iter().enumerate() {
                if let Some(normal) = corner.normal {
                    users.entry(normal).or_default().push((f, k));
                }
            }
        }

        for (normal, corners) in users {
            let values: Vec<Option<[u32; 3]>> = corners
                .iter()
                .map(|at| turned.get(at).map(|n| n.map(f32::to_bits)))
                .collect();
            // A corner that did not turn keeps the line as it is.
            let Some(Some(first)) = values.iter().all(Option::is_some).then(|| values[0]) else {
                continue;
            };
            let [x, y, z] = first.map(f32::from_bits);
            lines[self.at[2][normal]] = Some(format!("vn {x} {y} {z}"));
            for (at, value) in corners.iter().zip(&values) {
                if *value == Some(first) {
                    turned.remove(at);
                }
            }
        }
    }

    // --------------------------------------------------------------------------------
    /// Write the parts in `remade` anew where their first face was, give the
    /// corners of `turned` normals of their own, and renumber what comes after.
    // --------------------------------------------------------------------------------
    fn rewrite(
        &self,
        lines: &[Option<String>],
        remade: &[(usize, &Mesh)],
        turned: &BTreeMap<(usize, usize), [f32; 3]>,
        then: &Model,
        now: &Model,
        scale: f64,
    ) -> Result<(Vec<String>, Vec<String>), String> {
        let turn = |p: [f64; 3]| match self.up {
            Up::Y => y_up(p),
            Up::Z => p,
        };
        let mut notes = BTreeSet::new();
        let mut blocks: HashMap<usize, usize> = HashMap::new();
        let mut dropped = BTreeSet::new();
        for (block, &(id, mesh)) in remade.iter().enumerate() {
            let (faces, points) = &self.parts[id];
            blocks.insert(self.faces[faces[0]].line, block);
            let part = now.part(id as u32).ok_or("a part is missing")?;
            if mesh.uvs.len() > 1 {
                notes.insert(format!("{}: only its first UV set is written", part.name));
            }
            if mesh.weights.is_some() || !mesh.shapes.is_empty() {
                notes.insert(format!(
                    "{}: weights and shape keys do not go into an .obj",
                    part.name
                ));
            }
            let old = &then.part(id as u32).ok_or("a part is missing")?.mesh;
            // A moved point gets a new line, so its old one goes unless something else uses it.
            let kept: BTreeSet<usize> = (0..mesh.co.len())
                .filter_map(|p| {
                    point_of(part.origin.as_ref(), p).filter(|&was| mesh.co[p] == old.co[was])
                })
                .collect();
            dropped.extend(
                (0..points.len())
                    .filter(|p| !kept.contains(p))
                    .map(|p| points[p]),
            );
        }
        // Lines, lone points and curves stay as they are, and so do the points that they name.
        let loose = self.loose();
        for named in loose.values().flat_map(|(_, named)| named) {
            if let Some(point) = named[0]
                && dropped.remove(&point)
            {
                notes.insert("lines and lone points of the file keep the places they had".into());
            }
        }
        let gone: BTreeSet<usize> = remade
            .iter()
            .flat_map(|&(id, _)| self.parts[id].0.iter().map(|&f| self.faces[f].line))
            .collect();
        // A point that another face still uses stays.
        for (f, face) in self.faces.iter().enumerate() {
            let redone = remade.iter().any(|&(id, _)| self.parts[id].0.contains(&f));
            if !redone {
                face.corners.iter().for_each(|c| {
                    dropped.remove(&c.point);
                });
            }
        }

        let mut out: Vec<String> = Vec::new();
        // The new number of each point, UV and normal of the file.
        let mut numbers: [HashMap<usize, usize>; 3] = Default::default();
        let mut count = [0usize; 3];
        let mut seen = [0usize; 3];
        let mut state = ("", "", "");
        let mut faces = self.faces.iter().enumerate().peekable();
        // The lines that were added for turned normals, by their values.
        let mut own_normals: HashMap<[u32; 3], usize> = HashMap::new();
        for (at, line) in lines.iter().enumerate() {
            let kind = self.lines[at].split_whitespace().next().unwrap_or_default();
            if let Some(kind) = ["v", "vt", "vn"].iter().position(|&k| k == kind) {
                let old = seen[kind];
                seen[kind] += 1;
                if kind == 0 && dropped.contains(&old) {
                    continue;
                }

                numbers[kind].insert(old, count[kind]);
                count[kind] += 1;
                out.extend(line.clone());
                continue;
            }

            let face = faces.next_if(|(_, face)| face.line == at);
            if let Some((_, face)) = face {
                state = (&face.material, &face.group, &face.smooth);
            }
            if let Some(&block) = blocks.get(&at) {
                let (id, mesh) = remade[block];
                let part = now.part(id as u32).ok_or("a part is missing")?;
                let old = then.part(id as u32).ok_or("a part is missing")?;
                let (own_faces, points) = &self.parts[id];
                let origin = part.origin.as_ref();

                // The numbers that the points of the part have in the new file.
                let mut point_numbers = Vec::with_capacity(mesh.co.len());
                for (p, &co) in mesh.co.iter().enumerate() {
                    let was = point_of(origin, p);
                    match was.and_then(|was| numbers[0].get(&points[was]).map(|&n| (was, n))) {
                        Some((was, n)) if co == old.mesh.co[was] => {
                            point_numbers.push(n);
                        }
                        _ => {
                            let line = was.map_or("", |was| &self.lines[self.at[0][points[was]]]);
                            let mut text = vertex(line, turn(co).map(|x| x / scale));
                            // A new point has its colour from the mesh.
                            if let Some(colors) = colors(mesh).filter(|_| was.is_none()) {
                                for x in &colors[p][..3] {
                                    let _ = write!(text, " {x}");
                                }
                            }
                            out.push(text);
                            point_numbers.push(count[0]);
                            count[0] += 1;
                        }
                    }
                }
                // A UV that the part had is written as the file wrote it: turning V twice does not end at the
                // very same number.
                let as_written: HashMap<[u32; 2], &str> = own_faces
                    .iter()
                    .flat_map(|&face| &self.faces[face].corners)
                    .filter_map(|corner| corner.uv)
                    .filter_map(|uv| {
                        let line = self.lines[self.at[1][uv]].as_str();
                        let mut words = line.split_whitespace().skip(1);
                        let u: f64 = words.next()?.parse().ok()?;
                        let v: f64 = words.next().map_or(Some(0.0), |v| v.parse().ok())?;
                        Some(([(u as f32).to_bits(), ((1.0 - v) as f32).to_bits()], line))
                    })
                    .collect();
                let mut uv_numbers = HashMap::new();
                let mut normal_numbers = HashMap::new();
                let (mut uv_of, mut normal_of) = (Vec::new(), Vec::new());
                for corner in 0..mesh.corners.len() {
                    if let Some(uv) = mesh.uvs.first() {
                        let [u, v] = uv.at[corner];
                        uv_of.push(
                            *uv_numbers
                                .entry([u.to_bits(), v.to_bits()])
                                .or_insert_with(|| {
                                    let found = as_written.get(&[u.to_bits(), v.to_bits()]);
                                    out.push(found.map_or_else(
                                        || format!("vt {u} {}", 1.0 - v),
                                        |line| line.to_string(),
                                    ));
                                    count[1] += 1;
                                    count[1] - 1
                                }),
                        );
                    }
                    if let Some(normal) = &mesh.normal {
                        let n = turn(normal[corner].map(f64::from)).map(|x| x as f32);
                        let key = n.map(f32::to_bits);
                        normal_of.push(*normal_numbers.entry(key).or_insert_with(|| {
                            out.push(format!("vn {} {} {}", n[0], n[1], n[2]));
                            count[2] += 1;
                            count[2] - 1
                        }));
                    }
                }

                let before = state;
                let mut said: (Option<&str>, Option<&str>, Option<&str>) = (None, None, None);
                for f in 0..mesh.faces() {
                    let source = origin
                        .and_then(|origin| origin.faces[f])
                        .and_then(|face| own_faces.get(face as usize))
                        .map(|&face| &self.faces[face]);
                    let material = part
                        .materials
                        .get(usize::from(mesh.slot[f]))
                        .map_or("", String::as_str);
                    let material = match source {
                        Some(source) if source.material.is_empty() && material == "default" => "",
                        _ => material,
                    };
                    let group = source.map_or(said.1.unwrap_or(""), |s| &s.group);
                    let smooth =
                        source.map_or(if mesh.smooth[f] { "1" } else { "off" }, |s| &s.smooth);
                    for (word, value, said) in [
                        ("usemtl", material, &mut said.0),
                        ("g", group, &mut said.1),
                        ("s", smooth, &mut said.2),
                    ] {
                        if said.unwrap_or_default() != value
                            || (said.is_none() && !value.is_empty())
                        {
                            out.push(format!("{word} {value}").trim_end().to_string());
                            *said = Some(value);
                        }
                    }

                    let mut text = String::from("f");
                    for corner in mesh.span(f) {
                        let point = point_numbers[mesh.corners[corner] as usize] + 1;
                        let uv = uv_of.get(corner).map(|&n| n + 1);
                        let normal = normal_of.get(corner).map(|&n| n + 1);
                        write_corner(&mut text, point, uv, normal);
                    }
                    out.push(text);
                }
                // What follows was written under the words that were in force here.
                for (word, was, said) in [
                    ("usemtl", before.0, said.0),
                    ("g", before.1, said.1),
                    ("s", before.2, said.2),
                ] {
                    if said.is_some_and(|said| said != was) {
                        let was = match (word, was) {
                            ("s", "") => "off",
                            ("g", "") => "default",
                            _ => was,
                        };
                        out.push(format!("{word} {was}").trim_end().to_string());
                    }
                }
                continue;
            }

            let Some(line) = line.as_ref().filter(|_| !gone.contains(&at)) else {
                continue;
            };
            match face {
                Some((f, face)) => {
                    let own: Vec<Option<usize>> = (0..face.corners.len())
                        .map(|k| {
                            let n = turned.get(&(f, k))?;
                            Some(*own_normals.entry(n.map(f32::to_bits)).or_insert_with(|| {
                                out.push(format!("vn {} {} {}", n[0], n[1], n[2]));
                                count[2] += 1;
                                count[2] - 1
                            }))
                        })
                        .collect();
                    let new = |kind: usize, old: usize| numbers[kind].get(&old).map(|&n| n + 1);
                    let same = own.iter().all(Option::is_none)
                        && face.corners.iter().all(|c| {
                            new(0, c.point) == Some(c.point + 1)
                                && c.uv.is_none_or(|i| new(1, i) == Some(i + 1))
                                && c.normal.is_none_or(|i| new(2, i) == Some(i + 1))
                        })
                        && !line.contains('-');
                    if same {
                        out.push(line.clone());
                        continue;
                    }

                    let mut text = String::from("f");
                    for (c, own) in face.corners.iter().zip(own) {
                        let point = new(0, c.point).ok_or("a face lost its point")?;
                        let uv = c.uv.and_then(|i| new(1, i));
                        let normal = own.map(|n| n + 1);
                        let normal = normal.or_else(|| c.normal.and_then(|i| new(2, i)));
                        write_corner(&mut text, point, uv, normal);
                    }
                    out.push(text);
                }
                None => match loose.get(&at) {
                    Some((head, named)) => out.push(renumbered(line, *head, named, &numbers)?),
                    None => out.push(line.clone()),
                },
            }
        }

        Ok((out, notes.into_iter().collect()))
    }

    // --------------------------------------------------------------------------------
    /// The statements other than faces that name points, by their line: how
    /// many words stand before the first that names one, and what each names.
    // --------------------------------------------------------------------------------
    fn loose(&self) -> Loose {
        let faces: BTreeSet<usize> = self.faces.iter().map(|face| face.line).collect();
        let mut seen = [0usize; 3];
        let mut out = HashMap::new();
        for (at, line) in self.lines.iter().enumerate() {
            let mut words = line
                .split('#')
                .next()
                .unwrap_or_default()
                .split_whitespace();
            let head = match words.next() {
                Some("v") => {
                    seen[0] += 1;
                    continue;
                }
                Some("vt") => {
                    seen[1] += 1;
                    continue;
                }
                Some("vn") => {
                    seen[2] += 1;
                    continue;
                }
                Some("l" | "p" | "f") => 1,
                Some("curv") => 3,
                Some("surf") => 5,
                _ => continue,
            };
            if faces.contains(&at) {
                continue;
            }

            let named = words
                .skip(head - 1)
                .map(|word| {
                    let mut fields = word.split('/');
                    let mut next = |kind: usize| match fields.next().unwrap_or_default() {
                        "" => Some(None),
                        field => number(field, seen[kind]).map(Some),
                    };
                    Some([next(0)?, next(1)?, next(2)?])
                })
                .collect::<Option<Vec<_>>>();
            // What cannot be read stays as it is written.
            if let Some(named) = named {
                out.insert(at, (head, named));
            }
        }
        out
    }

    // endregion: saving
}

type Loose = HashMap<usize, (usize, Vec<[Option<usize>; 3]>)>;

// --------------------------------------------------------------------------------
/// A statement with the numbers that what it names has in the new file.
// --------------------------------------------------------------------------------
fn renumbered(
    line: &str,
    head: usize,
    named: &[[Option<usize>; 3]],
    numbers: &[HashMap<usize, usize>; 3],
) -> Result<String, String> {
    let written = line.split('#').next().unwrap_or_default();
    let unchanged = named.iter().all(|one| {
        one.iter()
            .enumerate()
            .all(|(kind, old)| old.is_none_or(|old| numbers[kind].get(&old) == Some(&old)))
    });
    if unchanged && !written.contains('-') {
        return Ok(line.into());
    }

    let mut words = written.split_whitespace();
    let mut out: Vec<String> = words.by_ref().take(head).map(String::from).collect();
    for (word, one) in words.zip(named) {
        let fields = word.split('/').zip(one).zip(numbers);
        let fields = fields.map(|((field, old), numbers)| match old {
            Some(old) => numbers
                .get(old)
                .map(|&new| (new + 1).to_string())
                .ok_or("a line lost its point"),
            None => Ok(field.to_string()),
        });
        out.push(fields.collect::<Result<Vec<_>, _>>()?.join("/"));
    }
    Ok(out.join(" "))
}

// ----------------------------------------------------------------------
/// The point of the file that a point of the part still is.
// ----------------------------------------------------------------------
fn point_of(origin: Option<&crate::carry::Origin>, point: usize) -> Option<usize> {
    match origin?.points.get(point)?[..] {
        [(from, _)] => Some(from as usize),
        _ => None,
    }
}

fn write_corner(text: &mut String, point: usize, uv: Option<usize>, normal: Option<usize>) {
    let _ = match (uv, normal) {
        (Some(uv), Some(normal)) => write!(text, " {point}/{uv}/{normal}"),
        (Some(uv), None) => write!(text, " {point}/{uv}"),
        (None, Some(normal)) => write!(text, " {point}//{normal}"),
        (None, None) => write!(text, " {point}"),
    };
}

// --------------------------------------------------------------------------------
/// A `v` line with its three places replaced and what follows them kept.
// --------------------------------------------------------------------------------
fn vertex(line: &str, [x, y, z]: [f64; 3]) -> String {
    let mut out = format!("v {x} {y} {z}");
    for word in line.split_whitespace().skip(4) {
        out.push(' ');
        out.push_str(word);
    }
    out
}

fn numbers(text: &str) -> Option<Vec<f64>> {
    text.split('#')
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .map(|word| word.parse().ok().filter(|x: &f64| x.is_finite()))
        .collect()
}

// --------------------------------------------------------------------------------
/// The number that a word of a face stands for: from 1 on, or back from the
/// last one.
// --------------------------------------------------------------------------------
fn number(word: &str, count: usize) -> Option<usize> {
    match word.parse::<i64>().ok()? {
        0 => None,
        n if n > 0 => Some(n as usize - 1).filter(|&n| n < count),
        n => count.checked_sub(n.unsigned_abs() as usize),
    }
}

// ------------------------------------------------------------
/// The files that a .mtl names as its textures.
// ------------------------------------------------------------
pub fn textures(library: &[u8]) -> BTreeSet<String> {
    let named = |line: &str| {
        let (word, rest) = line.trim().split_once(char::is_whitespace)?;
        let word = word.to_ascii_lowercase();
        let picture = word.starts_with("map_") && word != "map_aat"
            || ["bump", "disp", "decal", "refl", "norm"].contains(&word.as_str());
        if !picture {
            return None;
        }

        // Options come first, each with its values; the name after them may hold blanks.
        let mut rest = rest.trim_start();
        while let Some((option, mut after)) = rest.split_once(char::is_whitespace)
            && option.starts_with('-')
        {
            let values = match option {
                "-o" | "-s" | "-t" => 3,
                "-mm" => 2,
                _ => 1,
            };
            for taken in 0..values {
                after = after.trim_start();
                let Some((value, next)) = after.split_once(char::is_whitespace) else {
                    break;
                };
                // The second and third number of -o, -s and -t may be left out.
                if taken > 0 && value.parse::<f64>().is_err() {
                    break;
                }
                after = next;
            }

            rest = after.trim_start();
        }

        Some(rest.to_string())
    };
    String::from_utf8_lossy(library)
        .lines()
        .filter_map(named)
        .collect()
}

// region: a new file

// --------------------------------------------------------------------------------
/// The colour of each point as an .obj holds it, sRGB encoded, where the mesh
/// has one.
// --------------------------------------------------------------------------------
fn colors(mesh: &Mesh) -> Option<Vec<[f32; 4]>> {
    // Programs name theirs differently; the one named as .obj files are read goes first.
    let attribute = mesh
        .attributes
        .iter()
        .filter(|a| a.width == 4 && a.domain == Domain::Point)
        .filter(|a| !matches!(a.values, Values::U32(_) | Values::Bool(_)))
        .min_by_key(|a| a.name != "Color")?;
    // Bytes are sRGB encoded already.
    let encoded = |[r, g, b, a]: [f32; 4]| [from_linear(r), from_linear(g), from_linear(b), a];
    Some(match &attribute.values {
        Values::F32(values) => values
            .as_chunks::<4>()
            .0
            .iter()
            .copied()
            .map(encoded)
            .collect(),
        Values::U8(values) => values
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| c.map(|x| f32::from(x) / 255.0))
            .collect(),
        Values::U16(values) => values
            .as_chunks::<4>()
            .0
            .iter()
            .map(|c| encoded(c.map(|x| f32::from(x) / 65535.0)))
            .collect(),
        Values::U32(_) | Values::Bool(_) => return None,
    })
}

// --------------------------------------------------------------------------------
/// A new file of the model. An .obj has no hierarchy, so the points are
/// where they are in the world. Returns the text and what the format
/// does not hold.
// --------------------------------------------------------------------------------
pub fn export(model: &Model, up: Up) -> (Vec<u8>, Vec<String>) {
    let (out, notes) = written(model, up, 1.0, [1; 3], false);
    (out.into_bytes(), notes)
}

// The objects of a model as the text of an .obj, with `scale` metres to its unit. `start` are the
// numbers that its first position, UV and normal get; `reset` says that materials were named above.
fn written(
    model: &Model,
    up: Up,
    scale: f64,
    start: [usize; 3],
    reset: bool,
) -> (String, Vec<String>) {
    let turn = |p: [f64; 3]| match up {
        Up::Y => y_up(p),
        Up::Z => p,
    };
    let mut out = String::new();
    let mut notes = BTreeSet::new();
    let mut count = start;
    for part in &model.parts {
        if part.mesh.faces() > 0 {
            continue;
        }
        notes.insert(match part.mesh.co.is_empty() {
            true => format!("part {} has no faces yet and is not written", part.name),
            false => format!(
                "part {} has no faces; its points and edges are not written",
                part.name
            ),
        });
    }
    let mut parts: Vec<_> = model
        .parts
        .iter()
        .filter(|part| part.mesh.faces() > 0)
        .collect();
    // Nothing takes a material back, so the parts without one come first.
    parts.sort_by_key(|part| !part.materials.is_empty());
    for part in parts {
        let mesh = &part.mesh;
        let _ = writeln!(out, "o {}", part.name);
        if reset && part.materials.is_empty() {
            out.push_str("usemtl\n");
        }
        let colored = colors(mesh);
        for (p, &co) in mesh.co.iter().enumerate() {
            let [x, y, z] = turn(in_world(model, part, co)).map(|x| x / scale);
            let _ = write!(out, "v {x} {y} {z}");
            if let Some([r, g, b, _]) = colored.as_ref().map(|colored| colored[p]) {
                let _ = write!(out, " {r} {g} {b}");
            }
            out.push('\n');
        }
        if let Some(uv) = mesh.uvs.first() {
            for [u, v] in &uv.at {
                let _ = writeln!(out, "vt {u} {}", 1.0 - v);
            }
        }
        let flipped = mirrored(model, part);
        if let Some(normal) = &mesh.normal {
            // Normals turn with the parts above, and are stretched the other way round.
            let [x, y, z] = axes(model, part);
            let across = [(y, z), (z, x), (x, y)].map(|(a, b)| super::cross(a, b));
            let side = if flipped { -1.0 } else { 1.0 };
            for n in normal {
                let sum = (0..3).fold([0.0; 3], |sum, i| {
                    add(sum, across[i].map(|x| x * f64::from(n[i]) * side))
                });
                let n = turn(normalized(sum)).map(|x| x as f32);
                let _ = writeln!(out, "vn {} {} {}", n[0], n[1], n[2]);
            }
        }

        let (mut material, mut smooth) = (None, None);
        for f in 0..mesh.faces() {
            let name = part.materials.get(usize::from(mesh.slot[f]));
            if name != material {
                if let Some(name) = name {
                    let _ = writeln!(out, "usemtl {name}");
                }
                material = name;
            }
            if smooth != Some(mesh.smooth[f]) {
                let _ = writeln!(out, "s {}", if mesh.smooth[f] { "1" } else { "off" });
                smooth = Some(mesh.smooth[f]);
            }
            out.push('f');
            let mut corners: Vec<usize> = mesh.span(f).collect();
            if flipped {
                corners[1..].reverse();
            }
            for corner in corners {
                let point = count[0] + mesh.corners[corner] as usize;
                let uv = (!mesh.uvs.is_empty()).then(|| count[1] + corner);
                let normal = mesh.normal.as_ref().map(|_| count[2] + corner);
                write_corner(&mut out, point, uv, normal);
            }
            out.push('\n');
        }
        count[0] += mesh.co.len();
        count[1] += mesh.uvs.first().map_or(0, |uv| uv.at.len());
        count[2] += mesh.normal.as_ref().map_or(0, Vec::len);

        if mesh.uvs.len() > 1 {
            notes.insert("only the first UV set is written".to_string());
        }
        if mesh.weights.is_some() {
            notes.insert("weights do not go into an .obj".into());
        }
        if !mesh.shapes.is_empty() {
            notes.insert("shape keys do not go into an .obj".into());
        }
        if mesh.attributes.len() > usize::from(colored.is_some()) {
            notes.insert(
                "of the attributes only one colour of the points is written, not colours of \
                 corners, seams or others"
                    .into(),
            );
        }
        if part.parent.is_some() {
            notes.insert("an .obj has no hierarchy; the parts are written where they stand".into());
        }
        if !part.materials.is_empty() {
            notes.insert("materials are written by name, without a .mtl file".into());
        }
    }
    (out, notes.into_iter().collect())
}

// endregion: a new file
