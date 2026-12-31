/* BLOCK_HEADER_BEGIN =======================================================================
File    : working.rs
Updated : 2026-12-31

# Description
The chosen parts of a work folder as one mesh: points in world coordinates, faces wound alike,
numbers and places, mirror pairs, locks, selections and the reference model.

# Notes and constraints
A `Working` is one state of the folder, read in one go. Its arrays hold the parts one after the
other; after a rebuild they are in the order that the rebuild gave. A point of a part that stands
mirrored is seen from the other side, so the faces of such a part are turned here and turned back
when they are written. Only points that moved are written back, as a move in the coordinates of
their part, so that all others keep their bits.

Keys of work/shaping.json that this crate reads, for whoever writes them:
"source_parts"    numbers of the parts that are only the source; they are not worked on
"source_objects"  where each object of a source that was set ends in its points; without it the
                  objects of the model as it came in are used
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::{Map, Value};

use modelique_core::camera::Front;
use modelique_core::command::{Args, Opt};
use modelique_core::folder::{Edit, Folder};
use modelique_core::formats::in_world;
use modelique_core::model::{Model, Part};
use modelique_core::reference::Reference;
use modelique_core::select::held_points;
use modelique_core::select::{self, Selection, Selections};
use modelique_core::shaping::{BaseShape, Shaping};
use modelique_core::symmetry::{Plane, Symmetry};

use crate::matrix::{M3, times};
use crate::mesh::Mesh;
use crate::pose::Pose;
use crate::surface::{Surface, pieces, source_triangles, triangles};
use crate::vec3::*;

// ----------------------------------------------------------------------
/// The option of a command that says which parts it works on.
// ----------------------------------------------------------------------
pub const PART: Opt = Opt {
    name: "--part",
    value: "<name,...>",
    default: "",
    about: "the parts to work on; needed where the model has several and no selection says which",
};

// ------------------------------------------------------------
/// Points closer than this are at the same place.
// ------------------------------------------------------------
pub(crate) const SAME: f64 = 1e-9;

// ----------------------------------------------------------------------
/// The key of the numbers of the parts that are only the source.
// ----------------------------------------------------------------------
pub const SOURCE_PARTS: &str = "source_parts";

// ----------------------------------------------------------------------
/// The key of where the objects of the source end in its points.
// ----------------------------------------------------------------------
pub const SOURCE_OBJECTS: &str = "source_objects";

// ----------------------------------------------------------------------
/// The part of a model that a command reads of a folder, as it was at
/// one state.
// ----------------------------------------------------------------------
#[derive(Clone)]
pub struct Data {
    // ------------------------------------------------------------
    /// The model.
    // ------------------------------------------------------------
    pub model: Model,

    // ------------------------------------------------------------
    /// The parts as they came in, for those that came from a file.
    // ------------------------------------------------------------
    pub opened: Model,

    // ------------------------------------------------------------
    /// The named selections.
    // ------------------------------------------------------------
    pub selections: Selections,

    // ------------------------------------------------------------
    /// The left and right pairs.
    // ------------------------------------------------------------
    pub symmetry: Symmetry,

    // ------------------------------------------------------------
    /// The source: the model that was set, or the one brought in.
    // ------------------------------------------------------------
    pub reference: Option<Reference>,

    // ------------------------------------------------------------
    /// What the mesh section remembers.
    // ------------------------------------------------------------
    pub shaping: Shaping,

    // ------------------------------------------------------------
    /// The shapes that points are kept on, by the numbers of the parts.
    // ------------------------------------------------------------
    pub bases: BTreeMap<u32, BaseShape>,
}

// ------------------------------------------------------------
/// The folder of the shapes that points are kept on.
// ------------------------------------------------------------
const BASES: &str = "work/shaping";

impl Data {
    // ----------------------------------------------------------------------
    /// Read the folder to look at it, with the state number it is at.
    // ----------------------------------------------------------------------
    pub fn read(folder: &Folder) -> Result<(u64, Data), String> {
        let (state, model, opened, rest) = folder.read(|view| {
            let mut bases = BTreeMap::new();
            for id in view.list(BASES)?.iter().filter_map(|path| base_of(path)) {
                if let Some(base) = view.base_shape(id)? {
                    bases.insert(id, base);
                }
            }
            let rest = (
                view.selections()?,
                view.symmetry()?,
                view.reference()?,
                view.shaping()?,
                bases,
            );
            Ok((view.state(), view.load_model()?, view.load_opened()?, rest))
        })?;

        let model = model()?;
        let opened = opened(&model)?;
        let (selections, symmetry, reference, shaping, bases) = rest;
        let data = Data {
            model,
            opened,
            selections,
            symmetry,
            reference,
            shaping,
            bases,
        };
        Ok((state, data))
    }

    // ----------------------------------------------------------------------
    /// What a change of the folder sees, as the folder will be.
    // ----------------------------------------------------------------------
    pub(crate) fn of_edit(folder: &Folder, edit: &Edit) -> Result<Data, String> {
        let model = edit.model()?;
        // The records of the parts as they came in never change.
        let opened = folder.read(|view| view.load_opened())?(&model)?;
        let mut bases = BTreeMap::new();
        for id in edit.list(BASES)?.iter().filter_map(|path| base_of(path)) {
            if let Some(base) = edit.base_shape(id)? {
                bases.insert(id, base);
            }
        }

        Ok(Data {
            opened,
            selections: edit.selections()?,
            symmetry: edit.symmetry()?,
            reference: edit.reference()?,
            shaping: edit.shaping()?,
            bases,
            model,
        })
    }
}

fn base_of(path: &str) -> Option<u32> {
    let name = path.strip_prefix(BASES)?.strip_prefix('/')?;
    name.strip_suffix(".npz")?.parse().ok()
}

// ============================================================
/// Which parts a command works on, and how.
// ============================================================
#[derive(Clone, Debug, Default)]
pub struct Choice {
    // ------------------------------------------------------------
    /// The names of the parts that were asked for.
    // ------------------------------------------------------------
    pub parts: Vec<String>,

    // --------------------------------------------------------------------------------
    /// The name of a selection that was asked for; its part is worked on.
    // --------------------------------------------------------------------------------
    pub region: Option<String>,

    // --------------------------------------------------------------------------------
    /// Work on every part where neither parts nor a selection are asked for.
    // --------------------------------------------------------------------------------
    pub every: bool,

    // ------------------------------------------------------------
    /// Leave the other side of symmetric parts alone.
    // ------------------------------------------------------------
    pub one_side: bool,
}

impl Choice {
    // ----------------------------------------------------------------------
    /// What `--part`, `--region` and `--one-side` of a command say, as far
    /// as it takes them.
    // ----------------------------------------------------------------------
    pub fn of(args: &Args) -> Choice {
        let parts = args.get(PART.name).into_iter().flat_map(|t| t.split(','));
        Choice {
            parts: parts
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .map(String::from)
                .collect(),
            region: args.get("--region").map(String::from),
            every: false,
            one_side: args.has("--one-side"),
        }
    }
}

// ============================================================
/// One of the parts of a working mesh.
// ============================================================
#[derive(Clone, Debug)]
pub struct Chosen {
    // ------------------------------------------------------------
    /// The number of the part.
    // ------------------------------------------------------------
    pub id: u32,

    // ------------------------------------------------------------
    /// Its name.
    // ------------------------------------------------------------
    pub name: String,

    // ----------------------------------------------------------------------
    /// Whether it stands mirrored, so that its faces are turned here.
    // ----------------------------------------------------------------------
    pub flipped: bool,

    // ------------------------------------------------------------
    /// From a move in the world to one in the coordinates of the part.
    // ------------------------------------------------------------
    pub(crate) inverse: M3,

    // ------------------------------------------------------------
    /// Where the origin of the part is in the world.
    // ------------------------------------------------------------
    pub(crate) origin: V3,

    // The index of each point and face by its number.
    pub(crate) points: HashMap<u32, usize>,
    pub(crate) faces: HashMap<u32, usize>,
}

impl Chosen {
    // --------------------------------------------------------------------------------
    /// A move in the world as a move in the coordinates of the part.
    // --------------------------------------------------------------------------------
    pub fn local_way(&self, way: V3) -> V3 {
        times(&self.inverse, way)
    }

    // ------------------------------------------------------------
    /// A place in the world in the coordinates of the part.
    // ------------------------------------------------------------
    pub fn local(&self, place: V3) -> V3 {
        self.local_way(sub(place, self.origin))
    }
}

// ----------------------------------------------------------------------
/// Where one point or face of a working mesh is: which of the chosen
/// parts, and which place in the arrays of that part.
// ----------------------------------------------------------------------
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Seat {
    // ------------------------------------------------------------
    /// The place of the part among the chosen ones.
    // ------------------------------------------------------------
    pub part: usize,

    // ------------------------------------------------------------
    /// The place in the arrays of the mesh of that part.
    // ------------------------------------------------------------
    pub at: usize,
}

// ============================================================
/// A mirror plane across an axis of the world.
// ============================================================
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mirror {
    // ------------------------------------------------------------
    /// The axis that it stands across: 0, 1 or 2.
    // ------------------------------------------------------------
    pub axis: usize,

    // ------------------------------------------------------------
    /// Where it cuts that axis.
    // ------------------------------------------------------------
    pub origin: f64,
}

impl Mirror {
    // ------------------------------------------------------------
    /// The image of a place.
    // ------------------------------------------------------------
    pub fn flip(&self, mut p: V3) -> V3 {
        p[self.axis] = 2.0 * self.origin - p[self.axis];
        p
    }
}

// ------------------------------------------------------------
/// The points and triangles of a surface.
// ------------------------------------------------------------
pub type Triangles = (Vec<V3>, Vec<[usize; 3]>);

// ============================================================
/// The model the mesh was made from, where it stands.
// ============================================================
#[derive(Clone, Debug)]
pub struct Source {
    // ------------------------------------------------------------
    /// Its points, posed.
    // ------------------------------------------------------------
    pub co: Vec<V3>,

    // ------------------------------------------------------------
    /// Its faces as triangles.
    // ------------------------------------------------------------
    pub triangles: Vec<[usize; 3]>,

    // ----------------------------------------------------------------------
    /// How many of the triangles, from the first, are the largest connected
    /// piece of each object. Points are kept on these; loose pieces attract
    /// nothing.
    // ----------------------------------------------------------------------
    pub main: usize,

    // ----------------------------------------------------------------------
    /// Whether it was set with `mesh source`. The model as it was brought in,
    /// which stands in without one, is for looking and comparing: no point is
    /// kept on it, or it would undo a change of shape and close over holes.
    // ----------------------------------------------------------------------
    pub given: bool,
}

impl Source {
    // ------------------------------------------------------------
    /// The triangles that points are kept on.
    // ------------------------------------------------------------
    pub fn main(&self) -> &[[usize; 3]] {
        &self.triangles[..self.main]
    }

    // The largest piece of each object first. `ends` is where the points of each object end.
    fn new(reference: &Reference, ends: &[usize]) -> Option<Source> {
        let co = reference.posed();
        let mut start = 0;
        let mut own = vec![Vec::new(); ends.len().max(1)];
        for &end in &reference.ends {
            let face = &reference.corners[start..end as usize];
            start = end as usize;
            let object = ends.partition_point(|&end| end <= face[0] as usize);
            let last = own.len() - 1;
            own[object.min(last)].extend(source_triangles(&co, face));
        }

        let (mut firsts, mut rest) = (Vec::new(), Vec::new());
        for own in &own {
            for (&triangle, piece) in own.iter().zip(pieces(&co, own)) {
                match piece {
                    0 => firsts.push(triangle),
                    _ => rest.push(triangle),
                }
            }
        }
        let main = firsts.len();
        firsts.append(&mut rest);
        (main > 0).then_some(Source {
            co,
            triangles: firsts,
            main,
            given: false,
        })
    }
}

// ============================================================
/// The two surfaces of a working mesh.
// ============================================================
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Body {
    /// The mesh that is worked on.
    Mesh,
    /// The source.
    Source,
}

impl Body {
    // ------------------------------------------------------------
    /// Its word.
    // ------------------------------------------------------------
    pub fn name(self) -> &'static str {
        match self {
            Body::Mesh => "mesh",
            Body::Source => "source",
        }
    }
}

// ----------------------------------------------------------------------
/// A named selection of a working mesh, by places in its arrays.
// ----------------------------------------------------------------------
#[derive(Default, Clone, PartialEq, Debug)]
pub struct Region {
    // ------------------------------------------------------------
    /// The points along an opening, in order.
    // ------------------------------------------------------------
    pub rim: Vec<usize>,

    // ------------------------------------------------------------
    /// Whether the rim goes round.
    // ------------------------------------------------------------
    pub closed: bool,

    // ------------------------------------------------------------
    /// Where the separate lines of a rim meet.
    // ------------------------------------------------------------
    pub joints: Vec<usize>,

    // ------------------------------------------------------------
    /// Points beside those of the faces.
    // ------------------------------------------------------------
    pub points: Vec<usize>,

    // ------------------------------------------------------------
    /// Its faces.
    // ------------------------------------------------------------
    pub faces: Vec<usize>,

    // ----------------------------------------------------------------------
    /// Those of the faces that lie on the second side of the rim.
    // ----------------------------------------------------------------------
    pub other_side: Vec<usize>,

    // ------------------------------------------------------------
    /// Whether commands have to leave it as it is.
    // ------------------------------------------------------------
    pub locked: bool,
}

impl Region {
    // ------------------------------------------------------------
    /// Whether it holds nothing.
    // ------------------------------------------------------------
    pub fn is_empty(&self) -> bool {
        self.faces.is_empty() && self.points.is_empty() && self.rim.is_empty()
    }

    // --------------------------------------------------------------------------------
    /// All its points: those named, those of the rim and the corners of its
    /// faces.
    // --------------------------------------------------------------------------------
    pub fn covers(&self, mesh: &Mesh) -> Vec<bool> {
        let mut out = vec![false; mesh.count];
        let corners = self.faces.iter().flat_map(|&f| &mesh.faces[f]).copied();
        held_points(&self.points, &self.rim, &self.joints, corners).for_each(|v| out[v] = true);
        out
    }
}

// The order of the points and faces of a working mesh, by part number and number.
pub(crate) struct Order {
    pub points: Vec<(u32, u32)>,
    pub faces: Vec<(u32, u32)>,
}

// ================================================================================
/// The chosen parts as one mesh in world coordinates, at one state of the
/// folder.
// ================================================================================
#[derive(Clone)]
pub struct Working {
    // ------------------------------------------------------------
    /// The connectivity, with all faces wound alike.
    // ------------------------------------------------------------
    pub mesh: Mesh,

    // ----------------------------------------------------------------------
    /// The faces wound as they are stored; in `mesh` they are wound alike.
    // ----------------------------------------------------------------------
    pub faces: Vec<Vec<usize>>,

    // ------------------------------------------------------------
    /// Where the points are.
    // ------------------------------------------------------------
    pub co: Vec<V3>,

    // ------------------------------------------------------------
    /// Where the points were when their part came in; a new one, its shape.
    // ------------------------------------------------------------
    pub opened: Vec<V3>,

    // ------------------------------------------------------------
    /// The shape that points are kept on where there is no source.
    // ------------------------------------------------------------
    pub shape: Vec<V3>,

    // ------------------------------------------------------------
    /// The model the mesh was made from.
    // ------------------------------------------------------------
    pub source: Option<Source>,

    // ------------------------------------------------------------
    /// How the source was set elsewhere.
    // ------------------------------------------------------------
    pub stood: Pose,

    // ------------------------------------------------------------
    /// The plane that changes are mirrored in.
    // ------------------------------------------------------------
    pub mirror: Option<Mirror>,

    // ------------------------------------------------------------
    /// For each point the one at its mirrored place.
    // ------------------------------------------------------------
    pub twins: Vec<Option<usize>>,

    // ----------------------------------------------------------------------
    /// Points of locked selections and their twins. No command may change
    /// these.
    // ----------------------------------------------------------------------
    pub locked: Vec<bool>,

    // ----------------------------------------------------------------------
    /// The locked points and those on open borders, with their twins: what
    /// a command leaves in place that only evens out the mesh.
    // ----------------------------------------------------------------------
    pub held: Vec<bool>,

    pub(crate) folder: Folder,
    pub(crate) data: Data,
    pub(crate) parts: Vec<Chosen>,
    pub(crate) seats: Vec<Seat>,
    pub(crate) face_seats: Vec<Seat>,
    pub(crate) state: u64,
}

impl Working {
    // region: construction

    // ----------------------------------------------------------------------
    /// Read the folder to look at it.
    // ----------------------------------------------------------------------
    pub fn open(folder: &Folder, choice: &Choice) -> Result<Working, String> {
        let (state, data) = Data::read(folder)?;
        let ids = chosen(&data, choice)?;
        Working::new(folder.clone(), state, data, &ids, choice.one_side, None)
    }

    // The parts with these numbers as one mesh, in the order given or else one after the other.
    pub(crate) fn new(
        folder: Folder,
        state: u64,
        data: Data,
        ids: &[u32],
        one_side: bool,
        order: Option<Order>,
    ) -> Result<Working, String> {
        let model = &data.model;
        let mut parts = Vec::with_capacity(ids.len());
        for &id in ids {
            let part = model.part(id).ok_or("a chosen part is gone")?;
            let mut chosen = frame(model, part)?;
            chosen.points = part.mesh.point_id.iter().copied().zip(0..).collect();
            chosen.faces = part.mesh.face_id.iter().copied().zip(0..).collect();
            parts.push(chosen);
        }

        // Where each point and face is in its part, and the numbers of the working mesh.
        let place_of = |id: u32| ids.iter().position(|&of| of == id);
        let (seats, face_seats) = match order {
            Some(order) => {
                let seat = |(id, number): (u32, u32), faces: bool| {
                    let part = place_of(id)?;
                    let by = if faces {
                        &parts[part].faces
                    } else {
                        &parts[part].points
                    };
                    let at = *by.get(&number)?;
                    Some(Seat { part, at })
                };
                let gone = "the parts no longer hold what was built";
                let points = order.points.into_iter().map(|of| seat(of, false));
                let faces = order.faces.into_iter().map(|of| seat(of, true));
                (
                    points.collect::<Option<Vec<_>>>().ok_or(gone)?,
                    faces.collect::<Option<Vec<_>>>().ok_or(gone)?,
                )
            }
            None => {
                let seats = |count: &dyn Fn(&Part) -> usize| {
                    let parts = ids.iter().enumerate();
                    parts
                        .filter_map(|(part, &id)| Some((part, count(model.part(id)?))))
                        .flat_map(|(part, count)| (0..count).map(move |at| Seat { part, at }))
                        .collect::<Vec<_>>()
                };
                (
                    seats(&|part| part.mesh.co.len()),
                    seats(&|part| part.mesh.faces()),
                )
            }
        };
        for chosen in &mut parts {
            chosen.points.clear();
            chosen.faces.clear();
        }
        for (v, seat) in seats.iter().enumerate() {
            let mesh = &model.part(ids[seat.part]).ok_or("no part")?.mesh;
            parts[seat.part].points.insert(mesh.point_id[seat.at], v);
        }
        for (f, seat) in face_seats.iter().enumerate() {
            let mesh = &model.part(ids[seat.part]).ok_or("no part")?.mesh;
            parts[seat.part].faces.insert(mesh.face_id[seat.at], f);
        }

        let meshes: Vec<&Part> = ids.iter().filter_map(|&id| model.part(id)).collect();
        let co: Vec<V3> = seats
            .iter()
            .map(|seat| {
                let part = meshes[seat.part];
                in_world(model, part, part.mesh.co[seat.at])
            })
            .collect();
        let faces: Vec<Vec<usize>> = face_seats
            .iter()
            .map(|seat| {
                let (chosen, mesh) = (&parts[seat.part], &meshes[seat.part].mesh);
                let corners = mesh.face(seat.at).iter();
                let mut face: Vec<usize> = corners
                    .map(|&at| chosen.points[&mesh.point_id[at as usize]])
                    .collect();
                if chosen.flipped {
                    face.reverse();
                }
                face
            })
            .collect();

        // The shape that points are kept on, and where they were when they came in.
        let kept: Vec<(HashMap<u32, V3>, HashMap<u32, V3>)> = meshes
            .iter()
            .map(|part| {
                let base = data
                    .bases
                    .get(&part.id())
                    .into_iter()
                    .flat_map(|base| base.points.iter().copied().zip(base.co.iter().copied()));
                let opened = data.opened.part(part.id()).into_iter().flat_map(|then| {
                    let mesh = &then.mesh;
                    mesh.point_id.iter().copied().zip(mesh.co.iter().copied())
                });
                (base.collect(), opened.collect())
            })
            .collect();
        let mut shape = Vec::with_capacity(co.len());
        let mut opened = Vec::with_capacity(co.len());
        for (v, seat) in seats.iter().enumerate() {
            let part = meshes[seat.part];
            let number = part.mesh.point_id[seat.at];
            let (base, then) = &kept[seat.part];
            let world = |local: &V3| match *local == part.mesh.co[seat.at] {
                true => co[v],
                false => in_world(model, part, *local),
            };
            let own = base.get(&number).or_else(|| then.get(&number));
            shape.push(own.map_or(co[v], world));
            opened.push(then.get(&number).map_or(shape[v], world));
        }

        let reference = data.reference.as_ref();
        let source = reference.and_then(|reference| {
            let ends = objects(&data);
            let given = data.shaping.values.contains_key(SOURCE_OBJECTS);
            Source::new(reference, &ends).map(|source| Source { given, ..source })
        });
        let stood = reference.map_or(Pose::STILL, |reference| reference.pose);

        let mirror = match one_side {
            true => None,
            false => mirror(&data, ids)?,
        };
        let twins: Vec<Option<usize>> = seats
            .iter()
            .map(|seat| {
                mirror?;
                let part = meshes[seat.part];
                let (other, number) = data.symmetry.twin(part.id(), part.mesh.point_id[seat.at])?;
                parts[place_of(other)?].points.get(&number).copied()
            })
            .collect();

        let mesh = Mesh::new(faces.clone(), co.len());
        let none = vec![false; co.len()];
        let mut out = Working {
            mesh,
            faces,
            co,
            opened,
            shape,
            source,
            stood,
            mirror,
            twins,
            locked: none.clone(),
            held: none,
            folder,
            data,
            parts,
            seats,
            face_seats,
            state,
        };
        out.find_held();
        Ok(out)
    }

    // --------------------------------------------------------------------------------
    /// Find the points that stay from the locks and the open borders.
    // --------------------------------------------------------------------------------
    pub(crate) fn find_held(&mut self) {
        let mut locked = vec![false; self.mesh.count];
        for (_, region) in self.regions().iter().filter(|(_, region)| region.locked) {
            let covered = region.covers(&self.mesh);
            covered
                .iter()
                .zip(&mut locked)
                .for_each(|(&covered, locked)| *locked |= covered);
        }
        // A lock holds the twins of its points too, also where their part or side is not worked on with them.
        let data = &self.data;
        for (id, number) in select::held(&data.model, &data.selections, &data.symmetry) {
            let part = self.parts.iter().find(|chosen| chosen.id == id);
            if let Some(&v) = part.and_then(|chosen| chosen.points.get(&number)) {
                locked[v] = true;
            }
        }
        let held = locked
            .iter()
            .zip(&self.mesh.boundary)
            .map(|(a, b)| a | b)
            .collect();
        self.locked = self.both(locked);
        self.held = self.both(held);
    }

    // The points and, on a mirrored mesh, their twins.
    fn both(&self, mut points: Vec<bool>) -> Vec<bool> {
        for (v, twin) in self.twins.iter().enumerate() {
            if let Some(w) = *twin
                && (points[v] || points[w])
            {
                points[v] = true;
                points[w] = true;
            }
        }
        points
    }

    // endregion: construction

    // region: parts and numbers

    // ------------------------------------------------------------
    /// The state number of the folder that this was read at.
    // ------------------------------------------------------------
    pub fn state(&self) -> u64 {
        self.state
    }

    // ------------------------------------------------------------
    /// The folder it was read from.
    // ------------------------------------------------------------
    pub fn folder(&self) -> &Folder {
        &self.folder
    }

    // ------------------------------------------------------------
    /// What was read of the folder, such as the whole model.
    // ------------------------------------------------------------
    pub fn data(&self) -> &Data {
        &self.data
    }

    // ------------------------------------------------------------
    /// The chosen parts.
    // ------------------------------------------------------------
    pub fn parts(&self) -> &[Chosen] {
        &self.parts
    }

    // ------------------------------------------------------------
    /// Where a point is.
    // ------------------------------------------------------------
    pub fn seat(&self, v: usize) -> Seat {
        self.seats[v]
    }

    // ------------------------------------------------------------
    /// Where a face is.
    // ------------------------------------------------------------
    pub fn face_seat(&self, f: usize) -> Seat {
        self.face_seats[f]
    }

    fn part_of(&self, seat: Seat) -> &Part {
        let id = self.parts[seat.part].id;
        self.data
            .model
            .part(id)
            .expect("the chosen parts are in the model")
    }

    // ------------------------------------------------------------
    /// The number of a point.
    // ------------------------------------------------------------
    pub fn number(&self, v: usize) -> u32 {
        let seat = self.seats[v];
        self.part_of(seat).mesh.point_id[seat.at]
    }

    // ------------------------------------------------------------
    /// The number of a face.
    // ------------------------------------------------------------
    pub fn face_number(&self, f: usize) -> u32 {
        let seat = self.face_seats[f];
        self.part_of(seat).mesh.face_id[seat.at]
    }

    // ------------------------------------------------------------
    /// The point of a part with a number.
    // ------------------------------------------------------------
    pub fn point(&self, part: u32, number: u32) -> Option<usize> {
        let chosen = self.parts.iter().find(|chosen| chosen.id == part)?;
        chosen.points.get(&number).copied()
    }

    // ------------------------------------------------------------
    /// The face of a part with a number.
    // ------------------------------------------------------------
    pub fn face(&self, part: u32, number: u32) -> Option<usize> {
        let chosen = self.parts.iter().find(|chosen| chosen.id == part)?;
        chosen.faces.get(&number).copied()
    }

    // ----------------------------------------------------------------------
    /// How a point is told and asked for: its number, with the name of its
    /// part in front where there are several, as `skirt:12`.
    // ----------------------------------------------------------------------
    pub fn name(&self, v: usize) -> String {
        match self.parts.len() {
            1 => self.number(v).to_string(),
            _ => {
                let part = &self.parts[self.seats[v].part].name;
                format!("{part}:{}", self.number(v))
            }
        }
    }

    // ------------------------------------------------------------
    /// The names of several points.
    // ------------------------------------------------------------
    pub fn names(&self, points: &[usize]) -> Vec<String> {
        points.iter().map(|&v| self.name(v)).collect()
    }

    // ----------------------------------------------------------------------
    /// The point that `12` or `skirt:12` names.
    // ----------------------------------------------------------------------
    pub fn point_named(&self, word: &str) -> Result<usize, String> {
        let (part, number) = match word.rsplit_once(':') {
            Some((part, number)) => (Some(part), number),
            None => (None, word),
        };
        let number: u32 = number
            .parse()
            .map_err(|_| format!("there is no point {word}"))?;
        let mut found = self
            .parts
            .iter()
            .filter(|chosen| part.is_none_or(|part| chosen.name == part))
            .filter_map(|chosen| chosen.points.get(&number).copied());
        match (found.next(), found.next()) {
            (Some(v), None) => Ok(v),
            (Some(_), Some(_)) => Err(format!(
                "several parts have a point {number}; name one as <part>:{number}"
            )),
            _ => Err(format!("there is no point {word}")),
        }
    }

    // --------------------------------------------------------------------------------
    /// The points of a comma separated list of names, each of them once.
    // --------------------------------------------------------------------------------
    pub fn points(&self, text: &str) -> Result<Vec<usize>, String> {
        let mut out = Vec::new();
        for word in text
            .split(',')
            .map(str::trim)
            .filter(|word| !word.is_empty())
        {
            let v = self.point_named(word)?;
            if !out.contains(&v) {
                out.push(v);
            }
        }
        Ok(out)
    }

    // ------------------------------------------------------------
    /// The name of the material of a face; empty when it has none.
    // ------------------------------------------------------------
    pub fn material(&self, f: usize) -> &str {
        let seat = self.face_seats[f];
        let part = self.part_of(seat);
        let slot = usize::from(part.mesh.slot[seat.at]);
        part.materials.get(slot).map_or("", String::as_str)
    }

    // ------------------------------------------------------------
    /// The side that is the front.
    // ------------------------------------------------------------
    pub fn front(&self) -> Result<Front, String> {
        self.data.shaping.front()
    }

    // endregion: parts and numbers

    // region: selections and settings

    fn region_of(&self, chosen: &Chosen, selection: &Selection) -> Region {
        let points = |numbers: &[u32]| {
            let found = numbers
                .iter()
                .filter_map(|number| chosen.points.get(number));
            found.copied().collect::<Vec<_>>()
        };
        let faces = |numbers: &[u32]| {
            let found = numbers.iter().filter_map(|number| chosen.faces.get(number));
            found.copied().collect::<Vec<_>>()
        };
        Region {
            rim: points(&selection.rim),
            closed: selection.closed,
            joints: points(&selection.joints),
            points: points(&selection.points),
            faces: faces(&selection.faces),
            other_side: faces(&selection.other_side),
            locked: selection.locked,
        }
    }

    // --------------------------------------------------------------------------------
    /// The selections of the chosen parts, in the order they were made.
    // --------------------------------------------------------------------------------
    pub fn regions(&self) -> Vec<(String, Region)> {
        self.data
            .selections
            .iter()
            .filter_map(|(name, selection)| {
                let chosen = self
                    .parts
                    .iter()
                    .find(|chosen| chosen.name == selection.part)?;
                Some((name.clone(), self.region_of(chosen, selection)))
            })
            .collect()
    }

    // ------------------------------------------------------------
    /// A selection of the chosen parts by name.
    // ------------------------------------------------------------
    pub fn region(&self, name: &str) -> Result<Region, String> {
        let mut regions = self.regions();
        match regions.iter().position(|region| region.0 == name) {
            Some(at) => Ok(regions.swap_remove(at).1),
            None => {
                let known: Vec<_> = regions.into_iter().map(|region| region.0).collect();
                let known = match known.is_empty() {
                    true => "none".into(),
                    false => known.join(", "),
                };
                Err(format!("no region '{name}'; selected: {known}"))
            }
        }
    }

    // ------------------------------------------------------------
    /// The names of the locks that hold any of these points.
    // ------------------------------------------------------------
    pub fn locks_on(&self, points: impl Fn(usize) -> bool) -> Vec<String> {
        let locks = self.regions().into_iter().filter(|(_, region)| {
            let covered = self.both(region.covers(&self.mesh));
            region.locked && (0..covered.len()).any(|v| covered[v] && points(v))
        });
        locks.map(|(name, _)| name).collect()
    }

    // ----------------------------------------------------------------------
    /// What a part of the section keeps about a selection; null when there
    /// is nothing. It is stored under `<section>.<name>`.
    // ----------------------------------------------------------------------
    pub fn setting(&self, section: &str, region: &str, name: &str) -> &Value {
        let kept = self.data.selections.get(region).map(|found| &found.kept);
        let found = kept.and_then(|kept| kept.get(&format!("{section}.{name}")));
        found.unwrap_or(&Value::Null)
    }

    // --------------------------------------------------------------------------------
    /// The part, not one of those worked on, that has a selection of that
    /// name. A name belongs to one part.
    // --------------------------------------------------------------------------------
    pub fn held_elsewhere(&self, name: &str) -> Option<&str> {
        let part = &self.data.selections.get(name)?.part;
        let here = self.parts.iter().any(|chosen| chosen.name == *part);
        (!here).then_some(part.as_str())
    }

    // ----------------------------------------------------------------------
    /// All that is kept about a selection: the parts of the section that
    /// keep something, each with names and values; points by number.
    // ----------------------------------------------------------------------
    pub fn settings(&self, region: &str) -> Vec<(&str, Vec<(&str, &Value)>)> {
        let mut out: Vec<(&str, Vec<(&str, &Value)>)> = Vec::new();
        let kept = self.data.selections.get(region).map(|found| &found.kept);
        for (key, value) in kept.into_iter().flatten() {
            let (section, name) = key.split_once('.').unwrap_or(("", key));
            let value = value.get(modelique_core::select::POINTS).unwrap_or(value);
            match out.iter_mut().find(|found| found.0 == section) {
                Some(found) => found.1.push((name, value)),
                None => out.push((section, vec![(name, value)])),
            }
        }
        out
    }

    // ------------------------------------------------------------
    /// Points that a part of the section keeps about a selection.
    // ------------------------------------------------------------
    pub fn point_setting(&self, section: &str, region: &str, name: &str) -> Option<Vec<usize>> {
        let part = &self.data.selections.get(region)?.part;
        let chosen = self.parts.iter().find(|chosen| chosen.name == *part)?;
        let numbers = self
            .setting(section, region, name)
            .get(modelique_core::select::POINTS)?;
        let points = numbers.as_array()?.iter().filter_map(|number| {
            let number = u32::try_from(number.as_u64()?).ok()?;
            chosen.points.get(&number).copied()
        });
        Some(points.collect())
    }

    // ----------------------------------------------------------------------
    /// What a part of the section keeps about the whole folder; null when
    /// there is nothing.
    // ----------------------------------------------------------------------
    pub fn note(&self, section: &str, name: &str) -> &Value {
        let own = self.data.shaping.values.get(section);
        let found = own
            .and_then(Value::as_object)
            .and_then(|own: &Map<_, _>| own.get(name));
        found.unwrap_or(&Value::Null)
    }

    // ----------------------------------------------------------------------
    /// The axes that each part was mirrored across, by part number; Null
    /// where none was. What was found on a half can be told apart by it.
    // ----------------------------------------------------------------------
    pub fn mirrorings(&self) -> &Value {
        let found = self.data.shaping.values.get(crate::mirror::MIRRORED);
        found.unwrap_or(&Value::Null)
    }

    // endregion: selections and settings

    // region: surfaces

    // ------------------------------------------------------------
    /// Where the points of the mesh or of the source are.
    // ------------------------------------------------------------
    pub fn points_of(&self, body: Body) -> Result<&[V3], String> {
        match body {
            Body::Mesh => Ok(&self.co),
            Body::Source => self
                .source
                .as_ref()
                .map(|source| source.co.as_slice())
                .ok_or_else(|| "there is no source; give one with modelique mesh source".into()),
        }
    }

    // ------------------------------------------------------------
    /// All triangles of the mesh or of the source.
    // ------------------------------------------------------------
    pub fn triangles_of(&self, body: Body) -> Vec<[usize; 3]> {
        match body {
            Body::Mesh => self
                .mesh
                .faces
                .iter()
                .flat_map(|face| triangles(&self.co, face))
                .collect(),
            Body::Source => self
                .source
                .as_ref()
                .map(|source| source.triangles.clone())
                .unwrap_or_default(),
        }
    }

    // ----------------------------------------------------------------------
    /// The source that points are kept on and faces are made on: only one
    /// that was set with `mesh source`.
    // ----------------------------------------------------------------------
    pub fn kept_on(&self) -> Option<&Source> {
        self.source.as_ref().filter(|source| source.given)
    }

    // ----------------------------------------------------------------------
    /// Whether the mesh lies on the source, and is not still to be put
    /// there: at least half of one of the two is less than the length of an
    /// edge of the mesh away from the other. One may be only a part of what
    /// the other shows.
    // ----------------------------------------------------------------------
    pub fn on_source(&self) -> Option<bool> {
        let source = self.kept_on()?;
        let own: Vec<[usize; 3]> = self
            .mesh
            .faces
            .iter()
            .flat_map(|face| triangles(&self.shape, face))
            .collect();
        let edges = self
            .mesh
            .edges
            .iter()
            .map(|&(a, b)| distance(self.shape[a], self.shape[b]));
        let size = median(&edges.collect::<Vec<_>>());
        let corners = |triangles: &[[usize; 3]], co: &[V3]| {
            let mut used = triangles.as_flattened().to_vec();
            used.sort_unstable();
            used.dedup();
            used.into_iter().map(|v| co[v]).collect::<Vec<V3>>()
        };
        let near = |places: Vec<V3>, triangles: &[[usize; 3]], co: &[V3]| {
            Surface::new(co, triangles.iter().copied(), size).carries(&places, size)
        };
        Some(
            near(corners(&own, &self.shape), source.main(), &source.co)
                || near(corners(source.main(), &source.co), &own, &self.shape),
        )
    }

    // endregion: surfaces
}

// Where the objects of the source end in its points. One that was set says it itself.
fn objects(data: &Data) -> Vec<usize> {
    let set = data.shaping.values.get(SOURCE_OBJECTS);
    if let Some(set) = set.and_then(Value::as_array) {
        let ends = set.iter().filter_map(Value::as_u64);
        return ends.map(|end| end as usize).collect();
    }

    // The source that was brought in holds the parts of then, one after the other; parts that came in later follow
    // them here and are not in it.
    let length = data
        .reference
        .as_ref()
        .map_or(0, |reference| reference.co.len());
    let (mut end, mut ends) = (0, Vec::new());
    for part in &data.opened.parts {
        if end >= length {
            break;
        }
        if !part.mesh.co.is_empty() {
            end += part.mesh.co.len();
            ends.push(end);
        }
    }
    match end == length {
        true => ends,
        false => Vec::new(),
    }
}

// Whether a part stands mirrored, so that its faces are seen from the other side.
pub(crate) fn inside_out(model: &Model, part: &Part) -> bool {
    frame(model, part).is_ok_and(|frame| frame.flipped)
}

// The frame of a part in the world; its numbers are filled in by the caller.
fn frame(model: &Model, part: &Part) -> Result<Chosen, String> {
    let origin = in_world(model, part, [0.0; 3]);
    let [x, y, z] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
        .map(|axis| sub(in_world(model, part, axis), origin));
    let size = dot(x, cross(y, z));
    let longest = norm(x).max(norm(y)).max(norm(z));
    if norm(x).min(norm(y)).min(norm(z)) <= longest * 1e-9 || size == 0.0 || !size.is_finite() {
        return Err(format!(
            "part {} has no size along one of its axes, so it cannot be worked on",
            part.name
        ));
    }

    // The rows of the inverse of the matrix whose columns are the axes.
    let inverse = [cross(y, z), cross(z, x), cross(x, y)].map(|row| row.map(|value| value / size));
    Ok(Chosen {
        id: part.id(),
        name: part.name.clone(),
        flipped: size < 0.0,
        inverse,
        origin,
        points: HashMap::new(),
        faces: HashMap::new(),
    })
}

// The one plane in the world of the symmetric ones of these parts.
fn mirror(data: &Data, ids: &[u32]) -> Result<Option<Mirror>, String> {
    let mut out: Option<Mirror> = None;
    for &id in ids {
        let (Some(plane), Some(part)) = (data.symmetry.plane(id), data.model.part(id)) else {
            continue;
        };
        let found = world_plane(&data.model, part, plane)?;
        match out {
            Some(other)
                if other.axis != found.axis || (other.origin - found.origin).abs() > 1e-6 =>
            {
                return Err(
                    "the chosen parts are symmetric in different planes; work on them one by one, or say --one-side"
                        .into(),
                );
            }
            _ => out = Some(found),
        }
    }
    Ok(out)
}

fn world_plane(model: &Model, part: &Part, plane: Plane) -> Result<Mirror, String> {
    let axis = plane.axis as usize;
    let at = |across: f64, b: f64, c: f64| {
        let mut p = [0.0; 3];
        p[axis] = plane.position + across;
        p[(axis + 1) % 3] = b;
        p[(axis + 2) % 3] = c;
        in_world(model, part, p)
    };
    let middle = at(0.0, 0.0, 0.0);
    let (one, two) = (
        sub(at(0.0, 1.0, 0.0), middle),
        sub(at(0.0, 0.0, 1.0), middle),
    );
    let normal = unit(cross(one, two));
    // Its own axis has to stand on the plane, or mirroring is no reflection in the world.
    let out = unit(sub(at(1.0, 0.0, 0.0), middle));
    let world = (0..3).find(|&k| normal[k].abs() > 1.0 - 1e-9 && out[k].abs() > 1.0 - 1e-9);
    let found = world.map(|axis| Mirror {
        axis,
        origin: middle[axis],
    });
    found.ok_or_else(|| {
        format!(
            "the plane of symmetry of part {} does not stand across an axis of the world; turn the part straight, or \
             say --one-side",
            part.name
        )
    })
}

// ----------------------------------------------------------------------
/// The numbers of the parts that a command works on.
// ----------------------------------------------------------------------
pub(crate) fn chosen(data: &Data, choice: &Choice) -> Result<Vec<u32>, String> {
    let model = &data.model;
    let only_source: Vec<u64> = data
        .shaping
        .values
        .get(SOURCE_PARTS)
        .and_then(Value::as_array)
        .map(|ids| ids.iter().filter_map(Value::as_u64).collect())
        .unwrap_or_default();
    let worked = |part: &Part| !only_source.contains(&u64::from(part.id()));
    let named = |name: &str| {
        let part = model
            .part_named(name)
            .ok_or_else(|| format!("there is no part '{name}'"))?;
        match worked(part) {
            true => Ok(part.id()),
            false => Err(format!("part {name} is the source; it is not worked on")),
        }
    };

    let mut ids = BTreeSet::new();
    for name in &choice.parts {
        ids.insert(named(name)?);
    }
    if let Some(region) = &choice.region {
        let found = data.selections.get(region).ok_or_else(|| {
            let known: Vec<&str> = data.selections.keys().map(String::as_str).collect();
            let known = match known.is_empty() {
                true => "none".into(),
                false => known.join(", "),
            };
            format!("no region '{region}'; selected: {known}")
        })?;
        ids.insert(named(&found.part)?);
    }

    if ids.is_empty() && choice.every {
        let all = model.parts.iter().filter(|part| worked(part));
        ids.extend(all.map(|part| part.id()));
    }
    if ids.is_empty() {
        let all: Vec<&Part> = model.parts.iter().filter(|part| worked(part)).collect();
        let full: Vec<&Part> = all
            .iter()
            .copied()
            .filter(|part| !part.mesh.co.is_empty())
            .collect();
        match (full.as_slice(), all.as_slice()) {
            ([one], _) | ([], [one]) => {
                ids.insert(one.id());
            }
            _ => {
                let names: Vec<&str> = full.iter().map(|part| part.name.as_str()).collect();
                let names = match names.is_empty() {
                    true => "none".into(),
                    false => names.join(", "),
                };
                return Err(format!(
                    "say which part with --part or a selection; there are: {names}"
                ));
            }
        }
    }

    // A twin may be in another part, which then is worked on too; one that is the source stays as it is.
    if !choice.one_side {
        let mut todo: Vec<u32> = ids.iter().copied().collect();
        while let Some(id) = todo.pop() {
            let Some(part) = model.part(id) else {
                continue;
            };
            for &number in &part.mesh.point_id {
                if let Some((other, _)) = data.symmetry.twin(id, number)
                    && model.part(other).is_some_and(worked)
                    && ids.insert(other)
                {
                    todo.push(other);
                }
            }
        }
    }

    // In the order of the model.
    let order = model.parts.iter().map(|part| part.id());
    Ok(order.filter(|id| ids.contains(id)).collect())
}
