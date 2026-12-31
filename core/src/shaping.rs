/* BLOCK_HEADER_BEGIN =======================================================================
File    : shaping.rs
Updated : 2026-12-31

# Description
What the mesh section remembers about a folder: the front side, settings, rules, plans and named
places, and for each part a reference shape of its points.

# Notes and constraints
work/shaping.json           {"front": "-y", ...}: the keys beside "front" belong to the section
work/shaping/<part>.npz     point (u32) and co (n x 3, f64, in the coordinates of the part)
Both are undone with the steps and are in no file that is saved or exported. The reference shape
goes along when the faces of its part change; a new point takes the mix of the points it came from.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, HashMap};

use serde_json::{Map, Value, json};

use crate::camera::Front;
use crate::folder::{Edit, View};
use crate::model::Part;
use crate::npz::{self, Array, Data};
use crate::paths::{BASE_SHAPES, SHAPING};
use crate::reference::Pose;

// The keys of what is remembered about parts for saving them.
const MADE: &str = "made_parts";
const STOOD: &str = "stood";

// ============================================================
/// What is kept about the folder as a whole.
// ============================================================
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Shaping {
    // ------------------------------------------------------------
    /// The values by their keys, the front among them.
    // ------------------------------------------------------------
    pub values: Map<String, Value>,
}

// ============================================================
/// A shape that the points of a part are compared with.
// ============================================================
#[derive(Clone, PartialEq, Debug, Default)]
pub struct BaseShape {
    // ------------------------------------------------------------
    /// The numbers of the points that have a place.
    // ------------------------------------------------------------
    pub points: Vec<u32>,

    // ------------------------------------------------------------
    /// Where each of them is in that shape.
    // ------------------------------------------------------------
    pub co: Vec<[f64; 3]>,
}

impl Shaping {
    // ------------------------------------------------------------
    /// The front side; -y unless one was set.
    // ------------------------------------------------------------
    pub fn front(&self) -> Result<Front, String> {
        match self.values.get("front") {
            None => Ok(Front::default()),
            Some(value) => value
                .as_str()
                .and_then(Front::parse)
                .ok_or_else(|| format!("{SHAPING} has a front that is none of -y, +y, -x, +x")),
        }
    }

    // ------------------------------------------------------------
    /// Sets the front side.
    // ------------------------------------------------------------
    pub fn set_front(&mut self, front: Front) {
        self.values.insert("front".into(), json!(front.name()));
    }

    // ----------------------------------------------------------------------
    /// The parts that were begun empty in the folder. `save` adds them to
    /// the file, unlike parts that were imported.
    // ----------------------------------------------------------------------
    pub fn made(&self) -> Vec<u32> {
        let ids = self.values.get(MADE).and_then(Value::as_array);
        let ids = ids.into_iter().flatten().filter_map(Value::as_u64);
        ids.filter_map(|id| u32::try_from(id).ok()).collect()
    }

    // ------------------------------------------------------------
    /// Remembers that a part was begun empty here.
    // ------------------------------------------------------------
    pub fn add_made(&mut self, part: u32) {
        let mut ids = self.made();
        ids.push(part);
        self.values.insert(MADE.into(), json!(ids));
    }

    // --------------------------------------------------------------------------------
    /// How the reference was moved from its own place to a part that was
    /// fitted onto it; None where it was not moved.
    // --------------------------------------------------------------------------------
    pub fn stood(&self, part: u32) -> Option<Pose> {
        let found = self.values.get(STOOD)?.get(part.to_string())?;
        Pose::of_value(found)
    }

    // ------------------------------------------------------------
    /// Remembers or, with None, forgets it.
    // ------------------------------------------------------------
    pub fn set_stood(&mut self, part: u32, pose: Option<Pose>) {
        let mut all = self.values.get(STOOD).and_then(Value::as_object).cloned();
        let all = all.get_or_insert_default();
        match pose.filter(|&pose| pose != Pose::default()) {
            Some(pose) => drop(all.insert(part.to_string(), pose.value())),
            None => drop(all.shift_remove(&part.to_string())),
        }
        match all.is_empty() {
            true => drop(self.values.shift_remove(STOOD)),
            false => drop(self.values.insert(STOOD.into(), Value::Object(all.clone()))),
        }
    }

    fn parse(text: Option<Vec<u8>>) -> Result<Shaping, String> {
        let Some(text) = text else {
            return Ok(Shaping::default());
        };
        let values =
            serde_json::from_slice(&text).map_err(|e| format!("{SHAPING} cannot be read: {e}"))?;
        Ok(Shaping { values })
    }
}

impl BaseShape {
    fn parse(bytes: &[u8], path: &str) -> Result<BaseShape, String> {
        let mut arrays: BTreeMap<String, Array> = npz::read(bytes)
            .map_err(|e| format!("{path}: {e}"))?
            .into_iter()
            .collect();
        let broken = |what: &str| format!("{path} has no usable {what}");
        let points = arrays
            .remove("point")
            .and_then(|array| array.to_integers::<u32>())
            .ok_or_else(|| broken("point"))?;
        let co = arrays
            .remove("co")
            .and_then(|array| array.to_f64())
            .ok_or_else(|| broken("co"))?;
        if co.len() != points.len() * 3 {
            return Err(broken("co"));
        }

        Ok(BaseShape {
            points,
            co: co.as_chunks::<3>().0.to_vec(),
        })
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        npz::write(&[
            ("point".into(), Array::flat(Data::U32(self.points.clone()))),
            (
                "co".into(),
                Array::rows(3, Data::F64(self.co.as_flattened().to_vec())),
            ),
        ])
    }

    // --------------------------------------------------------------------------------
    /// The shape in the points of its part now.
    // --------------------------------------------------------------------------------
    pub(crate) fn follow(&self, part: &Part) -> BaseShape {
        let mut places: HashMap<u32, [f64; 3]> = self
            .points
            .iter()
            .copied()
            .zip(self.co.iter().copied())
            .collect();
        for step in &part.trail.0 {
            for (new, shares) in &step.made {
                let all: f64 = shares.iter().map(|share| share.1).sum();
                let mix = shares.iter().try_fold([0.0; 3], |sum, (from, share)| {
                    let at = places.get(from)?;
                    Some([0, 1, 2].map(|i| sum[i] + share / all * at[i]))
                });
                if let Some(mix) = mix.filter(|_| all > 0.0) {
                    places.insert(*new, mix);
                }
            }
        }

        let (points, co) = part
            .mesh
            .point_id
            .iter()
            .filter_map(|&number| Some((number, *places.get(&number)?)))
            .unzip();
        BaseShape { points, co }
    }
}

// ------------------------------------------------------------
/// The path of the reference shape of a part.
// ------------------------------------------------------------
fn path(part: u32) -> String {
    format!("{BASE_SHAPES}/{part}.npz")
}

impl View<'_> {
    // ------------------------------------------------------------
    /// What is remembered about the folder.
    // ------------------------------------------------------------
    pub fn shaping(&self) -> Result<Shaping, String> {
        Shaping::parse(self.bytes(SHAPING)?)
    }

    // ------------------------------------------------------------
    /// The reference shape of a part, if it has one.
    // ------------------------------------------------------------
    pub fn base_shape(&self, part: u32) -> Result<Option<BaseShape>, String> {
        let path = path(part);
        self.bytes(&path)?
            .map(|bytes| BaseShape::parse(&bytes, &path))
            .transpose()
    }
}

impl Edit {
    // ------------------------------------------------------------
    /// What is remembered about the folder, as it will be.
    // ------------------------------------------------------------
    pub fn shaping(&self) -> Result<Shaping, String> {
        Shaping::parse(self.bytes(SHAPING)?)
    }

    // ------------------------------------------------------------
    /// Put this in the place of what is remembered.
    // ------------------------------------------------------------
    pub fn put_shaping(&mut self, shaping: &Shaping) -> Result<(), String> {
        let text = format!("{:#}\n", Value::Object(shaping.values.clone()));
        self.write(SHAPING, text.into_bytes())
    }

    // ------------------------------------------------------------
    /// The reference shape of a part, as it will be.
    // ------------------------------------------------------------
    pub fn base_shape(&self, part: u32) -> Result<Option<BaseShape>, String> {
        let path = path(part);
        self.bytes(&path)?
            .map(|bytes| BaseShape::parse(&bytes, &path))
            .transpose()
    }

    // ----------------------------------------------------------------------
    /// Set or drop the reference shape of a part.
    // ----------------------------------------------------------------------
    pub fn put_base_shape(&mut self, part: u32, shape: Option<&BaseShape>) -> Result<(), String> {
        match shape {
            Some(shape) => self.write(&path(part), shape.bytes()?),
            None => self.remove(&path(part)),
        }
    }
}
