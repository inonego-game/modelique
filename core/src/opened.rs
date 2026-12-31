/* BLOCK_HEADER_BEGIN =======================================================================
File    : opened.rs
Updated : 2026-12-31

# Description
Each part as it came into the folder from a file, kept apart from the history, so that it can be
compared with however far back that goes.

# Notes and constraints
work/opened/<part>.npz    co (n x 3, f64, in the coordinates of the part), corners, ends,
                          point_id, face_id, slot, smooth, place (translation 3, rotation 4,
                          scale 3), and normal and uv_<n> where the part had them
It is written once, with the part, and never changed. A part that a command made has none.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, HashSet};

use crate::folder::{Edit, View};
use crate::mesh::{Mesh, Uv};
use crate::model::{Model, Part, Place};
use crate::npz::{self, Array, Data};
use crate::paths::OPENED;

// ------------------------------------------------------------
/// The path of the record of a part.
// ------------------------------------------------------------
pub(crate) fn path(part: u32) -> String {
    format!("{OPENED}/{part}.npz")
}

// ------------------------------------------------------------
/// The record of a part as it is now.
// ------------------------------------------------------------
pub(crate) fn record(part: &Part) -> Result<Vec<u8>, String> {
    let mesh = &part.mesh;
    let place = &part.place;
    let place = [place.translation.as_slice(), &place.rotation, &place.scale].concat();
    let whole = |values: &[u32]| Array::flat(Data::U32(values.to_vec()));
    let mut arrays = vec![
        (
            "co".to_string(),
            Array::rows(3, Data::F64(mesh.co.as_flattened().to_vec())),
        ),
        ("corners".into(), whole(&mesh.corners)),
        ("ends".into(), whole(&mesh.ends)),
        ("point_id".into(), whole(&mesh.point_id)),
        ("face_id".into(), whole(&mesh.face_id)),
        ("slot".into(), Array::flat(Data::U16(mesh.slot.clone()))),
        (
            "smooth".into(),
            Array::flat(Data::Bool(mesh.smooth.clone())),
        ),
        ("place".into(), Array::flat(Data::F64(place))),
    ];
    if let Some(normal) = &mesh.normal {
        let normal = Data::F32(normal.as_flattened().to_vec());
        arrays.push(("normal".into(), Array::rows(3, normal)));
    }
    for (i, uv) in mesh.uvs.iter().enumerate() {
        let at = Data::F32(uv.at.as_flattened().to_vec());
        arrays.push((format!("uv_{i}"), Array::rows(2, at)));
    }
    npz::write(&arrays)
}

// ------------------------------------------------------------
/// The mesh and the place in a record.
// ------------------------------------------------------------
fn read(bytes: &[u8], path: &str, names: &[Uv]) -> Result<(Mesh, Place), String> {
    let arrays: BTreeMap<String, Array> = npz::read(bytes)
        .map_err(|e| format!("{path}: {e}"))?
        .into_iter()
        .collect();
    let broken = |what: &str| format!("{path} has no usable {what}");
    let reals = |name: &str| {
        let array = arrays.get(name).and_then(|array| array.to_f64());
        array.ok_or_else(|| broken(name))
    };
    let whole = |name: &str| {
        let array = arrays
            .get(name)
            .and_then(|array| array.to_integers::<u32>());
        array.ok_or_else(|| broken(name))
    };

    let mut mesh = Mesh {
        co: reals("co")?.as_chunks::<3>().0.to_vec(),
        corners: whole("corners")?,
        ends: whole("ends")?,
        point_id: whole("point_id")?,
        face_id: whole("face_id")?,
        slot: arrays
            .get("slot")
            .and_then(|array| array.to_integers::<u16>())
            .ok_or_else(|| broken("slot"))?,
        smooth: arrays
            .get("smooth")
            .and_then(|array| array.to_bool())
            .ok_or_else(|| broken("smooth"))?,
        ..Mesh::default()
    };
    let small = |name: &str| arrays.get(name).and_then(|array| array.to_f32());
    mesh.normal = small("normal").map(|normal| normal.as_chunks::<3>().0.to_vec());
    for i in 0.. {
        let Some(at) = small(&format!("uv_{i}")) else {
            break;
        };
        mesh.uvs.push(Uv {
            // Names are not recorded; those of now stand in.
            name: names
                .get(i)
                .map_or_else(|| format!("uv_{i}"), |uv| uv.name.clone()),
            at: at.as_chunks::<2>().0.to_vec(),
        });
    }
    mesh.check().map_err(|e| format!("{path}: {e}"))?;

    let place: [f64; 10] = reals("place")?.try_into().map_err(|_| broken("place"))?;
    let [tx, ty, tz, x, y, z, w, a, b, c] = place;
    let place = Place {
        translation: [tx, ty, tz],
        rotation: [x, y, z, w],
        scale: [a, b, c],
    };
    Ok((mesh, place))
}

// --------------------------------------------------------------------------------
/// The model of now with each part as it came in. A part that did not come
/// from a file is left out, unless one hangs under it; it is then empty.
// --------------------------------------------------------------------------------
fn opened(now: &Model, records: &BTreeMap<u32, Vec<u8>>) -> Result<Model, String> {
    let mut out = now.clone();
    for part in &mut out.parts {
        let id = part.id();
        match records.get(&id) {
            Some(bytes) => {
                let (mesh, place) = read(bytes, &path(id), &part.mesh.uvs)?;
                part.mesh = mesh;
                part.place = place;
            }
            None => part.mesh = Mesh::default(),
        }
        part.origin = None;
    }

    let mut held: HashSet<u32> = records.keys().copied().collect();
    for part in &now.parts {
        let mut above = records.contains_key(&part.id()).then_some(part.parent);
        for _ in 0..now.parts.len() {
            let Some(Some(id)) = above else { break };
            held.insert(id);
            above = now.part(id).map(|part| part.parent);
        }
    }
    out.parts.retain(|part| held.contains(&part.id()));
    Ok(out)
}

impl View<'_> {
    // --------------------------------------------------------------------------------
    /// The records of the parts as they came in, to make the model of them
    /// from the model of now after `read`.
    // --------------------------------------------------------------------------------
    pub fn load_opened(
        &self,
    ) -> Result<impl FnOnce(&Model) -> Result<Model, String> + use<>, String> {
        let mut records = BTreeMap::new();
        for file in self.list(OPENED)? {
            let id = file
                .strip_prefix(OPENED)
                .and_then(|name| name.strip_prefix('/')?.strip_suffix(".npz"))
                .and_then(|name| name.parse::<u32>().ok());
            if let Some(id) = id
                && let Some(bytes) = self.bytes(&file)?
            {
                records.insert(id, bytes);
            }
        }
        Ok(move |now: &Model| opened(now, &records))
    }
}

impl Edit {
    // ----------------------------------------------------------------------
    /// Record a part as it came in from a file. A record that is there
    /// stays as it is.
    // ----------------------------------------------------------------------
    pub fn put_opened(&mut self, part: &Part) -> Result<(), String> {
        let path = path(part.id());
        match self.bytes(&path)? {
            Some(_) => Ok(()),
            None => self.write(&path, record(part)?),
        }
    }
}
