/* BLOCK_HEADER_BEGIN =======================================================================
File    : model.rs
Updated : 2026-12-31

# Description
The model of a work folder: parts, how they hang together, and the numbers that stay with their
parts, points and faces.

# Notes and constraints
Inside the folder Z is up and lengths are in metres. A number that was used is not used again.
========================================================================= BLOCK_HEADER_END */

use std::collections::{HashMap, HashSet};

use crate::carry::{Change, Lost, Origin, carried};
use crate::mesh::Mesh;

// ============================================================
/// Which way was up in the file a model came from.
// ============================================================
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Up {
    /// Y, as in glTF.
    Y,
    /// Z, as inside the folder.
    #[default]
    Z,
}

// ============================================================
/// Where a part is, seen from the part it hangs under.
// ============================================================
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Place {
    // ------------------------------------------------------------
    /// Where its origin is.
    // ------------------------------------------------------------
    pub translation: [f64; 3],

    // ------------------------------------------------------------
    /// How it is turned, as a quaternion x, y, z, w.
    // ------------------------------------------------------------
    pub rotation: [f64; 4],

    // ------------------------------------------------------------
    /// How large it is along its own axes.
    // ------------------------------------------------------------
    pub scale: [f64; 3],
}

impl Default for Place {
    fn default() -> Place {
        Place {
            translation: [0.0; 3],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [1.0; 3],
        }
    }
}

// ================================================================================
/// One part of a model: a mesh with a name and a place. A node of the
/// hierarchy without a mesh is a part whose mesh is empty.
// ================================================================================
#[derive(Clone, PartialEq, Debug)]
pub struct Part {
    pub(crate) id: u32,

    // ------------------------------------------------------------
    /// The name it is called by; no two parts share one.
    // ------------------------------------------------------------
    pub name: String,

    // ------------------------------------------------------------
    /// The number of the part it hangs under.
    // ------------------------------------------------------------
    pub parent: Option<u32>,

    // ------------------------------------------------------------
    /// Where it is under that part.
    // ------------------------------------------------------------
    pub place: Place,

    // ------------------------------------------------------------
    /// The materials that the slots of its faces stand for.
    // ------------------------------------------------------------
    pub materials: Vec<String>,

    // ------------------------------------------------------------
    /// Its mesh, in its own coordinates.
    // ------------------------------------------------------------
    pub mesh: Mesh,

    // ----------------------------------------------------------------------
    /// Where each element is in the file the part was read from; None
    /// for a part that was made here. A reader of a file sets it to
    /// `Origin::identity` and changes keep it up.
    // ----------------------------------------------------------------------
    pub origin: Option<Origin>,

    pub(crate) next_point: u32,
    pub(crate) next_face: u32,
    pub(crate) trail: Trail,
}

// ============================================================
/// What the reshapes of a part did to its numbers since it was read, for
/// what refers to them. Not a part of what the part is.
// ============================================================
#[derive(Clone, Debug, Default)]
pub(crate) struct Trail(pub(crate) Vec<Step>);

// ============================================================
/// What one reshape did to the numbers.
// ============================================================
#[derive(Clone, Debug, Default)]
pub(crate) struct Step {
    // Each new point with the old ones it came from and their shares.
    pub(crate) made: Vec<(u32, Vec<(u32, f64)>)>,
    // Each old point that is gone into another one, and that one.
    pub(crate) merged: HashMap<u32, u32>,
    // Each new face with the old one it was made of.
    pub(crate) faces: Vec<(u32, u32)>,
}

impl PartialEq for Trail {
    fn eq(&self, _: &Trail) -> bool {
        true
    }
}

// ======================================================================
/// A file that was brought into the folder, of which a copy is kept.
// ======================================================================
#[derive(Clone, PartialEq, Debug)]
pub struct Source {
    // ------------------------------------------------------------
    /// The copy, as a path inside the folder.
    // ------------------------------------------------------------
    pub file: String,

    // ------------------------------------------------------------
    /// Where it was taken from.
    // ------------------------------------------------------------
    pub from: String,

    // ------------------------------------------------------------
    /// What one unit of the file is in metres.
    // ------------------------------------------------------------
    pub scale: f64,

    // ----------------------------------------------------------------------
    /// Whether it was opened to be changed: `save` writes it, and the
    /// parts that have an origin table lead to it.
    // ----------------------------------------------------------------------
    pub opened: bool,
}

// ============================================================
/// The parts of a model.
// ============================================================
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Model {
    // ------------------------------------------------------------
    /// The up axis of the file the model was read from.
    // ------------------------------------------------------------
    pub up: Up,

    // ------------------------------------------------------------
    /// The parts in the order they were added.
    // ------------------------------------------------------------
    pub parts: Vec<Part>,

    // ------------------------------------------------------------
    /// The files it was brought in from.
    // ------------------------------------------------------------
    pub sources: Vec<Source>,

    // ----------------------------------------------------------------------
    /// What a file that was just read holds in another form than the model
    /// does, to be said again when it is written. Not kept in the folder.
    // ----------------------------------------------------------------------
    pub left_out: Vec<String>,

    pub(crate) next_part: u32,
}

impl Part {
    // ------------------------------------------------------------
    /// The number of the part, which never changes.
    // ------------------------------------------------------------
    pub fn id(&self) -> u32 {
        self.id
    }
}

impl Model {
    // region: parts

    // ----------------------------------------------------------------------
    /// Add a part and give it its number, which is returned. The points
    /// and faces keep the numbers that the mesh has.
    // ----------------------------------------------------------------------
    pub fn add_part(&mut self, name: &str, mesh: Mesh) -> u32 {
        let id = self.next_part;
        self.next_part += 1;
        let after = |ids: &[u32]| ids.iter().max().map_or(0, |&id| id + 1);
        self.parts.push(Part {
            id,
            name: name.into(),
            parent: None,
            place: Place::default(),
            materials: Vec::new(),
            origin: None,
            next_point: after(&mesh.point_id),
            next_face: after(&mesh.face_id),
            trail: Trail::default(),
            mesh,
        });
        id
    }

    // ------------------------------------------------------------
    /// The part with a number.
    // ------------------------------------------------------------
    pub fn part(&self, id: u32) -> Option<&Part> {
        self.parts.iter().find(|part| part.id == id)
    }

    // ------------------------------------------------------------
    /// The part with a number, to change it.
    // ------------------------------------------------------------
    pub fn part_mut(&mut self, id: u32) -> Option<&mut Part> {
        self.parts.iter_mut().find(|part| part.id == id)
    }

    // ------------------------------------------------------------
    /// The part with a name.
    // ------------------------------------------------------------
    pub fn part_named(&self, name: &str) -> Option<&Part> {
        self.parts.iter().find(|part| part.name == name)
    }

    // endregion: parts

    // region: changing meshes

    // ----------------------------------------------------------------------
    /// Put the mesh that a computation made in the place of the mesh of
    /// a part. Values are taken over by the origin table of the change,
    /// kept elements keep their numbers and new ones get new numbers.
    /// Returns what did not come along. On an error nothing changes.
    // ----------------------------------------------------------------------
    pub fn reshape(&mut self, id: u32, change: &Change) -> Result<Vec<Lost>, String> {
        let part = self
            .part_mut(id)
            .ok_or_else(|| format!("there is no part number {id}"))?;
        let (mut mesh, lost) = carried(&part.mesh, change)?;
        let (mut next_point, mut next_face) = (part.next_point, part.next_face);
        let numbers = |keeps: &[Option<u32>], old: &[u32], next: &mut u32| {
            let one = |kept: &Option<u32>| match kept {
                Some(kept) => old[*kept as usize],
                None => {
                    *next += 1;
                    *next - 1
                }
            };
            keeps.iter().map(one).collect::<Vec<u32>>()
        };
        mesh.point_id = numbers(&change.keeps_points, &part.mesh.point_id, &mut next_point);
        mesh.face_id = numbers(&change.keeps_faces, &part.mesh.face_id, &mut next_face);
        mesh.check()?;

        let step = step(&part.mesh, &mesh, change);
        part.trail.0.push(step);
        part.origin = part
            .origin
            .as_ref()
            .map(|origin| origin.then(&change.origin));
        (part.next_point, part.next_face) = (next_point, next_face);
        part.mesh = mesh;
        Ok(lost)
    }

    // endregion: changing meshes

    // region: checks

    // ----------------------------------------------------------------------
    /// Whether the parts, their names, their hierarchy, their meshes and
    /// their numbers are in order.
    // ----------------------------------------------------------------------
    pub fn check(&self) -> Result<(), String> {
        let (mut ids, mut names) = (HashSet::new(), HashSet::new());
        for part in &self.parts {
            if part.name.is_empty() || !names.insert(part.name.as_str()) {
                return Err(format!(
                    "two parts are named '{}', or one has no name",
                    part.name
                ));
            }
            if !ids.insert(part.id) || part.id >= self.next_part {
                return Err(format!(
                    "the number of part {} is used twice or was never given",
                    part.name
                ));
            }
        }

        for part in &self.parts {
            self.check_part(part)
                .map_err(|e| format!("part {}: {e}", part.name))?;
        }
        Ok(())
    }

    fn check_part(&self, part: &Part) -> Result<(), String> {
        let mut above = part.parent;
        for _ in 0..self.parts.len() {
            let Some(id) = above else { break };
            above = self
                .part(id)
                .ok_or("it hangs under a part that is not there")?
                .parent;
        }
        if above.is_some() {
            return Err("it hangs under itself".into());
        }

        let place = &part.place;
        let numbers = place
            .translation
            .iter()
            .chain(&place.rotation)
            .chain(&place.scale);
        if !numbers.copied().all(f64::is_finite) {
            return Err("its place has a number that is not finite".into());
        }

        let mesh = &part.mesh;
        mesh.check()?;
        let given = |ids: &[u32], next: u32| ids.iter().all(|&id| id < next);
        if !given(&mesh.point_id, part.next_point) || !given(&mesh.face_id, part.next_face) {
            return Err(
                "a point or face has a number that was never given; new ones come from reshape"
                    .into(),
            );
        }
        if mesh
            .slot
            .iter()
            .any(|&slot| usize::from(slot) >= part.materials.len().max(1))
        {
            return Err("a face has a material slot that the part does not have".into());
        }

        match &part.origin {
            Some(origin) => origin.check([mesh.co.len(), mesh.faces(), mesh.corners.len()], None),
            None => Ok(()),
        }
    }

    // endregion: checks
}

// ------------------------------------------------------------
/// What a change did to the numbers of a mesh.
// ------------------------------------------------------------
fn step(old: &Mesh, new: &Mesh, change: &Change) -> Step {
    let still: HashSet<u32> = change.keeps_points.iter().flatten().copied().collect();
    let mut out = Step::default();
    let mut merged: HashMap<u32, (f64, u32)> = HashMap::new();
    for (at, shares) in change.origin.points.iter().enumerate() {
        let number = new.point_id[at];
        if change.keeps_points[at].is_none() {
            let shares = shares
                .iter()
                .map(|&(from, share)| (old.point_id[from as usize], share));
            out.made.push((number, shares.collect()));
        }
        // A point that is nowhere else any more went into the one that has the most of it.
        for &(from, share) in shares.iter().filter(|share| !still.contains(&share.0)) {
            let into = merged
                .entry(old.point_id[from as usize])
                .or_insert((share, number));
            if share > into.0 {
                *into = (share, number);
            }
        }
    }
    out.merged = merged
        .into_iter()
        .map(|(from, (_, into))| (from, into))
        .collect();

    for (at, from) in change.origin.faces.iter().enumerate() {
        if change.keeps_faces[at].is_none()
            && let Some(from) = from
        {
            out.faces
                .push((new.face_id[at], old.face_id[*from as usize]));
        }
    }
    out
}
