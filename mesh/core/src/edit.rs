/* BLOCK_HEADER_BEGIN =======================================================================
File    : edit.rs
Updated : 2026-12-31

# Description
A working mesh on its way to the next state of the folder: points that move, other faces, the
source that is set elsewhere, selections, locks and what is kept about them.

# Notes and constraints
`commit` writes all of it as one step, which one `undo` takes back, and tells which faults there are
more of than before. Until then the folder is as it was, whatever fails. What cannot be done is an
error that changes nothing.
========================================================================= BLOCK_HEADER_END */

use std::ops::Deref;

use serde_json::{Map, Value, json};

use modelique_core::carry::Origin;
use modelique_core::folder::{Edit, Folder};
use modelique_core::formats::turn_normals;
use modelique_core::model::Model;
use modelique_core::select::{POINTS, Selection, Selections};
use modelique_core::shaping::BaseShape;

use crate::faces::{Faults, Worse};
use crate::mesh::Mesh;
use crate::mirror::MIRRORED;
use crate::pose::Pose;
use crate::rebuild::{Rebuilt, away, finite, known};
use crate::vec3::*;
use crate::working::{Choice, Data, Region, Working, chosen};

// ------------------------------------------------------------
/// What came of a change that was written.
// ------------------------------------------------------------
pub struct Committed {
    // ------------------------------------------------------------
    /// The state the folder is at now.
    // ------------------------------------------------------------
    pub state: u64,

    // ------------------------------------------------------------
    /// Whether anything was different.
    // ------------------------------------------------------------
    pub changed: bool,

    // ----------------------------------------------------------------------
    /// Faults there are more of than before. Each prints as one line.
    // ----------------------------------------------------------------------
    pub worse: Vec<Worse>,
}

// ============================================================
/// A working mesh of a folder that is held for one change. It reads as
/// the mesh as it will be.
// ============================================================
pub struct Editing {
    pub(crate) edit: Edit,
    pub(crate) working: Working,
    // The mesh there was when a point first moved or the faces first changed, and where its points are now.
    first: Option<(Mesh, Vec<V3>)>,
    became: Option<Vec<Option<usize>>>,
}

impl Deref for Editing {
    type Target = Working;

    fn deref(&self) -> &Working {
        &self.working
    }
}

// ----------------------------------------------------------------------
/// Refuses a name that cannot stand for a selection or a picture.
// ----------------------------------------------------------------------
pub fn usable(name: &str) -> Result<(), String> {
    let odd = |c: char| c.is_control() || ",/\\:*?\"<>|".contains(c);
    if name.is_empty()
        || name.chars().count() > 60
        || name.starts_with(['.', '-'])
        || name.chars().any(odd)
    {
        return Err(format!(
            "'{name}' is no usable name: up to 60 characters without , / \\ : * ? \" < > | and with no . or - in front"
        ));
    }
    Ok(())
}

impl Editing {
    // region: construction

    // --------------------------------------------------------------------------------
    /// Hold the folder to change it from the state `state`, and read the
    /// chosen parts.
    // --------------------------------------------------------------------------------
    pub fn open(
        folder: &Folder,
        state: u64,
        choice: &Choice,
        notice: &mut dyn FnMut(&str),
    ) -> Result<Editing, String> {
        let edit = folder.edit(state, notice)?;
        let data = Data::of_edit(folder, &edit)?;
        let ids = chosen(&data, choice)?;
        let working = Working::new(folder.clone(), state, data, &ids, choice.one_side, None)?;
        Ok(Editing {
            edit,
            working,
            first: None,
            became: None,
        })
    }

    // endregion: construction

    // region: points

    // Where a section keeps a shape for every point: a point without one takes that of now before it moves.
    fn record_shapes(&mut self, moved: impl Fn(usize) -> bool) -> Result<(), String> {
        let working = &self.working;
        let local = working.local(&working.shape);
        let mut write = Vec::new();
        for (p, chosen) in working.parts.iter().enumerate() {
            let base = working.data.bases.get(&chosen.id);
            let base = base.into_iter().flat_map(|base| base.points.iter());
            let then = working.data.opened.part(chosen.id);
            let then = then.into_iter().flat_map(|part| part.mesh.point_id.iter());
            let known: std::collections::HashSet<u32> = base.chain(then).copied().collect();
            let missing = chosen
                .points
                .iter()
                .any(|(number, &v)| !known.contains(number) && moved(v));
            if missing {
                write.push((chosen.id, local[p].clone()));
            }
        }
        for (id, co) in write {
            self.put_shape(id, co)?;
        }
        Ok(())
    }

    fn put_shape(&mut self, id: u32, co: Vec<V3>) -> Result<(), String> {
        let part = self.working.data.model.part(id).ok_or("a part is gone")?;
        let shape = BaseShape {
            points: part.mesh.point_id.clone(),
            co,
        };
        self.edit.put_base_shape(id, Some(&shape))?;
        self.working.data.bases.insert(id, shape);
        Ok(())
    }

    fn remember(&mut self) {
        if self.first.is_none() {
            self.first = Some((self.working.mesh.clone(), self.working.co.clone()));
        }
    }

    // A mirrored part holds its normals itself, so they turn here with its points, not when it is saved.
    fn turn_held_normals(&self, model: &mut Model) {
        let mirrored = self.working.data.shaping.values.get(MIRRORED);
        for part in &mut model.parts {
            let Some(before) = self.working.data.model.part(part.id()) else {
                continue;
            };
            let held = mirrored.and_then(|kept| kept.get(part.id().to_string()));
            if held.is_some() && part.mesh.co != before.mesh.co {
                turn_normals(
                    &mut part.mesh,
                    &before.mesh,
                    &Origin::identity(&before.mesh),
                );
            }
        }
    }

    // Write points that are as they will be.
    fn place(&mut self, co: &[V3]) -> Result<(), String> {
        let mut model = self.working.data.model.clone();
        if self.working.write(&mut model, co)? == 0 {
            return Ok(());
        }
        self.turn_held_normals(&mut model);
        self.remember();
        self.edit.put_model(&model)?;
        // As they are stored, so that they are the same when read again.
        for (v, &now) in co.iter().enumerate() {
            if now.map(f64::to_bits) != self.working.co[v].map(f64::to_bits) {
                let seat = self.working.seats[v];
                let id = self.working.parts[seat.part].id;
                let part = model.part(id).ok_or("a part is gone")?;
                self.working.co[v] =
                    modelique_core::formats::in_world(&model, part, part.mesh.co[seat.at]);
            }
        }
        self.working.data.model = model;
        Ok(())
    }

    // --------------------------------------------------------------------------------
    /// Move points, given a place for every one. Those of locks may not
    /// move; moves are carried to the other half of a mirrored mesh. Named
    /// places stay where they are on the surface.
    // --------------------------------------------------------------------------------
    pub fn change(&mut self, co: Vec<V3>) -> Result<(), String> {
        let co = self.working.moved(co)?;
        let stations = self.stations();
        let was = &self.working.co;
        let moved: Vec<bool> = (0..co.len()).map(|v| away(was, &co, v)).collect();
        self.record_shapes(|v| moved[v])?;
        self.place(&co)?;
        // The shape stays, and a place is always on a face, so the nearest one will do and none is lost.
        self.settle(stations, f64::INFINITY)?;
        Ok(())
    }

    // ----------------------------------------------------------------------
    /// Move points together with the shape and the source that they are kept
    /// on, given where the points of these are now. A mesh with a source has
    /// to get it.
    // ----------------------------------------------------------------------
    pub fn reshape(
        &mut self,
        co: Vec<V3>,
        shape: Vec<V3>,
        source: Option<Vec<V3>>,
    ) -> Result<(), String> {
        let count = self.working.co.len();
        if shape.len() != count {
            return Err(format!(
                "the mesh has {count} points, but the shape {}",
                shape.len()
            ));
        }
        let had = self.working.source.as_ref().map(|source| source.co.len());
        if had != source.as_ref().map(Vec::len) {
            return Err(
                "the points of the source that were given are not those that the mesh is kept on"
                    .into(),
            );
        }
        finite(&shape)?;
        source.as_ref().map_or(Ok(()), |source| finite(source))?;
        let co = self.working.moved(co)?;
        let free = vec![false; count];
        let old = &self.working.shape;
        let shape =
            self.working
                .evened(&self.working.twins, &free, |v| away(old, &shape, v), &shape);

        if let Some(source) = source
            && let (Some(mut reference), Some(now)) = (
                self.working.data.reference.clone(),
                self.working.source.as_mut(),
            )
        {
            let back = reference.pose.back();
            let mut moved = false;
            for ((&was, &new), stored) in now.co.iter().zip(&source).zip(&mut reference.co) {
                if was != new {
                    *stored = back.at(new);
                    moved = true;
                }
            }
            if moved {
                self.edit.put_reference(&reference)?;
                self.working.data.reference = Some(reference);
                now.co = source;
            }
        }

        if shape != self.working.shape {
            let local = self.working.local(&shape);
            let changed: Vec<usize> = (0..count)
                .filter(|&v| shape[v] != self.working.shape[v])
                .collect();
            for (p, chosen) in self.working.parts.clone().iter().enumerate() {
                if changed.iter().any(|&v| self.working.seats[v].part == p) {
                    self.put_shape(chosen.id, local[p].clone())?;
                }
            }
            self.working.shape = shape;
        }
        self.place(&co)
    }

    // --------------------------------------------------------------------------------
    /// Set the source elsewhere as it is. Only where it stands is stored.
    // --------------------------------------------------------------------------------
    pub fn stand(&mut self, pose: &Pose) -> Result<(), String> {
        let source = self.working.source.as_ref().ok_or("there is no source")?;
        let co: Vec<V3> = source.co.iter().map(|&p| pose.at(p)).collect();
        finite(&co)?;
        let stood = self.working.stood.then(pose);
        self.edit.put_reference_pose(stood)?;
        self.working.data.reference = self.edit.reference()?;
        self.working.stood = stood;
        // Who looked at it from one side did so from the same side of it.
        self.turn_places(pose)?;
        if let Some(source) = &mut self.working.source {
            source.co = co;
        }
        Ok(())
    }

    // --------------------------------------------------------------------------------
    /// Remember for the parts that are worked on how the source was moved to
    /// them, so that `save` and `export` put them where it was before.
    // --------------------------------------------------------------------------------
    pub fn keep_stood(&mut self) -> Result<(), String> {
        let mut shaping = self.working.data.shaping.clone();
        let pose = self.working.stood;
        for chosen in self.working.parts() {
            shaping.set_stood(chosen.id, Some(pose));
        }
        self.edit.put_shaping(&shaping)?;
        self.working.data.shaping = shaping;
        Ok(())
    }

    // endregion: points

    // region: faces

    fn kept_points(selections: &Selections, name: &str, key: &str) -> usize {
        let found = selections.get(name).and_then(|s| s.kept.get(key));
        found
            .and_then(|value| value.get(POINTS))
            .and_then(Value::as_array)
            .map_or(0, Vec::len)
    }

    // ----------------------------------------------------------------------
    /// Put other faces in the place of all. Selections, shapes and what is
    /// kept go along. Returns what was lost. The mesh is then in the order
    /// that was given.
    // ----------------------------------------------------------------------
    pub fn rebuild(&mut self, new: Rebuilt) -> Result<Vec<String>, String> {
        let built = self.working.rebuild(new)?;
        let stations = self.stations();
        let mut model = self.working.data.model.clone();
        let mut said = built.apply(&mut model)?;
        let before = self.working.data.selections.clone();
        self.remember();
        said.extend(self.edit.put_model(&model)?);
        for (id, co) in &built.shapes {
            let part = model.part(*id).ok_or("a part is gone")?;
            let shape = BaseShape {
                points: part.mesh.point_id.clone(),
                co: co.clone(),
            };
            self.edit.put_base_shape(*id, Some(&shape))?;
        }
        let order = built.order(&model).ok_or("a part is gone")?;
        let data = Data::of_edit(&self.working.folder, &self.edit)?;
        for (name, selection) in &data.selections {
            for key in selection.kept.keys() {
                let was = Self::kept_points(&before, name, key);
                let count = was.saturating_sub(Self::kept_points(&data.selections, name, key));
                if count > 0 {
                    said.push(format!(
                        "lost: {count} of the points kept as {key} of {name}"
                    ));
                }
            }
        }

        let ids: Vec<u32> = self.working.parts.iter().map(|chosen| chosen.id).collect();
        let one_side = self.working.mirror.is_none();
        let folder = self.working.folder.clone();
        let state = self.working.state;
        self.working = Working::new(folder, state, data, &ids, one_side, Some(order))?;
        let became = match self.became.take() {
            Some(became) => became
                .into_iter()
                .map(|v| v.and_then(|v| built.points_to[v]))
                .collect(),
            None => built.points_to.clone(),
        };
        self.became = Some(became);
        said.extend(self.settle(stations, 1.0)?);
        Ok(said)
    }

    // endregion: faces

    // region: selections and settings

    fn put_selections(&mut self, selections: Selections) -> Result<(), String> {
        self.edit.put_selections(&selections)?;
        self.working.data.selections = selections;
        self.working.find_held();
        Ok(())
    }

    fn selection(&self, region: &Region) -> Result<Selection, String> {
        let working = &self.working;
        let points = [&region.rim, &region.joints, &region.points];
        known(
            "point",
            points.iter().flat_map(|v| v.iter()),
            working.co.len(),
        )?;
        known(
            "face",
            region.faces.iter().chain(&region.other_side),
            working.faces.len(),
        )?;
        let points = points.iter().flat_map(|v| v.iter());
        let points = points.map(|&v| working.seats[v].part);
        let faces = region.faces.iter().map(|&f| working.face_seats[f].part);
        let mut parts: Vec<usize> = points.chain(faces).collect();
        parts.sort_unstable();
        parts.dedup();
        let part = match parts[..] {
            [part] => part,
            [] => return Err("the selection is empty".into()),
            _ => return Err("a selection belongs to one part; select in each by itself".into()),
        };
        let numbers = |of: &[usize]| of.iter().map(|&v| working.number(v)).collect::<Vec<_>>();
        let faces = |of: &[usize]| {
            of.iter()
                .map(|&f| working.face_number(f))
                .collect::<Vec<_>>()
        };
        Ok(Selection {
            part: working.parts[part].name.clone(),
            faces: faces(&region.faces),
            points: numbers(&region.points),
            rim: numbers(&region.rim),
            closed: region.closed,
            joints: numbers(&region.joints),
            other_side: faces(&region.other_side),
            locked: region.locked,
            kept: Map::new(),
        })
    }

    // ----------------------------------------------------------------------
    /// Name a selection, or drop the name. What was kept about an earlier one
    /// of that name goes, and so does its lock; returns what was lost.
    // ----------------------------------------------------------------------
    pub fn set_region(
        &mut self,
        name: &str,
        region: Option<&Region>,
    ) -> Result<Vec<String>, String> {
        usable(name)?;
        let mut selections = self.working.data.selections.clone();
        let next = region.map(|region| self.selection(region)).transpose()?;
        let part = next.as_ref().map(|next| next.part.clone());
        // A name that is there keeps its place, as the places give the selections their colors.
        let before = match next {
            Some(next) => selections.insert(name.into(), next),
            None => selections.shift_remove(name),
        };
        if before.is_none() && region.is_none() {
            self.working.region(name)?;
        }
        let mut lost = Vec::new();
        if let Some(before) = before {
            if part.is_some_and(|part| part != before.part) {
                lost.push(format!(
                    "lost: the selection {name} of part {}, as a name belongs to one part",
                    before.part
                ));
            }
            if before.locked && !region.is_some_and(|region| region.locked) {
                lost.push(format!("lost: the lock of {name}"));
            }
            let kept = before.kept.iter().filter(|(_, value)| **value != false);
            lost.extend(kept.map(|(key, _)| format!("lost: what was kept as {key} of {name}")));
        }
        self.put_selections(selections)?;
        Ok(lost)
    }

    // --------------------------------------------------------------------------------
    /// Keep something about a selection, under `<section>.<name>`.
    // --------------------------------------------------------------------------------
    pub fn set_setting(
        &mut self,
        section: &str,
        region: &str,
        name: &str,
        value: Value,
    ) -> Result<(), String> {
        self.working.region(region)?;
        let mut selections = self.working.data.selections.clone();
        if let Some(selection) = selections.get_mut(region) {
            selection.kept.insert(format!("{section}.{name}"), value);
        }
        self.put_selections(selections)
    }

    // ----------------------------------------------------------------------
    /// Keep points about a selection. Their numbers are renewed when the
    /// faces change.
    // ----------------------------------------------------------------------
    pub fn set_point_setting(
        &mut self,
        section: &str,
        region: &str,
        name: &str,
        points: &[usize],
    ) -> Result<(), String> {
        known("point", points, self.working.co.len())?;
        let part = self.working.data.selections.get(region).map(|s| &s.part);
        let seat = |v: usize| &self.working.parts[self.working.seats[v].part].name;
        if points.iter().any(|&v| Some(seat(v)) != part) {
            return Err(format!("these points are not all on the part of {region}"));
        }
        let numbers: Vec<u32> = points.iter().map(|&v| self.working.number(v)).collect();
        self.set_setting(section, region, name, json!({POINTS: numbers}))
    }

    // ----------------------------------------------------------------------
    /// Keep something about the whole folder.
    // ----------------------------------------------------------------------
    pub fn set_note(&mut self, section: &str, name: &str, value: Value) -> Result<(), String> {
        let mut shaping = self.working.data.shaping.clone();
        let own = shaping.values.entry(section).or_insert_with(|| json!({}));
        let own = own
            .as_object_mut()
            .ok_or_else(|| format!("what is kept as {section} is not a table"))?;
        own.insert(name.into(), value);
        self.edit.put_shaping(&shaping)?;
        self.working.data.shaping = shaping;
        Ok(())
    }

    // endregion: selections and settings

    // region: writing

    // ------------------------------------------------------------
    /// The held folder, for files that are not of the mesh.
    // ------------------------------------------------------------
    pub fn files(&mut self) -> &mut Edit {
        &mut self.edit
    }

    // The faults there are more of than before the first change.
    fn worse(&self) -> Vec<Worse> {
        let Some((mesh, co)) = &self.first else {
            return Vec::new();
        };
        let faults = |mesh: &Mesh, co: &[V3]| Faults::new(mesh, co, &vec![true; mesh.count]);
        let now = faults(&self.working.mesh, &self.working.co);
        let Some(became) = &self.became else {
            let before = faults(&self.working.mesh, co);
            return now.risen(&before, Some, |v| self.working.name(v));
        };
        let before = faults(mesh, co);
        let mut worse = now.risen(&before, |v| became[v], |v| self.working.name(v));
        let odd = |faces: &[Vec<usize>]| faces.iter().filter(|face| face.len() != 4).count();
        worse.extend(Worse::than(
            "faces that are not quads",
            odd(&mesh.faces),
            odd(&self.working.faces),
            String::new(),
        ));
        worse
    }

    // ----------------------------------------------------------------------
    /// Write what was changed as one step; `did` says in words what it was.
    /// Nothing is written when all is as it was.
    // ----------------------------------------------------------------------
    pub fn commit(self, did: &str, notice: &mut dyn FnMut(&str)) -> Result<Committed, String> {
        let worse = self.worse();
        let done = self.edit.commit(did, notice)?;
        Ok(Committed {
            state: done.state,
            changed: done.changed,
            worse,
        })
    }

    // endregion: writing
}
