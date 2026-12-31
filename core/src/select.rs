/* BLOCK_HEADER_BEGIN =======================================================================
File    : select.rs
Updated : 2026-12-31

# Description
The named selections of a work folder, what their locks hold, and how they go along when the faces
of a part change.

# Notes and constraints
work/select.json    {"regions": {"<name>": {"part": "<name>", "faces": [], "points": [],
                    "rim": [], "closed": true, "locked": false, "joints": [], "other_side": [],
                    "kept": {"<key>": <value>}}}}
Points and faces are named by their numbers. A name belongs to one part. A value under "kept" of
the form {"points": [..]} holds point numbers, which are renewed with those of the selection.
`joints`, `other_side` and `kept` are left out when empty.
A lock is held where a step is written (`Edit::commit`), so for every command: no locked point
moves or goes, no edge between two of them goes, and no face of only such points changes.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};

use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use crate::folder::{Edit, View};
use crate::formats::in_world;
use crate::mesh::Mesh;
use crate::model::{Model, Part};
use crate::paths::SELECT;
use crate::symmetry::Symmetry;

// ----------------------------------------------------------------------
/// The key under which a kept value holds point numbers.
// ----------------------------------------------------------------------
pub const POINTS: &str = "points";

// ============================================================
/// A named selection.
// ============================================================
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Selection {
    // ------------------------------------------------------------
    /// The name of its part.
    // ------------------------------------------------------------
    pub part: String,

    // ------------------------------------------------------------
    /// The numbers of its faces.
    // ------------------------------------------------------------
    pub faces: Vec<u32>,

    // ----------------------------------------------------------------------
    /// The numbers of points it holds beside those of its faces.
    // ----------------------------------------------------------------------
    pub points: Vec<u32>,

    // ------------------------------------------------------------
    /// The numbers of the points along its rim, in order.
    // ------------------------------------------------------------
    pub rim: Vec<u32>,

    // ------------------------------------------------------------
    /// Whether the rim goes round.
    // ------------------------------------------------------------
    pub closed: bool,

    // ------------------------------------------------------------
    /// Where the separate lines of a rim meet.
    // ------------------------------------------------------------
    pub joints: Vec<u32>,

    // ----------------------------------------------------------------------
    /// Those of the faces that lie on the second side of the rim.
    // ----------------------------------------------------------------------
    pub other_side: Vec<u32>,

    // ------------------------------------------------------------
    /// Whether no command may change it.
    // ------------------------------------------------------------
    pub locked: bool,

    // ----------------------------------------------------------------------
    /// What a section keeps about it, by keys of its own.
    // ----------------------------------------------------------------------
    pub kept: Map<String, Value>,
}

// ============================================================
/// The selections of a folder by their names, in the order they were made.
// ============================================================
pub type Selections = IndexMap<String, Selection>;

// ------------------------------------------------------------
/// The selections in the text of a select.json.
// ------------------------------------------------------------
pub fn parse(text: &[u8]) -> Result<Selections, String> {
    let broken = || format!("{SELECT} cannot be read");
    let data: Value = serde_json::from_slice(text).map_err(|e| format!("{}: {e}", broken()))?;
    let numbers = |value: &Value| match value {
        Value::Null => Some(Vec::new()),
        found => found
            .as_array()?
            .iter()
            .map(|x| x.as_u64().and_then(|x| u32::try_from(x).ok()))
            .collect::<Option<Vec<u32>>>(),
    };
    let one = |found: &Value| {
        Some(Selection {
            part: found["part"].as_str()?.to_string(),
            faces: numbers(&found["faces"])?,
            points: numbers(&found["points"])?,
            rim: numbers(&found["rim"])?,
            closed: found["closed"].as_bool().unwrap_or(false),
            joints: numbers(&found["joints"])?,
            other_side: numbers(&found["other_side"])?,
            locked: found["locked"].as_bool().unwrap_or(false),
            kept: found["kept"].as_object().cloned().unwrap_or_default(),
        })
    };

    data["regions"]
        .as_object()
        .ok_or_else(broken)?
        .iter()
        .map(|(name, found)| Some((name.clone(), one(found)?)))
        .collect::<Option<_>>()
        .ok_or_else(broken)
}

// ------------------------------------------------------------
/// The text of a select.json.
// ------------------------------------------------------------
pub fn text(selections: &Selections) -> String {
    let one = |selection: &Selection| {
        let mut out = json!({
            "part": selection.part, "faces": selection.faces, "points": selection.points,
            "rim": selection.rim, "closed": selection.closed, "locked": selection.locked,
        });
        if !selection.joints.is_empty() {
            out["joints"] = json!(selection.joints);
        }
        if !selection.other_side.is_empty() {
            out["other_side"] = json!(selection.other_side);
        }
        if !selection.kept.is_empty() {
            out["kept"] = json!(selection.kept);
        }
        out
    };
    let regions: Map<String, Value> = selections
        .iter()
        .map(|(name, selection)| (name.clone(), one(selection)))
        .collect();
    format!("{:#}\n", json!({"regions": regions}))
}

impl Selection {
    // --------------------------------------------------------------------------------
    /// Which points of the mesh of its part it holds, by their places: those
    /// it names and those of its faces.
    // --------------------------------------------------------------------------------
    pub fn covered(&self, mesh: &Mesh) -> Vec<bool> {
        let faces: HashSet<u32> = self.faces.iter().copied().collect();
        let corners = (0..mesh.faces())
            .filter(|&face| faces.contains(&mesh.face_id[face]))
            .flat_map(|face| mesh.face(face))
            .map(|&corner| mesh.point_id[corner as usize]);
        let held: HashSet<u32> =
            held_points(&self.points, &self.rim, &self.joints, corners).collect();
        mesh.point_id.iter().map(|id| held.contains(id)).collect()
    }
}

// --------------------------------------------------------------------------------
/// The points a selection holds, however they are told: those it names, on
/// its rim or elsewhere, and the corners of its faces. Some come more than once.
// --------------------------------------------------------------------------------
pub fn held_points<'a, T: Copy>(
    points: &'a [T],
    rim: &'a [T],
    joints: &'a [T],
    corners: impl Iterator<Item = T> + 'a,
) -> impl Iterator<Item = T> + 'a {
    let named = [points, rim, joints].into_iter().flatten().copied();
    named.chain(corners)
}

// ----------------------------------------------------------------------
/// The color of the faces of each selection, one after the other in the
/// order they were made.
// ----------------------------------------------------------------------
const TINTS: [[u8; 3]; 6] = [
    [228, 156, 120],
    [150, 190, 130],
    [130, 170, 215],
    [205, 160, 210],
    [215, 200, 120],
    [130, 195, 195],
];

// ----------------------------------------------------------------------
/// The color of each face that is in a selection, by the number
/// of its part and then its own. The second side of a rim is a
/// little darker, so that the sides show.
// ----------------------------------------------------------------------
pub fn tints(model: &Model, selections: &Selections) -> HashMap<u32, BTreeMap<u32, [u8; 3]>> {
    let mut out: HashMap<u32, BTreeMap<u32, [u8; 3]>> = HashMap::new();
    for (selection, color) in selections.values().zip(TINTS.iter().cycle()) {
        let Some(part) = model.part_named(&selection.part) else {
            continue;
        };
        if selection.faces.is_empty() {
            continue;
        }

        let faces = out.entry(part.id()).or_default();
        faces.extend(selection.faces.iter().map(|&face| (face, *color)));
        let darker = color.map(|c| (f64::from(c) * 0.8) as u8);
        faces.extend(selection.other_side.iter().map(|&face| (face, darker)));
    }
    out
}

// --------------------------------------------------------------------------------
/// Which points of a part are locked, by their places in its mesh. For a
/// command to leave them out before `Edit::commit` would refuse it.
// --------------------------------------------------------------------------------
pub fn locked(part: &Part, selections: &Selections) -> Vec<bool> {
    let mut out = vec![false; part.mesh.co.len()];
    let locks = selections
        .values()
        .filter(|selection| selection.locked && selection.part == part.name);
    for selection in locks {
        for (out, covered) in out.iter_mut().zip(selection.covered(&part.mesh)) {
            *out |= covered;
        }
    }
    out
}

// --------------------------------------------------------------------------------
/// Which points the locks hold, as part number and point number: those that
/// locked selections cover, and their twins across a plane of symmetry.
// --------------------------------------------------------------------------------
pub fn held(model: &Model, selections: &Selections, symmetry: &Symmetry) -> BTreeSet<(u32, u32)> {
    let mut out = BTreeSet::new();
    for part in &model.parts {
        let numbers = part.mesh.point_id.iter().zip(locked(part, selections));
        for (&number, _) in numbers.filter(|(_, locked)| *locked) {
            out.insert((part.id(), number));
            out.extend(symmetry.twin(part.id(), number));
        }
    }
    out
}

// --------------------------------------------------------------------------------
/// Refuses a model that changes what the locks of the selections hold in
/// the model before it.
// --------------------------------------------------------------------------------
pub fn keeps_locks(before: &Model, after: &Model, selections: &Selections) -> Result<(), String> {
    // The points that would change, by part name and number.
    let mut broken: BTreeSet<(&str, u32)> = BTreeSet::new();
    for part in &before.parts {
        let locked = locked(part, selections);
        if !locked.contains(&true) {
            continue;
        }

        let mesh = &part.mesh;
        let Some(now) = after.part(part.id()) else {
            let all = (0..mesh.co.len()).filter(|&at| locked[at]);
            broken.extend(all.map(|at| (part.name.as_str(), mesh.point_id[at])));
            continue;
        };
        let places: HashMap<u32, usize> = now.mesh.point_id.iter().copied().zip(0..).collect();
        let bits = |p: [f64; 3]| p.map(f64::to_bits);
        let mut note = |at: u32| {
            broken.insert((part.name.as_str(), mesh.point_id[at as usize]));
        };

        for (at, &point) in (0..).zip(&mesh.co).filter(|&(at, _)| locked[at as usize]) {
            let stays = places.get(&mesh.point_id[at as usize]).is_some_and(|&to| {
                let there = now.mesh.co[to];
                bits(there) == bits(point)
                    && bits(in_world(after, now, there)) == bits(in_world(before, part, point))
            });
            if !stays {
                note(at);
            }
        }

        let sides = sides(&now.mesh);
        let edge = |a: u32, b: u32| (a.min(b), a.max(b));
        for [a, b] in edges(mesh) {
            let (first, second) = (mesh.point_id[a as usize], mesh.point_id[b as usize]);
            if locked[a as usize] && locked[b as usize] && !sides.contains(&edge(first, second)) {
                note(a);
                note(b);
            }
        }

        let faces: HashMap<u32, usize> = now.mesh.face_id.iter().copied().zip(0..).collect();
        for face in 0..mesh.faces() {
            let corners = mesh.face(face);
            if !corners.iter().all(|&at| locked[at as usize]) {
                continue;
            }

            let numbers: Vec<u32> = corners
                .iter()
                .map(|&at| mesh.point_id[at as usize])
                .collect();
            let stays = faces.get(&mesh.face_id[face]).is_some_and(|&to| {
                let there: Vec<u32> = now
                    .mesh
                    .face(to)
                    .iter()
                    .map(|&at| now.mesh.point_id[at as usize])
                    .collect();
                // The same corners in the same order round, wherever the list starts.
                there.len() == numbers.len()
                    && (0..there.len()).any(|turn| {
                        (0..there.len()).all(|i| there[(i + turn) % there.len()] == numbers[i])
                    })
            });
            if !stays {
                corners.iter().for_each(|&at| note(at));
            }
        }
    }

    if broken.is_empty() {
        return Ok(());
    }

    let holds = |name: &str, selection: &Selection| {
        let part = before.part_named(name);
        part.is_some_and(|part| {
            let covered = selection.covered(&part.mesh);
            broken.iter().any(|&(of, number)| {
                let at = part.mesh.point_id.iter().position(|&id| id == number);
                of == name && at.is_some_and(|at| covered[at])
            })
        })
    };
    let names: Vec<&str> = selections
        .iter()
        .filter(|(_, selection)| selection.locked && holds(&selection.part, selection))
        .map(|(name, _)| name.as_str())
        .collect();
    let shown: Vec<u32> = broken.iter().take(8).map(|found| found.1).collect();
    Err(format!(
        "nothing was changed: it would change {} points locked by {}, such as {shown:?}; unlock the selection first",
        broken.len(),
        names.join(", ")
    ))
}

// ------------------------------------------------------------
/// The edges of the faces and the loose ones, as places.
// ------------------------------------------------------------
fn edges(mesh: &Mesh) -> impl Iterator<Item = [u32; 2]> {
    let faces = (0..mesh.faces()).flat_map(|face| {
        let corners = mesh.face(face);
        let next = corners.iter().cycle().skip(1);
        corners.iter().zip(next).map(|(&a, &b)| [a, b])
    });
    faces.chain(mesh.edges.iter().copied())
}

// ------------------------------------------------------------
/// The edges as point numbers, the smaller one first.
// ------------------------------------------------------------
fn sides(mesh: &Mesh) -> HashSet<(u32, u32)> {
    edges(mesh)
        .map(|[a, b]| {
            let (a, b) = (mesh.point_id[a as usize], mesh.point_id[b as usize]);
            (a.min(b), a.max(b))
        })
        .collect()
}

// region: going along

// --------------------------------------------------------------------------------
/// Renews the numbers of the selections after the faces of parts changed,
/// and drops those that hold nothing any more. Returns what was lost.
// --------------------------------------------------------------------------------
pub(crate) fn follow(selections: &mut Selections, model: &Model) -> Vec<String> {
    let mut lost = Vec::new();
    selections.retain(|name, selection| {
        let Some(part) = model.part_named(&selection.part) else {
            lost.push(format!("lost: the selection {name}, as its part is gone"));
            return false;
        };
        if part.trail.0.is_empty() {
            return true;
        }

        if !renumber(selection, part) {
            lost.push(format!(
                "lost: the rim of {name} no longer holds together; select it again"
            ));
        }
        let empty = selection.faces.is_empty()
            && selection.points.is_empty()
            && selection.rim.is_empty()
            && selection.joints.is_empty();
        if empty {
            lost.push(format!(
                "lost: the selection {name}: none of its points and faces are left"
            ));
        }
        !empty
    });
    lost
}

// ------------------------------------------------------------
/// One selection in the numbers of its part now; false when its rim was lost.
// ------------------------------------------------------------
fn renumber(selection: &mut Selection, part: &Part) -> bool {
    let mesh = &part.mesh;
    let there: HashSet<u32> = mesh.point_id.iter().copied().collect();
    let one = |mut number: u32| {
        for step in &part.trail.0 {
            number = step.merged.get(&number).copied().unwrap_or(number);
        }
        there.contains(&number).then_some(number)
    };
    let points = |old: &[u32]| {
        let mut seen = HashSet::new();
        old.iter()
            .filter_map(|&number| one(number))
            .filter(|&number| seen.insert(number))
            .collect::<Vec<u32>>()
    };

    let faces_there: HashSet<u32> = mesh.face_id.iter().copied().collect();
    let faces = |old: &[u32]| {
        let mut held: HashSet<u32> = old.iter().copied().collect();
        let mut all = old.to_vec();
        for step in &part.trail.0 {
            for &(new, from) in &step.faces {
                if held.contains(&from) && held.insert(new) {
                    all.push(new);
                }
            }
        }
        all.retain(|face| faces_there.contains(face));
        all
    };

    let rim = match selection.rim.is_empty() {
        true => Some(Vec::new()),
        false => run(&points(&selection.rim), selection.closed, part),
    };
    selection.faces = faces(&selection.faces);
    selection.other_side = faces(&selection.other_side);
    selection.points = points(&selection.points);
    selection.joints = points(&selection.joints);
    for value in selection.kept.values_mut() {
        if let Some(found) = value.get_mut(POINTS)
            && let Ok(old) = serde_json::from_value::<Vec<u32>>(found.clone())
        {
            *found = json!(points(&old));
        }
    }

    match rim {
        Some(rim) => {
            selection.rim = rim;
            true
        }
        None => {
            // The points of a lost rim are still part of the selection.
            let kept = points(&selection.rim);
            for number in kept {
                if !selection.points.contains(&number) {
                    selection.points.push(number);
                }
            }
            selection.rim.clear();
            selection.joints.clear();
            selection.closed = false;
            false
        }
    }
}

// --------------------------------------------------------------------------------
/// A run of points along edges: neighbours that are not joined by an edge
/// any more are joined by the shortest way over new points. None where
/// there is no such way.
// --------------------------------------------------------------------------------
fn run(kept: &[u32], closed: bool, part: &Part) -> Option<Vec<u32>> {
    if kept.len() < 2 {
        return None;
    }

    let fresh: HashSet<u32> = part
        .trail
        .0
        .iter()
        .flat_map(|step| step.made.iter().map(|made| made.0))
        .collect();
    let mut near: HashMap<u32, Vec<u32>> = HashMap::new();
    let mut sides: Vec<(u32, u32)> = sides(&part.mesh).into_iter().collect();
    sides.sort_unstable();
    for (a, b) in sides {
        near.entry(a).or_default().push(b);
        near.entry(b).or_default().push(a);
    }

    // The points strictly between two.
    let between = |from: u32, to: u32| -> Option<Vec<u32>> {
        let mut before: HashMap<u32, u32> = HashMap::new();
        let mut todo = VecDeque::from([from]);
        while let Some(at) = todo.pop_front() {
            for &next in near.get(&at).into_iter().flatten() {
                if next == to {
                    let mut way = vec![at];
                    while let Some(&back) = way.last().and_then(|last| before.get(last)) {
                        way.push(back);
                    }
                    way.pop();
                    way.reverse();
                    return Some(way);
                }
                if next != from && fresh.contains(&next) && !before.contains_key(&next) {
                    before.insert(next, at);
                    todo.push_back(next);
                }
            }
        }
        None
    };

    let pairs = if closed && kept.len() > 2 {
        kept.len()
    } else {
        kept.len() - 1
    };
    let mut out = Vec::new();
    for i in 0..pairs {
        let (a, b) = (kept[i], kept[(i + 1) % kept.len()]);
        out.push(a);
        out.extend(between(a, b)?);
    }
    if pairs < kept.len() {
        out.extend(kept.last());
    }
    Some(out)
}

// endregion: going along

impl View<'_> {
    // ------------------------------------------------------------
    /// The selections of the folder.
    // ------------------------------------------------------------
    pub fn selections(&self) -> Result<Selections, String> {
        match self.bytes(SELECT)? {
            Some(text) => parse(&text),
            None => Ok(Selections::new()),
        }
    }
}

impl Edit {
    // ------------------------------------------------------------
    /// The selections as they will be.
    // ------------------------------------------------------------
    pub fn selections(&self) -> Result<Selections, String> {
        match self.bytes(SELECT)? {
            Some(text) => parse(&text),
            None => Ok(Selections::new()),
        }
    }

    // ----------------------------------------------------------------------
    /// Put these selections in the place of those of the folder. After
    /// `put_model` in the same step, as that renews the numbers of the
    /// selections that are there.
    // ----------------------------------------------------------------------
    pub fn put_selections(&mut self, selections: &Selections) -> Result<(), String> {
        self.write(SELECT, text(selections).into_bytes())
    }
}
