/* BLOCK_HEADER_BEGIN =======================================================================
File    : layout.rs
Updated : 2026-12-31

# Description
The files that a model is in a work folder, and the way there and back.

# Notes and constraints
work/scene.json                 the parts, their names and places and the next numbers
work/mesh/<part>/geometry.npz   the arrays of the mesh
work/mesh/<part>/shapes.npz     shape keys, when there are any, and their values where not 0
work/mesh/<part>/origin.npz     where each element is in the file it was read from, when it was read
work/source/geometry.npz        the model as it was brought in: co (n x 3, in the world), corners, ends
In the folder Z is up. In `uv_<n>` (0, 0) is the top left pixel of a picture and V runs down; a normal
map for them has +Y up.
The same model gives the same bytes. All that is read is checked.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Value, json};

use crate::carry::{Origin, Shares};
use crate::journal::Marks;
use crate::mesh::{Attribute, Domain, Mesh, Mix, Shape, Uv, Values, Weights};
use crate::model::{Model, Part, Place, Source, Trail, Up};
use crate::npz::{self, Array, Data};
use crate::paths::{SCENE, holdable};

// ------------------------------------------------------------
/// The folder that holds the meshes.
// ------------------------------------------------------------
pub(crate) const MESHES: &str = "work/mesh";

const DOMAINS: [(Domain, &str); 4] = [
    (Domain::Point, "point"),
    (Domain::Edge, "edge"),
    (Domain::Face, "face"),
    (Domain::Corner, "corner"),
];
const MIXES: [(Mix, &str); 3] = [
    (Mix::Linear, "linear"),
    (Mix::Normalized, "normalized"),
    (Mix::Nearest, "nearest"),
];

// ------------------------------------------------------------
/// Every file of a model by its path in the work folder.
// ------------------------------------------------------------
pub(crate) fn files(model: &Model) -> Result<BTreeMap<String, Vec<u8>>, String> {
    let mut out = BTreeMap::new();
    let parts: Vec<Value> = model.parts.iter().map(written_part).collect();
    let up = match model.up {
        Up::Y => "y",
        Up::Z => "z",
    };
    let sources: Vec<Value> = model
        .sources
        .iter()
        .map(|source| {
            json!({
                "file": source.file, "from": source.from, "scale": source.scale,
                "opened": source.opened,
            })
        })
        .collect();
    let scene = json!({
        "up": up, "next_part": model.next_part, "sources": sources, "parts": parts,
    });
    out.insert(SCENE.into(), written_scene(&scene));

    for part in &model.parts {
        let file = |name: &str| format!("{MESHES}/{}/{name}.npz", part.id);
        out.insert(file("geometry"), npz::write(&geometry(&part.mesh))?);
        if !part.mesh.shapes.is_empty() {
            out.insert(file("shapes"), npz::write(&shapes(&part.mesh))?);
        }
        if let Some(origin) = &part.origin {
            out.insert(file("origin"), npz::write(&written_origin(origin))?);
        }
    }
    Ok(out)
}

// ----------------------------------------------------------------------
/// The model in the files that `bytes` gives by their paths.
// ----------------------------------------------------------------------
pub(crate) fn read(
    bytes: impl Fn(&str) -> Result<Option<Vec<u8>>, String>,
) -> Result<Model, String> {
    let text = bytes(SCENE)?.ok_or_else(|| format!("{SCENE} is missing"))?;
    let scene: Value =
        serde_json::from_slice(&text).map_err(|e| format!("{SCENE} cannot be read: {e}"))?;
    let broken = |what: &str| format!("{SCENE} has no usable {what}");
    let up = match scene["up"].as_str() {
        Some("y") => Up::Y,
        Some("z") => Up::Z,
        _ => return Err(broken("up")),
    };
    let next_part = small(&scene["next_part"]).ok_or_else(|| broken("next_part"))?;
    let mut model = Model {
        up,
        parts: Vec::new(),
        sources: Vec::new(),
        left_out: Vec::new(),
        next_part,
    };

    for entry in scene["sources"].as_array().into_iter().flatten() {
        let source = || {
            Some(Source {
                file: entry["file"].as_str()?.into(),
                from: entry["from"].as_str()?.into(),
                scale: entry["scale"].as_f64().filter(|&scale| scale > 0.0)?,
                opened: entry["opened"].as_bool()?,
            })
        };
        let source = source().ok_or_else(|| broken("source"))?;
        // The path leads to a file that is read; it stays inside the folder.
        holdable(&source.file).map_err(|_| broken("source"))?;
        model.sources.push(source);
    }

    // A part, or a shape key of one, that is listed twice is refused before anything is loaded for it, so that
    // a short list cannot ask for more than the files hold.
    let mut ids = HashSet::new();
    for entry in scene["parts"].as_array().ok_or_else(|| broken("parts"))? {
        let id = small(&entry["id"]).ok_or_else(|| broken("id of a part"))?;
        if id >= next_part || !ids.insert(id) {
            return Err(broken(
                "id of a part: one is listed twice or was never given",
            ));
        }
        let file = |name: &str| format!("{MESHES}/{id}/{name}.npz");
        let arrays = |name: &str| -> Result<Option<Arrays>, String> {
            let path = file(name);
            let found = bytes(&path)?.map(|bytes| npz::read(&bytes)).transpose();
            let found = found.map_err(|e| format!("{path}: {e}"))?;
            Ok(found.map(|arrays| Arrays {
                path,
                arrays: arrays.into_iter().collect(),
            }))
        };

        let geometry =
            arrays("geometry")?.ok_or_else(|| format!("{} is missing", file("geometry")))?;
        let mut part = read_part(entry, id, &geometry)
            .ok_or_else(|| broken(&format!("entry for part {id}")))??;

        let names = texts(&entry["shapes"]).ok_or_else(|| broken("shapes"))?;
        if names.iter().collect::<HashSet<_>>().len() != names.len() {
            return Err(broken("shapes: one is listed twice"));
        }
        if !names.is_empty() {
            let shapes =
                arrays("shapes")?.ok_or_else(|| format!("{} is missing", file("shapes")))?;
            for name in names {
                let at = shapes.integers(&format!("shape_{name}_at"))?;
                let delta = shapes.tuples(&format!("shape_{name}_delta"))?;
                // None is written for 0, and folders from before values were kept have none.
                let key = format!("shape_{name}_value");
                let value = match shapes.arrays.contains_key(&key) {
                    true => shapes.taken(&key, |array| match array.to_f32()?[..] {
                        [value] => Some(value),
                        _ => None,
                    })?,
                    false => 0.0,
                };
                part.mesh.shapes.push(Shape {
                    name,
                    value,
                    at,
                    delta,
                });
            }
        }
        part.origin = arrays("origin")?
            .map(|arrays| read_origin(&arrays))
            .transpose()?;
        model.parts.push(part);
    }

    model.check()?;
    Ok(model)
}

// --------------------------------------------------------------------------------
/// The scene with its next numbers raised to the marks, and the marks raised
/// to them, so that no number is given twice even after a step that gave some
/// was taken back.
// --------------------------------------------------------------------------------
pub(crate) fn raised(scene: &[u8], marks: &mut Marks) -> Result<Vec<u8>, String> {
    let mut scene: Value =
        serde_json::from_slice(scene).map_err(|e| format!("{SCENE} cannot be read: {e}"))?;
    let raise = |value: &mut Value, mark: &mut u32| {
        *mark = (*mark).max(small(value).unwrap_or(0));
        *value = json!(*mark);
    };

    raise(&mut scene["next_part"], &mut marks.next_part);
    for part in scene["parts"].as_array_mut().into_iter().flatten() {
        let Some(id) = small(&part["id"]) else {
            continue;
        };
        let [points, faces] = marks.parts.entry(id).or_default();
        raise(&mut part["next_point"], points);
        raise(&mut part["next_face"], faces);
    }
    Ok(written_scene(&scene))
}

fn written_scene(scene: &Value) -> Vec<u8> {
    format!("{scene:#}\n").into_bytes()
}

// region: scene.json

fn written_part(part: &Part) -> Value {
    let mesh = &part.mesh;
    let names = |names: &mut dyn Iterator<Item = &String>| names.cloned().collect::<Vec<_>>();
    let attribute = |attribute: &Attribute| {
        let domain = DOMAINS
            .iter()
            .find(|domain| domain.0 == attribute.domain)
            .map(|domain| domain.1);
        let mix = MIXES
            .iter()
            .find(|mix| mix.0 == attribute.mix)
            .map(|mix| mix.1);
        json!({"name": attribute.name, "domain": domain, "mix": mix, "width": attribute.width})
    };
    let weights = mesh
        .weights
        .as_ref()
        .map(|weights| json!({"groups": weights.groups, "width": weights.width}));
    json!({
        "id": part.id,
        "name": part.name,
        "parent": part.parent,
        "place": {
            "translation": part.place.translation,
            "rotation": part.place.rotation,
            "scale": part.place.scale,
        },
        "materials": part.materials,
        "next_point": part.next_point,
        "next_face": part.next_face,
        "uvs": names(&mut mesh.uvs.iter().map(|uv| &uv.name)),
        "attributes": mesh.attributes.iter().map(attribute).collect::<Vec<_>>(),
        "weights": weights,
        "shapes": names(&mut mesh.shapes.iter().map(|shape| &shape.name)),
    })
}

fn small(value: &Value) -> Option<u32> {
    value.as_u64().and_then(|number| u32::try_from(number).ok())
}

fn texts(value: &Value) -> Option<Vec<String>> {
    value
        .as_array()?
        .iter()
        .map(|text| text.as_str().map(String::from))
        .collect()
}

fn reals<const N: usize>(value: &Value) -> Option<[f64; N]> {
    value
        .as_array()?
        .iter()
        .map(Value::as_f64)
        .collect::<Option<Vec<_>>>()?
        .try_into()
        .ok()
}

// --------------------------------------------------------------------------------
/// A part from its entry and its geometry; None when the entry is not as it
/// should be.
// --------------------------------------------------------------------------------
fn read_part(entry: &Value, id: u32, geometry: &Arrays) -> Option<Result<Part, String>> {
    let parent = match &entry["parent"] {
        Value::Null => None,
        value => Some(small(value)?),
    };
    let place = &entry["place"];
    let place = Place {
        translation: reals(&place["translation"])?,
        rotation: reals(&place["rotation"])?,
        scale: reals(&place["scale"])?,
    };
    let uvs = texts(&entry["uvs"])?;
    let mut attributes = Vec::new();
    for attribute in entry["attributes"].as_array()? {
        let domain = DOMAINS
            .iter()
            .find(|domain| attribute["domain"] == domain.1)?
            .0;
        let mix = MIXES.iter().find(|mix| attribute["mix"] == mix.1)?.0;
        let width = attribute["width"].as_u64()? as usize;
        attributes.push((attribute["name"].as_str()?.to_string(), domain, mix, width));
    }
    let weights = match &entry["weights"] {
        Value::Null => None,
        weights => Some((
            texts(&weights["groups"])?,
            weights["width"].as_u64()? as usize,
        )),
    };
    let (name, materials) = (
        entry["name"].as_str()?.to_string(),
        texts(&entry["materials"])?,
    );
    let (next_point, next_face) = (small(&entry["next_point"])?, small(&entry["next_face"])?);

    Some(
        read_mesh(geometry, uvs, attributes, weights).map(|mesh| Part {
            id,
            name,
            parent,
            place,
            materials,
            mesh,
            origin: None,
            next_point,
            next_face,
            trail: Trail::default(),
        }),
    )
}

// endregion: scene.json

// region: arrays

// ================================================================================
/// The arrays of one .npz, to be taken out by name with the kind that is
/// needed.
// ================================================================================
struct Arrays {
    path: String,
    arrays: HashMap<String, Array>,
}

impl Arrays {
    fn get(&self, name: &str) -> Result<&Array, String> {
        self.arrays
            .get(name)
            .ok_or_else(|| format!("{} has no array {name}", self.path))
    }

    fn taken<T>(&self, name: &str, take: impl Fn(&Array) -> Option<T>) -> Result<T, String> {
        take(self.get(name)?).ok_or_else(|| {
            format!(
                "{}: the array {name} has numbers of a wrong kind",
                self.path
            )
        })
    }

    fn integers<T: TryFrom<i64>>(&self, name: &str) -> Result<Vec<T>, String> {
        self.taken(name, Array::to_integers)
    }

    // ------------------------------------------------------------
    /// Rows of `N` numbers.
    // ------------------------------------------------------------
    fn rows<T: Copy, const N: usize>(
        &self,
        name: &str,
        values: Vec<T>,
    ) -> Result<Vec<[T; N]>, String> {
        let (chunks, rest) = values.as_chunks::<N>();
        match rest.is_empty() && self.get(name)?.shape.last() == Some(&N) {
            true => Ok(chunks.to_vec()),
            false => Err(format!(
                "{}: the array {name} is not of rows of {N}",
                self.path
            )),
        }
    }

    fn tuples<const N: usize>(&self, name: &str) -> Result<Vec<[f32; N]>, String> {
        let values = self.taken(name, Array::to_f32)?;
        self.rows(name, values)
    }
}

fn geometry(mesh: &Mesh) -> Vec<(String, Array)> {
    let ids = |values: &[u32]| Array::flat(Data::U32(values.to_vec()));
    let mut out = vec![
        (
            "co".to_string(),
            Array::rows(3, Data::F64(mesh.co.as_flattened().to_vec())),
        ),
        ("point_id".to_string(), ids(&mesh.point_id)),
        ("face_id".to_string(), ids(&mesh.face_id)),
        ("corners".to_string(), ids(&mesh.corners)),
        ("ends".to_string(), ids(&mesh.ends)),
        (
            "edges".to_string(),
            Array::rows(2, Data::U32(mesh.edges.as_flattened().to_vec())),
        ),
        (
            "slot".to_string(),
            Array::flat(Data::U16(mesh.slot.clone())),
        ),
        (
            "smooth".to_string(),
            Array::flat(Data::Bool(mesh.smooth.clone())),
        ),
    ];
    for (i, uv) in mesh.uvs.iter().enumerate() {
        out.push((
            format!("uv_{i}"),
            Array::rows(2, Data::F32(uv.at.as_flattened().to_vec())),
        ));
    }
    if let Some(normal) = &mesh.normal {
        out.push((
            "normal".into(),
            Array::rows(3, Data::F32(normal.as_flattened().to_vec())),
        ));
    }
    for (i, attribute) in mesh.attributes.iter().enumerate() {
        let data = match &attribute.values {
            Values::F32(values) => Data::F32(values.clone()),
            Values::U8(values) => Data::U8(values.clone()),
            Values::U16(values) => Data::U16(values.clone()),
            Values::U32(values) => Data::U32(values.clone()),
            Values::Bool(values) => Data::Bool(values.clone()),
        };
        let array = match attribute.width {
            1 => Array::flat(data),
            width => Array::rows(width, data),
        };
        out.push((format!("attr_{i}"), array));
    }
    if let Some(weights) = &mesh.weights {
        out.push((
            "joints".into(),
            Array::rows(weights.width, Data::I32(weights.joints.clone())),
        ));
        out.push((
            "weights".into(),
            Array::rows(weights.width, Data::F32(weights.weights.clone())),
        ));
    }
    out
}

type Named = (String, Domain, Mix, usize);

fn read_mesh(
    arrays: &Arrays,
    uvs: Vec<String>,
    attributes: Vec<Named>,
    weights: Option<(Vec<String>, usize)>,
) -> Result<Mesh, String> {
    let co = arrays.taken("co", Array::to_f64)?;
    let edges = arrays.integers("edges")?;
    let mut mesh = Mesh {
        co: arrays.rows("co", co)?,
        point_id: arrays.integers("point_id")?,
        face_id: arrays.integers("face_id")?,
        corners: arrays.integers("corners")?,
        ends: arrays.integers("ends")?,
        edges: arrays.rows("edges", edges)?,
        slot: arrays.integers("slot")?,
        smooth: arrays.taken("smooth", Array::to_bool)?,
        ..Mesh::default()
    };

    for (i, name) in uvs.into_iter().enumerate() {
        mesh.uvs.push(Uv {
            name,
            at: arrays.tuples(&format!("uv_{i}"))?,
        });
    }
    if arrays.arrays.contains_key("normal") {
        mesh.normal = Some(arrays.tuples("normal")?);
    }
    for (i, (name, domain, mix, width)) in attributes.into_iter().enumerate() {
        let key = format!("attr_{i}");
        let values = arrays.taken(&key, |array| {
            Some(match &array.data {
                Data::U8(values) => Values::U8(values.clone()),
                Data::U16(values) => Values::U16(values.clone()),
                Data::Bool(values) => Values::Bool(values.clone()),
                Data::F32(_) | Data::F64(_) => Values::F32(array.to_f32()?),
                _ => Values::U32(array.to_integers()?),
            })
        })?;
        mesh.attributes.push(Attribute {
            name,
            domain,
            mix,
            width,
            values,
        });
    }
    if let Some((groups, width)) = weights {
        let joints = arrays.integers("joints")?;
        let weights = arrays.taken("weights", Array::to_f32)?;
        mesh.weights = Some(Weights {
            groups,
            width,
            joints,
            weights,
        });
    }
    Ok(mesh)
}

fn shapes(mesh: &Mesh) -> Vec<(String, Array)> {
    let mut out = Vec::new();
    for shape in &mesh.shapes {
        out.push((
            format!("shape_{}_at", shape.name),
            Array::flat(Data::U32(shape.at.clone())),
        ));
        let delta = Data::F32(shape.delta.as_flattened().to_vec());
        out.push((format!("shape_{}_delta", shape.name), Array::rows(3, delta)));
        if shape.value != 0.0 {
            let value = Data::F32(vec![shape.value]);
            out.push((format!("shape_{}_value", shape.name), Array::flat(value)));
        }
    }
    out
}

// --------------------------------------------------------------------------------
/// The shares of each element as three arrays: where the row of each element
/// ends, and for every share where it is from and how large it is.
// --------------------------------------------------------------------------------
fn written_shares(name: &str, shares: &[Shares], out: &mut Vec<(String, Array)>) {
    let mut ends = Vec::with_capacity(shares.len());
    let (mut from, mut weight) = (Vec::new(), Vec::new());
    for row in shares {
        from.extend(row.iter().map(|share| share.0));
        weight.extend(row.iter().map(|share| share.1));
        ends.push(from.len() as u32);
    }
    out.push((format!("{name}_ends"), Array::flat(Data::U32(ends))));
    out.push((format!("{name}_from"), Array::flat(Data::U32(from))));
    out.push((format!("{name}_weight"), Array::flat(Data::F64(weight))));
}

fn written_origin(origin: &Origin) -> Vec<(String, Array)> {
    let mut out = Vec::new();
    written_shares("point", &origin.points, &mut out);
    written_shares("corner", &origin.corners, &mut out);
    let faces = origin
        .faces
        .iter()
        .map(|face| face.map_or(-1, i64::from))
        .collect();
    out.push(("face_from".into(), Array::flat(Data::I64(faces))));
    out
}

fn read_shares(name: &str, arrays: &Arrays) -> Result<Vec<Shares>, String> {
    let ends: Vec<u32> = arrays.integers(&format!("{name}_ends"))?;
    let from: Vec<u32> = arrays.integers(&format!("{name}_from"))?;
    let weight = arrays.taken(&format!("{name}_weight"), Array::to_f64)?;
    let mut start = 0;
    let mut out = Vec::with_capacity(ends.len());
    for end in ends {
        let span = start..end as usize;
        let row = from.get(span.clone()).zip(weight.get(span));
        let (from, weight) =
            row.ok_or_else(|| format!("{}: {name}_ends is out of order", arrays.path))?;
        out.push(from.iter().copied().zip(weight.iter().copied()).collect());
        start = end as usize;
    }
    Ok(out)
}

fn read_origin(arrays: &Arrays) -> Result<Origin, String> {
    let faces: Vec<i64> = arrays.integers("face_from")?;
    Ok(Origin {
        points: read_shares("point", arrays)?,
        faces: faces
            .into_iter()
            .map(|face| u32::try_from(face).ok())
            .collect(),
        corners: read_shares("corner", arrays)?,
    })
}

// endregion: arrays
