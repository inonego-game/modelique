/* BLOCK_HEADER_BEGIN =======================================================================
File    : reference.rs
Updated : 2026-12-31

# Description
The model that a mesh is compared with and laid over: the one set for the folder, or else the
model as it was brought in.

# Notes and constraints
work/source/geometry.npz        the model as it was brought in; no step changes it
work/target/geometry.npz        a model set apart from the parts, when one was
work/target/pose.json           {"size": s, "turn": [9 numbers, by rows], "shift": [x,y,z]}: where
                                it stands, apart from its arrays so that moving it stores little
The arrays are co (n x 3, f64), corners and ends (u32), in folder coordinates.
========================================================================= BLOCK_HEADER_END */

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::folder::{Edit, View};
use crate::formats::{in_world, mirrored};
use crate::model::Model;
use crate::npz::{self, Array, Data};
use crate::paths::{SOURCE, TARGET, TARGET_POSE};
use crate::vec3::{matmul, times, transposed};

// ================================================================================
/// Where a thing stands: a point p is at turn * p * size + shift. So first the
/// size changes, then it is turned, both around the origin, and then it is moved.
// ================================================================================
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pose {
    // ------------------------------------------------------------
    /// How large it is.
    // ------------------------------------------------------------
    pub size: f64,

    // ------------------------------------------------------------
    /// How it is turned, by rows.
    // ------------------------------------------------------------
    pub turn: [[f64; 3]; 3],

    // ------------------------------------------------------------
    /// Where its origin goes.
    // ------------------------------------------------------------
    pub shift: [f64; 3],
}

// ============================================================
/// Points and faces to compare with, and where they stand.
// ============================================================
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Reference {
    // ------------------------------------------------------------
    /// Where each point is before the pose.
    // ------------------------------------------------------------
    pub co: Vec<[f64; 3]>,

    // ------------------------------------------------------------
    /// The points of all faces, one face after the other.
    // ------------------------------------------------------------
    pub corners: Vec<u32>,

    // ------------------------------------------------------------
    /// Where each face ends in `corners`.
    // ------------------------------------------------------------
    pub ends: Vec<u32>,

    // ------------------------------------------------------------
    /// Where it stands.
    // ------------------------------------------------------------
    pub pose: Pose,
}

impl Default for Pose {
    fn default() -> Pose {
        Pose::STILL
    }
}

impl Pose {
    // ------------------------------------------------------------
    /// Where nothing was moved.
    // ------------------------------------------------------------
    pub const STILL: Pose = Pose {
        size: 1.0,
        turn: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
        shift: [0.0; 3],
    };

    // ------------------------------------------------------------
    /// Where a point goes.
    // ------------------------------------------------------------
    pub fn at(&self, p: [f64; 3]) -> [f64; 3] {
        // Left as it is where nothing moves it, so that not even the last digit changes.
        if *self == Pose::STILL {
            return p;
        }

        [0, 1, 2].map(|row| {
            let turned: f64 = (0..3).map(|i| self.turn[row][i] * p[i]).sum();
            turned * self.size + self.shift[row]
        })
    }

    // ------------------------------------------------------------
    /// This one and then the next, as one.
    // ------------------------------------------------------------
    pub fn then(&self, next: &Pose) -> Pose {
        Pose {
            size: self.size * next.size,
            turn: matmul(&next.turn, &self.turn),
            shift: next.at(self.shift),
        }
    }

    // ------------------------------------------------------------
    /// The way back.
    // ------------------------------------------------------------
    pub fn back(&self) -> Pose {
        let (size, turn) = (1.0 / self.size, transposed(&self.turn));
        Pose {
            size,
            turn,
            shift: times(&turn, self.shift).map(|x| x * -size),
        }
    }

    fn text(&self) -> Vec<u8> {
        format!("{}\n", self.value()).into_bytes()
    }

    fn parse(text: &[u8]) -> Result<Pose, String> {
        let broken = || format!("{TARGET_POSE} cannot be read");
        let data: Value = serde_json::from_slice(text).map_err(|e| format!("{}: {e}", broken()))?;
        Pose::of_value(&data).ok_or_else(broken)
    }

    pub(crate) fn value(&self) -> Value {
        json!({"size": self.size, "turn": self.turn.concat(), "shift": self.shift})
    }

    pub(crate) fn of_value(data: &Value) -> Option<Pose> {
        let reals = |value: &Value| -> Option<Vec<f64>> {
            value.as_array()?.iter().map(Value::as_f64).collect()
        };
        let turn: [f64; 9] = reals(&data["turn"])?.try_into().ok()?;
        Some(Pose {
            size: data["size"].as_f64()?,
            turn: [0, 1, 2].map(|row| [0, 1, 2].map(|i| turn[row * 3 + i])),
            shift: reals(&data["shift"])?.try_into().ok()?,
        })
    }
}

impl Reference {
    // ----------------------------------------------------------------------
    /// The parts of a model where they are in the world, as they are now.
    /// The faces of a mirrored part are turned, so that all of them look
    /// outward.
    // ----------------------------------------------------------------------
    pub fn of(model: &Model) -> Reference {
        let mut out = Reference::default();
        for part in &model.parts {
            let (points, before) = (out.co.len() as u32, out.corners.len() as u32);
            let world = part.mesh.co.iter().map(|&p| in_world(model, part, p));
            out.co.extend(world);
            out.corners
                .extend(part.mesh.corners.iter().map(|&point| points + point));
            if mirrored(model, part) {
                let mut start = before as usize;
                for &end in &part.mesh.ends {
                    let end = (before + end) as usize;
                    out.corners[start..end].reverse();
                    start = end;
                }
            }
            out.ends
                .extend(part.mesh.ends.iter().map(|&end| before + end));
        }
        out
    }

    // ------------------------------------------------------------
    /// Where each point stands.
    // ------------------------------------------------------------
    pub fn posed(&self) -> Vec<[f64; 3]> {
        self.co.iter().map(|&p| self.pose.at(p)).collect()
    }

    // ----------------------------------------------------------------------
    /// The bytes of its arrays; the pose is not in them.
    // ----------------------------------------------------------------------
    pub(crate) fn bytes(&self) -> Result<Vec<u8>, String> {
        npz::write(&[
            (
                "co".into(),
                Array::rows(3, Data::F64(self.co.as_flattened().to_vec())),
            ),
            (
                "corners".into(),
                Array::flat(Data::U32(self.corners.clone())),
            ),
            ("ends".into(), Array::flat(Data::U32(self.ends.clone()))),
        ])
    }

    // ------------------------------------------------------------
    /// Reads the arrays of the file at `path`.
    // ------------------------------------------------------------
    fn parse(bytes: &[u8], path: &str) -> Result<Reference, String> {
        let arrays: BTreeMap<String, Array> = npz::read(bytes)
            .map_err(|e| format!("{path}: {e}"))?
            .into_iter()
            .collect();
        let broken = |what: &str| format!("{path} has no usable {what}");
        let co = match arrays.get("co") {
            Some(Array {
                data: Data::F64(values),
                shape,
            }) if shape.get(1) == Some(&3) => values.as_chunks::<3>().0.to_vec(),
            _ => return Err(broken("co")),
        };
        let whole = |name: &str| match arrays.get(name) {
            Some(Array {
                data: Data::U32(values),
                ..
            }) => Ok(values.clone()),
            _ => Err(broken(name)),
        };
        let (corners, ends) = (whole("corners")?, whole("ends")?);

        let mut before = 0;
        for &end in &ends {
            if end < before + 3 || end as usize > corners.len() {
                return Err(broken("ends"));
            }

            before = end;
        }

        if before as usize != corners.len() || corners.iter().any(|&c| c as usize >= co.len()) {
            return Err(broken("corners"));
        }

        Ok(Reference {
            co,
            corners,
            ends,
            pose: Pose::default(),
        })
    }
}

// --------------------------------------------------------------------------------
/// The reference in the files that `bytes` gives: the one set for the folder,
/// or else the model as it was brought in; None when there is neither.
// --------------------------------------------------------------------------------
fn read(
    bytes: impl Fn(&str) -> Result<Option<Vec<u8>>, String>,
) -> Result<Option<Reference>, String> {
    if let Some(found) = bytes(TARGET)? {
        let mut reference = Reference::parse(&found, TARGET)?;
        if let Some(pose) = bytes(TARGET_POSE)? {
            reference.pose = Pose::parse(&pose)?;
        }
        return Ok(Some(reference));
    }

    bytes(SOURCE)?
        .map(|found| Reference::parse(&found, SOURCE))
        .transpose()
}

impl View<'_> {
    // ----------------------------------------------------------------------
    /// The reference model of the folder; None when there is none.
    // ----------------------------------------------------------------------
    pub fn reference(&self) -> Result<Option<Reference>, String> {
        read(|path| self.bytes(path))
    }
}

impl Edit {
    // ----------------------------------------------------------------------
    /// The reference model of the folder as it will be.
    // ----------------------------------------------------------------------
    pub fn reference(&self) -> Result<Option<Reference>, String> {
        read(|path| self.bytes(path))
    }

    // ----------------------------------------------------------------------
    /// Set a model to be the reference, in the place of the model as it
    /// was brought in or of one set before.
    // ----------------------------------------------------------------------
    pub fn put_reference(&mut self, reference: &Reference) -> Result<(), String> {
        self.write(TARGET, reference.bytes()?)?;
        self.write(TARGET_POSE, reference.pose.text())
    }

    // ----------------------------------------------------------------------
    /// Move the reference without storing its arrays again. Where none was
    /// set yet, the model as it was brought in is set first.
    // ----------------------------------------------------------------------
    pub fn put_reference_pose(&mut self, pose: Pose) -> Result<(), String> {
        if self.bytes(TARGET)?.is_none() {
            let reference = self
                .reference()?
                .ok_or("there is no reference model in this folder to move")?;
            self.write(TARGET, reference.bytes()?)?;
        }
        self.write(TARGET_POSE, pose.text())
    }
}
