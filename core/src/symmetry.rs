/* BLOCK_HEADER_BEGIN =======================================================================
File    : symmetry.rs
Updated : 2026-12-31

# Description
Left and right symmetry: which parts have a mirror plane, which points are each other's image, and
carrying a change of one side over to the other.

# Notes and constraints
work/symmetry.json          {"parts": {"<part number>": {"axis": "x", "position": 0.0}}}
work/symmetry/<part>.npz    point, part, twin (u32): for each point of the part that has a twin,
                            its number, the part of the twin and the number of the twin
A plane stands across an axis of its part's own coordinates. A point on the plane is its own twin.
A twin may be a point of another part whose plane is the same in the world.
It is off unless turned on, and a command follows it where it wants to: unlike locks, nothing
forces it on a change.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, HashMap, HashSet};

use serde_json::{Map, Value, json};

use crate::command::Opt;
use crate::folder::{Edit, View};
use crate::formats::{axes, in_world};
use crate::mesh::Mesh;
use crate::model::{Model, Part};
use crate::npz::{self, Array, Data};
use crate::paths::{SYMMETRY, TWINS};

// ----------------------------------------------------------------------
/// The option of a command that follows symmetry unless told not to.
// ----------------------------------------------------------------------
pub const ONE_SIDE: Opt = Opt {
    name: "--one-side",
    value: "",
    default: "",
    about: "change one side only, also where the part is symmetric",
};

// ------------------------------------------------------------
/// Points closer than this are at the same place.
// ------------------------------------------------------------
const SAME: f64 = 1e-9;

// ----------------------------------------------------------------------
/// How far from its mirror place a twin may be, in usual edge lengths.
// ----------------------------------------------------------------------
const TWIN: f64 = 0.1;

// ----------------------------------------------------------------------
/// A part looks symmetric when more of its points than this have twins.
// ----------------------------------------------------------------------
const LOOKS: f64 = 0.9;

// The place of each point of a part by its number.
type Places = HashMap<u32, usize>;

// ============================================================
/// An axis of a part.
// ============================================================
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Axis {
    /// Left and right of a model that faces -y.
    X,
    /// The second axis.
    Y,
    /// The third axis.
    Z,
}

// ============================================================
/// The mirror plane of a part.
// ============================================================
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Plane {
    // ------------------------------------------------------------
    /// The axis that it stands across.
    // ------------------------------------------------------------
    pub axis: Axis,

    // ----------------------------------------------------------------------
    /// Where it cuts that axis, in the coordinates of the part.
    // ----------------------------------------------------------------------
    pub position: f64,
}

// ============================================================
/// How many points of a part found what.
// ============================================================
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Paired {
    // ------------------------------------------------------------
    /// Pairs of two different points.
    // ------------------------------------------------------------
    pub pairs: usize,

    // ------------------------------------------------------------
    /// Points on the plane.
    // ------------------------------------------------------------
    pub middle: usize,

    // ------------------------------------------------------------
    /// Points without a twin.
    // ------------------------------------------------------------
    pub alone: usize,
}

// ============================================================
/// What carrying a change over did.
// ============================================================
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Carried {
    // ------------------------------------------------------------
    /// Points that were put where the other side went.
    // ------------------------------------------------------------
    pub written: usize,

    // ----------------------------------------------------------------------
    /// Moved points of symmetric parts without a twin, as part and point
    /// numbers.
    // ----------------------------------------------------------------------
    pub alone: Vec<(u32, u32)>,
}

// ============================================================
/// The symmetry of a folder.
// ============================================================
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Symmetry {
    planes: BTreeMap<u32, Plane>,
    // For each part, point number to part number and point number of its twin.
    twins: BTreeMap<u32, BTreeMap<u32, (u32, u32)>>,
}

impl Axis {
    // ------------------------------------------------------------
    /// The axis that a word names.
    // ------------------------------------------------------------
    pub fn parse(word: &str) -> Option<Axis> {
        [Axis::X, Axis::Y, Axis::Z]
            .into_iter()
            .find(|axis| axis.name() == word)
    }

    // ------------------------------------------------------------
    /// Its word.
    // ------------------------------------------------------------
    pub fn name(self) -> &'static str {
        match self {
            Axis::X => "x",
            Axis::Y => "y",
            Axis::Z => "z",
        }
    }
}

impl Plane {
    // ------------------------------------------------------------
    /// The image of a point in the coordinates of the part.
    // ------------------------------------------------------------
    pub fn flip(&self, mut p: [f64; 3]) -> [f64; 3] {
        let axis = self.axis as usize;
        p[axis] = 2.0 * self.position - p[axis];
        p
    }
}

impl Symmetry {
    // region: asking

    // ------------------------------------------------------------
    /// The plane of a part; None when it is not symmetric.
    // ------------------------------------------------------------
    pub fn plane(&self, part: u32) -> Option<Plane> {
        self.planes.get(&part).copied()
    }

    // ------------------------------------------------------------
    /// The numbers of the symmetric parts.
    // ------------------------------------------------------------
    pub fn parts(&self) -> impl Iterator<Item = u32> {
        self.planes.keys().copied()
    }

    // ----------------------------------------------------------------------
    /// The twin of a point, as part and point numbers; itself on the plane.
    // ----------------------------------------------------------------------
    pub fn twin(&self, part: u32, point: u32) -> Option<(u32, u32)> {
        self.twins.get(&part)?.get(&point).copied()
    }

    // endregion: asking

    // region: changing

    // --------------------------------------------------------------------------------
    /// Give parts a plane and find the twins of their points, among themselves
    /// and among the points of other symmetric parts that have none.
    // --------------------------------------------------------------------------------
    pub fn turn_on(&mut self, model: &Model, parts: &[u32], plane: Plane) -> Vec<(u32, Paired)> {
        self.turn_off(parts);
        for &part in parts {
            self.planes.insert(part, plane);
        }
        self.pair(model, |part, _| parts.contains(&part));

        parts
            .iter()
            .filter_map(|&id| {
                let part = model.part(id)?;
                let mut out = Paired::default();
                for &number in &part.mesh.point_id {
                    match self.twin(id, number) {
                        None => out.alone += 1,
                        Some(twin) if twin == (id, number) => out.middle += 1,
                        // Of two points of one part, the pair is counted at the smaller number.
                        Some((other, twin)) if other != id || number < twin => out.pairs += 1,
                        Some(_) => {}
                    }
                }
                Some((id, out))
            })
            .collect()
    }

    // ------------------------------------------------------------
    /// Take the planes of parts away, with all pairs with their points.
    // ------------------------------------------------------------
    pub fn turn_off(&mut self, parts: &[u32]) {
        for part in parts {
            self.planes.remove(part);
            self.twins.remove(part);
        }
        for twins in self.twins.values_mut() {
            twins.retain(|_, twin| !parts.contains(&twin.0));
        }
    }

    // --------------------------------------------------------------------------------
    /// Carry the moves of points from `before` to `after` over to their
    /// twins. Where both of a pair moved they meet in the middle, so a point
    /// on the plane stays on it. A locked twin is moved too, and the step is
    /// then refused when it is written.
    // --------------------------------------------------------------------------------
    pub fn carry(&self, before: &Model, after: &mut Model) -> Carried {
        let mut out = Carried::default();
        let places = |model: &Model, id: u32| -> Places {
            let numbers = model.part(id).map(|part| part.mesh.point_id.as_slice());
            numbers.into_iter().flatten().copied().zip(0..).collect()
        };
        let maps: BTreeMap<u32, (Places, Places)> = self
            .parts()
            .map(|id| (id, (places(before, id), places(after, id))))
            .collect();
        let frames: BTreeMap<u32, Frame> = self
            .parts()
            .filter_map(|id| Some((id, Frame::of(after, after.part(id)?))))
            .collect();

        // Where a point of one part is in another one after mirroring it in the first.
        let across = |from: u32, to: u32, p: [f64; 3]| -> Option<[f64; 3]> {
            let image = self.plane(from)?.flip(p);
            match from == to {
                true => Some(image),
                false => frames.get(&to)?.local(frames.get(&from)?.world(image)),
            }
        };
        let moved = |part: u32, number: u32| -> Option<[f64; 3]> {
            let (then, now) = maps.get(&part)?;
            let now = after.part(part)?.mesh.co[*now.get(&number)?];
            let then = before.part(part)?.mesh.co[*then.get(&number)?];
            (now.map(f64::to_bits) != then.map(f64::to_bits)).then_some(now)
        };

        let mut targets: Vec<(u32, usize, [f64; 3])> = Vec::new();
        for (&id, (_, now)) in &maps {
            let Some(part) = after.part(id) else {
                continue;
            };
            for &number in &part.mesh.point_id {
                let Some(point) = moved(id, number) else {
                    continue;
                };
                let Some((other, twin)) = self.twin(id, number) else {
                    out.alone.push((id, number));
                    continue;
                };
                match moved(other, twin) {
                    Some(other_point) => {
                        if let Some(image) = across(other, id, other_point) {
                            let middle = [0, 1, 2].map(|i| (point[i] + image[i]) / 2.0);
                            targets.push((id, now[&number], middle));
                        }
                    }
                    None => {
                        let at = maps.get(&other).and_then(|maps| maps.1.get(&twin));
                        if let (Some(&at), Some(image)) = (at, across(id, other, point)) {
                            targets.push((other, at, image));
                        }
                    }
                }
            }
        }

        for (part, at, target) in targets {
            if let Some(part) = after.part_mut(part) {
                let point = &mut part.mesh.co[at];
                // What is already where it belongs keeps its place to the last digit.
                if distance(*point, target) > SAME {
                    *point = target;
                    out.written += 1;
                }
            }
        }
        out
    }

    // --------------------------------------------------------------------------------
    /// Keep the pairs in step with a model whose faces changed: pairs with
    /// points that are gone are dropped and new points get their twins.
    // --------------------------------------------------------------------------------
    pub(crate) fn follow(&mut self, model: &Model) {
        let gone: Vec<u32> = self
            .parts()
            .filter(|&id| model.part(id).is_none())
            .collect();
        self.turn_off(&gone);

        let there: HashSet<(u32, u32)> = model
            .parts
            .iter()
            .flat_map(|part| part.mesh.point_id.iter().map(|&number| (part.id(), number)))
            .collect();
        for (&part, twins) in &mut self.twins {
            twins.retain(|&number, twin| there.contains(&(part, number)) && there.contains(twin));
        }

        let made: HashSet<(u32, u32)> = model
            .parts
            .iter()
            .flat_map(|part| {
                let steps = part.trail.0.iter();
                steps.flat_map(|step| step.made.iter().map(|made| (part.id(), made.0)))
            })
            .collect();
        if !made.is_empty() {
            self.pair(model, |part, number| made.contains(&(part, number)));
        }
    }

    // --------------------------------------------------------------------------------
    /// Pair points that have no twin, at least one of each pair being `fresh`:
    /// first within each part, then with other parts on the same plane.
    // --------------------------------------------------------------------------------
    fn pair(&mut self, model: &Model, fresh: impl Fn(u32, u32) -> bool) {
        let parts: Vec<(&Part, Plane)> = self
            .planes
            .iter()
            .filter_map(|(&id, &plane)| Some((model.part(id)?, plane)))
            .collect();

        for &(part, plane) in &parts {
            let id = part.id();
            let mesh = &part.mesh;
            let free = |at: usize| self.twin(id, mesh.point_id[at]).is_none();
            let found = matched(&mesh.co, plane, tolerance(mesh), |v, w| {
                free(v) && free(w) && (fresh(id, mesh.point_id[v]) || fresh(id, mesh.point_id[w]))
            });
            for (v, w) in found {
                self.join((id, mesh.point_id[v]), (id, mesh.point_id[w]));
            }
        }

        for &(part, plane) in &parts {
            let frame = Frame::of(model, part);
            let tolerance = tolerance(&part.mesh) * frame.longest();
            for &(other, other_plane) in &parts {
                if other.id() <= part.id()
                    || !frame.same_plane(plane, &Frame::of(model, other), other_plane)
                {
                    continue;
                }

                let theirs = Frame::of(model, other);
                let world: Vec<[f64; 3]> = other.mesh.co.iter().map(|&p| theirs.world(p)).collect();
                let grid = Grid::of(&world, tolerance);
                let mut found = Vec::new();
                for (v, &point) in part.mesh.co.iter().enumerate() {
                    let number = part.mesh.point_id[v];
                    if self.twin(part.id(), number).is_some() {
                        continue;
                    }

                    let image = frame.world(plane.flip(point));
                    for w in grid.near(image) {
                        let twin = other.mesh.point_id[w];
                        let gap = distance(image, world[w]);
                        if gap <= tolerance
                            && self.twin(other.id(), twin).is_none()
                            && (fresh(part.id(), number) || fresh(other.id(), twin))
                        {
                            found.push((gap, number, twin));
                        }
                    }
                }
                found.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));
                for (_, number, twin) in found {
                    if self.twin(part.id(), number).is_none()
                        && self.twin(other.id(), twin).is_none()
                    {
                        self.join((part.id(), number), (other.id(), twin));
                    }
                }
            }
        }
    }

    fn join(&mut self, a: (u32, u32), b: (u32, u32)) {
        self.twins.entry(a.0).or_default().insert(a.1, b);
        self.twins.entry(b.0).or_default().insert(b.1, a);
    }

    // endregion: changing

    // region: files

    // --------------------------------------------------------------------------------
    /// The symmetry in the files that `bytes` gives by their paths.
    // --------------------------------------------------------------------------------
    fn read(bytes: impl Fn(&str) -> Result<Option<Vec<u8>>, String>) -> Result<Symmetry, String> {
        let mut out = Symmetry::default();
        let Some(text) = bytes(SYMMETRY)? else {
            return Ok(out);
        };
        let broken = || format!("{SYMMETRY} cannot be read");
        let data: Value =
            serde_json::from_slice(&text).map_err(|e| format!("{}: {e}", broken()))?;
        for (id, plane) in data["parts"].as_object().ok_or_else(broken)? {
            let id: u32 = id.parse().map_err(|_| broken())?;
            let axis = plane["axis"].as_str().and_then(Axis::parse);
            let plane = Plane {
                axis: axis.ok_or_else(broken)?,
                position: plane["position"].as_f64().ok_or_else(broken)?,
            };
            out.planes.insert(id, plane);

            let path = format!("{TWINS}/{id}.npz");
            let Some(found) = bytes(&path)? else {
                continue;
            };
            let arrays: BTreeMap<String, Array> = npz::read(&found)
                .map_err(|e| format!("{path}: {e}"))?
                .into_iter()
                .collect();
            let column = |name: &str| {
                let array = arrays.get(name).cloned();
                array
                    .and_then(|array| array.to_integers::<u32>())
                    .ok_or_else(|| format!("{path} has no usable {name}"))
            };
            let (points, others, twins) = (column("point")?, column("part")?, column("twin")?);
            if points.len() != others.len() || points.len() != twins.len() {
                return Err(format!("{path} has arrays of different lengths"));
            }

            let pairs = points.into_iter().zip(others.into_iter().zip(twins));
            out.twins.insert(id, pairs.collect());
        }
        Ok(out)
    }

    fn files(&self) -> Result<Vec<(String, Vec<u8>)>, String> {
        let planes: Map<String, Value> = self
            .planes
            .iter()
            .map(|(id, plane)| {
                let plane = json!({"axis": plane.axis.name(), "position": plane.position});
                (id.to_string(), plane)
            })
            .collect();
        let text = format!("{:#}\n", json!({"parts": planes}));
        let mut out = vec![(SYMMETRY.to_string(), text.into_bytes())];

        for (id, twins) in &self.twins {
            if twins.is_empty() {
                continue;
            }

            let column = |pick: fn((&u32, &(u32, u32))) -> u32| {
                Array::flat(Data::U32(twins.iter().map(pick).collect()))
            };
            let bytes = npz::write(&[
                ("point".into(), column(|pair| *pair.0)),
                ("part".into(), column(|pair| pair.1.0)),
                ("twin".into(), column(|pair| pair.1.1)),
            ])?;
            out.push((format!("{TWINS}/{id}.npz"), bytes));
        }
        Ok(out)
    }

    // endregion: files
}

// --------------------------------------------------------------------------------
/// The axis across which a part looks symmetric about its origin, if it
/// does: most points have a twin, and not all of them lie on the plane.
// --------------------------------------------------------------------------------
pub fn detect(part: &Part) -> Option<Axis> {
    let mesh = &part.mesh;
    if mesh.faces() == 0 {
        return None;
    }

    let mut best: Option<(usize, Axis)> = None;
    for axis in [Axis::X, Axis::Y, Axis::Z] {
        let plane = Plane {
            axis,
            position: 0.0,
        };
        let found = matched(&mesh.co, plane, tolerance(mesh), |_, _| true);
        let points: usize = found.iter().map(|&(v, w)| 1 + usize::from(v != w)).sum();
        let two_sided = found.iter().any(|&(v, w)| v != w);
        if two_sided
            && points as f64 > mesh.co.len() as f64 * LOOKS
            && best.is_none_or(|best| points > best.0)
        {
            best = Some((points, axis));
        }
    }
    best.map(|best| best.1)
}

// ------------------------------------------------------------
/// How far a twin may be: a tenth of the usual edge length.
// ------------------------------------------------------------
pub(crate) fn tolerance(mesh: &Mesh) -> f64 {
    let mut around = vec![(0.0, 0u32); mesh.co.len()];
    for face in 0..mesh.faces() {
        let corners = mesh.face(face);
        for (&a, &b) in corners.iter().zip(corners.iter().cycle().skip(1)) {
            let length = distance(mesh.co[a as usize], mesh.co[b as usize]);
            for at in [a, b] {
                around[at as usize].0 += length;
                around[at as usize].1 += 1;
            }
        }
    }

    let mut means: Vec<f64> = around
        .into_iter()
        .filter(|&(_, count)| count > 0)
        .map(|(sum, count)| sum / f64::from(count))
        .collect();
    let middle = means.len() / 2;
    let usual = match means.is_empty() {
        true => 0.0,
        false => *means.select_nth_unstable_by(middle, f64::total_cmp).1,
    };
    (usual * TWIN).max(SAME)
}

// --------------------------------------------------------------------------------
/// Pairs of places, each with the one that mirrors it, the closest first;
/// no place is in two pairs. A place on the plane pairs with itself.
// --------------------------------------------------------------------------------
fn matched(
    co: &[[f64; 3]],
    plane: Plane,
    tolerance: f64,
    may: impl Fn(usize, usize) -> bool,
) -> Vec<(usize, usize)> {
    let grid = Grid::of(co, tolerance);
    let mut found = Vec::new();
    for (v, &point) in co.iter().enumerate() {
        let image = plane.flip(point);
        for w in grid.near(image).filter(|&w| w >= v) {
            let gap = distance(image, co[w]);
            if gap <= tolerance && may(v, w) {
                found.push((gap, v, w));
            }
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0).then((a.1, a.2).cmp(&(b.1, b.2))));

    let mut taken = vec![false; co.len()];
    let mut out = Vec::new();
    for (_, v, w) in found {
        if !taken[v] && !taken[w] {
            (taken[v], taken[w]) = (true, true);
            out.push((v, w));
        }
    }
    out
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f64>().sqrt()
}

// ============================================================
/// Places put into cells of a size, to find those near one.
// ============================================================
struct Grid {
    size: f64,
    cells: HashMap<[i64; 3], Vec<usize>>,
}

impl Grid {
    fn of(co: &[[f64; 3]], size: f64) -> Grid {
        let mut out = Grid {
            size: size.max(1e-12),
            cells: HashMap::new(),
        };
        for (at, &p) in co.iter().enumerate() {
            let cell = out.cell(p);
            out.cells.entry(cell).or_default().push(at);
        }
        out
    }

    fn cell(&self, p: [f64; 3]) -> [i64; 3] {
        p.map(|x| (x / self.size).floor() as i64)
    }

    // All places within one cell size of this one, and some a little further.
    fn near(&self, p: [f64; 3]) -> impl Iterator<Item = usize> {
        let [x, y, z] = self.cell(p);
        (0..27)
            .filter_map(move |i| {
                let cell = [
                    x.saturating_add(i % 3 - 1),
                    y.saturating_add(i / 3 % 3 - 1),
                    z.saturating_add(i / 9 - 1),
                ];
                self.cells.get(&cell)
            })
            .flatten()
            .copied()
    }
}

// ============================================================
/// From the coordinates of a part to the world and back.
// ============================================================
struct Frame {
    origin: [f64; 3],
    axes: [[f64; 3]; 3],
}

impl Frame {
    fn of(model: &Model, part: &Part) -> Frame {
        Frame {
            origin: in_world(model, part, [0.0; 3]),
            axes: axes(model, part),
        }
    }

    fn world(&self, p: [f64; 3]) -> [f64; 3] {
        [0, 1, 2].map(|i| self.origin[i] + (0..3).map(|a| self.axes[a][i] * p[a]).sum::<f64>())
    }

    // None for a flattened part.
    fn local(&self, p: [f64; 3]) -> Option<[f64; 3]> {
        let cross = |a: [f64; 3], b: [f64; 3]| {
            [
                a[1] * b[2] - a[2] * b[1],
                a[2] * b[0] - a[0] * b[2],
                a[0] * b[1] - a[1] * b[0],
            ]
        };
        let dot = |a: [f64; 3], b: [f64; 3]| (0..3).map(|i| a[i] * b[i]).sum::<f64>();
        let [x, y, z] = self.axes;
        let rows = [cross(y, z), cross(z, x), cross(x, y)];
        let volume = dot(x, rows[0]);
        if volume == 0.0 {
            return None;
        }

        let from = [0, 1, 2].map(|i| p[i] - self.origin[i]);
        Some(rows.map(|row| dot(row, from) / volume))
    }

    fn longest(&self) -> f64 {
        let lengths = self.axes.map(|axis| distance(axis, [0.0; 3]));
        lengths.into_iter().fold(0.0, f64::max)
    }

    // Whether mirroring in the one plane does in the world what mirroring in the other does.
    fn same_plane(&self, mine: Plane, other: &Frame, theirs: Plane) -> bool {
        [[0.0; 3], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]]
            .into_iter()
            .all(|p| {
                let by_me = self.local(p).map(|p| self.world(mine.flip(p)));
                let by_them = other.local(p).map(|p| other.world(theirs.flip(p)));
                matches!((by_me, by_them), (Some(a), Some(b)) if distance(a, b) < 1e-6)
            })
    }
}

impl View<'_> {
    // ------------------------------------------------------------
    /// The symmetry of the folder.
    // ------------------------------------------------------------
    pub fn symmetry(&self) -> Result<Symmetry, String> {
        Symmetry::read(|path| self.bytes(path))
    }
}

impl Edit {
    // ------------------------------------------------------------
    /// The symmetry as it will be.
    // ------------------------------------------------------------
    pub fn symmetry(&self) -> Result<Symmetry, String> {
        Symmetry::read(|path| self.bytes(path))
    }

    // ------------------------------------------------------------
    /// Put this symmetry in the place of that of the folder.
    // ------------------------------------------------------------
    pub fn put_symmetry(&mut self, symmetry: &Symmetry) -> Result<(), String> {
        let files = match symmetry.planes.is_empty() {
            true => Vec::new(),
            false => symmetry.files()?,
        };
        // What it no longer has goes with it.
        let mut old = self.list(TWINS)?;
        if self.bytes(SYMMETRY)?.is_some() {
            old.push(SYMMETRY.into());
        }
        for path in old {
            if !files.iter().any(|file| file.0 == path) {
                self.remove(&path)?;
            }
        }
        for (path, bytes) in files {
            self.write(&path, bytes)?;
        }
        Ok(())
    }
}
