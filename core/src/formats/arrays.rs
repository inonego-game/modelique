/* BLOCK_HEADER_BEGIN =======================================================================
File    : arrays.rs
Updated : 2026-12-31

# Description
A mesh as a program writes it: one .npz with the arrays of one part, as the work folder names them.

# Notes and constraints
`co`, `corners` and `ends` are needed; `point_id`, `face_id`, `edges`, `slot`, `smooth`, `normal`,
`uv_<n>`, `joints` with `weights`, and `shape_<name>_at` with `shape_<name>_delta` and
`shape_<name>_value` (0 where there is none) are taken where they are there. Z is up and lengths are
in metres.
========================================================================= BLOCK_HEADER_END */

use std::collections::BTreeMap;

use super::glb::set_name;
use super::{Options, Reading, y_up, z_up};
use crate::mesh::{Mesh, Shape, Uv, Weights};
use crate::model::{Model, Up};
use crate::npz::{self, Array, Data};

// As many as glTF can name.
const JOINTS: i32 = 1 << 16;

// ----------------------------------------------------------------------
/// Read the bytes of a file as one part with the given name.
// ----------------------------------------------------------------------
pub fn read(bytes: &[u8], name: &str, options: Options) -> Result<Reading, String> {
    let mut found: BTreeMap<String, Array> = npz::read(bytes)?.into_iter().collect();
    let up = options.up.unwrap_or(Up::Z);
    let turn = |p: [f64; 3]| match up {
        Up::Y => z_up(p),
        Up::Z => p,
    };

    let co = rows::<3, _>(&mut found, "co", Array::to_f64)?
        .ok_or("it has no array 'co'")?
        .into_iter()
        .map(|p| turn(p).map(|x| x * options.scale))
        .collect();
    let mut mesh = Mesh {
        co,
        ..Mesh::default()
    };
    mesh.corners = whole(&mut found, "corners")?.ok_or("it has no array 'corners'")?;
    mesh.ends = whole(&mut found, "ends")?.ok_or("it has no array 'ends'")?;
    let count = |n: usize| (0..n as u32).collect::<Vec<u32>>();
    mesh.point_id = whole(&mut found, "point_id")?.unwrap_or_else(|| count(mesh.co.len()));
    mesh.face_id = whole(&mut found, "face_id")?.unwrap_or_else(|| count(mesh.ends.len()));
    mesh.slot = found
        .remove("slot")
        .map(|a| {
            a.to_integers()
                .ok_or("the array 'slot' is not of whole numbers")
        })
        .transpose()?
        .unwrap_or_else(|| vec![0; mesh.ends.len()]);
    mesh.smooth = found
        .remove("smooth")
        .map(|a| a.to_bool().ok_or("the array 'smooth' is not of switches"))
        .transpose()?
        .unwrap_or_else(|| vec![false; mesh.ends.len()]);
    mesh.edges = match found.remove("edges") {
        Some(array) => array
            .to_integers::<u32>()
            .filter(|values| values.len() % 2 == 0)
            .ok_or("the array 'edges' is not of pairs of whole numbers")?
            .as_chunks::<2>()
            .0
            .to_vec(),
        None => Vec::new(),
    };
    mesh.normal = rows::<3, _>(&mut found, "normal", Array::to_f32)?.map(|normals| {
        normals
            .into_iter()
            .map(|n| turn(n.map(f64::from)).map(|x| x as f32))
            .collect()
    });
    for set in 0.. {
        let Some(at) = rows::<2, _>(&mut found, &format!("uv_{set}"), Array::to_f32)? else {
            break;
        };
        mesh.uvs.push(Uv {
            name: set_name("UVMap", set),
            at,
        });
    }

    let joints: Option<Vec<i32>> = found.get("joints").and_then(Array::to_integers);
    let weights = found.get("weights").and_then(Array::to_f32);
    if let (Some(joints), Some(weights)) = (joints, weights) {
        let width = joints.len() / mesh.co.len().max(1);
        let groups = joints
            .iter()
            .copied()
            .max()
            .map_or(0, |m| m.saturating_add(1));
        let groups = groups.max(0);
        // Each number up to the highest makes a group, which has a name.
        if groups > JOINTS {
            return Err(format!(
                "a joint number is over {JOINTS}, the most joints that are taken"
            ));
        }
        mesh.weights = Some(Weights {
            groups: (0..groups).map(|g| format!("group_{g}")).collect(),
            width: width.max(1),
            joints,
            weights,
        });
        found.remove("joints");
        found.remove("weights");
    }

    let names: Vec<String> = found
        .keys()
        .filter_map(|key| key.strip_prefix("shape_")?.strip_suffix("_at"))
        .map(String::from)
        .collect();
    for shape in names {
        let at = whole(&mut found, &format!("shape_{shape}_at"))?.unwrap_or_default();
        let delta = rows::<3, _>(&mut found, &format!("shape_{shape}_delta"), Array::to_f32)?
            .ok_or_else(|| format!("the shape key {shape} has places but no moves"))?
            .into_iter()
            .map(|d| turn(d.map(f64::from)).map(|x| (x * options.scale) as f32))
            .collect();
        let key = format!("shape_{shape}_value");
        let value = match found.remove(&key).map(|array| array.to_f32()) {
            None => 0.0,
            Some(Some(values)) if values.len() == 1 => values[0],
            Some(_) => return Err(format!("the array '{key}' is not one number")),
        };
        mesh.shapes.push(Shape {
            name: shape,
            value,
            at,
            delta,
        });
    }
    mesh.check()?;
    if mesh.faces() == 0 {
        return Err("it has no faces".into());
    }

    let slots = (mesh.slot.iter().copied().max()).map_or(0, |m| usize::from(m) + 1);
    let mut model = Model {
        up,
        ..Model::default()
    };
    let id = model.add_part(name, mesh);
    if let Some(part) = model.part_mut(id)
        && slots > 1
    {
        part.materials = (0..slots).map(|s| format!("material_{s}")).collect();
    }
    Ok(Reading {
        model,
        notes: found
            .into_keys()
            .map(|key| format!("the array '{key}' is not taken"))
            .collect(),
    })
}

// --------------------------------------------------------------------------------
/// The arrays of the one part of a model, for writing back the kind of file
/// it was opened from, whose bytes are `original`: what they hold beside
/// the mesh stays. `scale` is what a unit of that file is. Returns the
/// bytes and what did not stay.
// --------------------------------------------------------------------------------
pub fn write(model: &Model, scale: f64, original: &[u8]) -> Result<(Vec<u8>, Vec<String>), String> {
    let [part] = model.parts.as_slice() else {
        return Err("an .npz holds one part; use export for more".into());
    };
    let mesh = &part.mesh;
    let back = |p: [f64; 3]| match model.up {
        Up::Y => y_up(p),
        Up::Z => p,
    };
    let ids = |values: &[u32]| Array::flat(Data::U32(values.to_vec()));
    let mut out = vec![
        (
            "co".to_string(),
            Array::rows(
                3,
                Data::F64(
                    mesh.co
                        .iter()
                        .flat_map(|&p| back(p).map(|x| x / scale))
                        .collect(),
                ),
            ),
        ),
        ("corners".to_string(), ids(&mesh.corners)),
        ("ends".to_string(), ids(&mesh.ends)),
        ("point_id".to_string(), ids(&mesh.point_id)),
        ("face_id".to_string(), ids(&mesh.face_id)),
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
    if let Some(normal) = &mesh.normal {
        let turned = normal
            .iter()
            .flat_map(|n| back(n.map(f64::from)).map(|x| x as f32));
        let values = Data::F32(turned.collect());
        out.push(("normal".into(), Array::rows(3, values)));
    }
    for (set, uv) in mesh.uvs.iter().enumerate() {
        let values = Data::F32(uv.at.as_flattened().to_vec());
        out.push((format!("uv_{set}"), Array::rows(2, values)));
    }
    if let Some(weights) = &mesh.weights {
        let joints = Data::I32(weights.joints.clone());
        out.push(("joints".into(), Array::rows(weights.width, joints)));
        let much = Data::F32(weights.weights.clone());
        out.push(("weights".into(), Array::rows(weights.width, much)));
    }
    for shape in &mesh.shapes {
        out.push((format!("shape_{}_at", shape.name), ids(&shape.at)));
        let turned = shape
            .delta
            .iter()
            .flat_map(|d| back(d.map(f64::from)).map(|x| (x / scale) as f32));
        let delta = Data::F32(turned.collect());
        out.push((format!("shape_{}_delta", shape.name), Array::rows(3, delta)));
        if shape.value != 0.0 {
            let value = Data::F32(vec![shape.value]);
            out.push((format!("shape_{}_value", shape.name), Array::flat(value)));
        }
    }
    let notes = keep_beside(&mut out, mesh, original)?;
    Ok((npz::write(&out)?, notes))
}

// --------------------------------------------------------------------------------
/// Add the arrays of the original that are not of the mesh. Where the faces
/// changed, one that has a row for each point, corner, face or edge no
/// longer fits and is left out.
// --------------------------------------------------------------------------------
fn keep_beside(
    out: &mut Vec<(String, Array)>,
    mesh: &Mesh,
    original: &[u8],
) -> Result<Vec<String>, String> {
    let found: BTreeMap<String, Array> = npz::read(original)?.into_iter().collect();
    let rows = |name: &str| found.get(name).and_then(|a| a.shape.first().copied());
    let flat = |name: &str| found.get(name).and_then(Array::to_integers::<u32>);
    let same = rows("co") == Some(mesh.co.len())
        && flat("corners").as_ref() == Some(&mesh.corners)
        && flat("ends").as_ref() == Some(&mesh.ends);
    let counts: Vec<usize> = ["co", "corners", "ends", "edges"]
        .into_iter()
        .filter_map(rows)
        .collect();

    let mut notes = Vec::new();
    for (name, array) in found {
        if out.iter().any(|(written, _)| *written == name) {
            continue;
        }
        let by_element = array.shape.first().is_some_and(|n| counts.contains(n));
        match same || !by_element {
            true => out.push((name, array)),
            false => notes.push(format!(
                "the array '{name}' is left out: it has a row for each element of the faces that changed"
            )),
        }
    }
    Ok(notes)
}

// ----------------------------------------------------------------------
/// An array of rows of N numbers, taken out of what was found.
// ----------------------------------------------------------------------
fn rows<const N: usize, T: Copy + 'static>(
    found: &mut BTreeMap<String, Array>,
    name: &str,
    read: fn(&Array) -> Option<Vec<T>>,
) -> Result<Option<Vec<[T; N]>>, String> {
    let Some(array) = found.remove(name) else {
        return Ok(None);
    };

    let fits = array.shape.len() == 2 && array.shape[1] == N;
    let values = read(&array).filter(|_| fits);
    let values = values.ok_or_else(|| format!("the array '{name}' is not rows of {N} numbers"))?;
    Ok(Some(values.as_chunks::<N>().0.to_vec()))
}

fn whole(found: &mut BTreeMap<String, Array>, name: &str) -> Result<Option<Vec<u32>>, String> {
    let Some(array) = found.remove(name) else {
        return Ok(None);
    };

    let values = array.to_integers();
    values
        .map(Some)
        .ok_or_else(|| format!("the array '{name}' is not of whole numbers from 0 on"))
}
