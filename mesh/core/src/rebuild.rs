/* BLOCK_HEADER_BEGIN =======================================================================
File    : rebuild.rs
Updated : 2026-12-31

# Description
The two ways a working mesh goes back into its parts: points that moved, written into their places,
and other faces in the place of all, returned as a change of each part for `Model::reshape`.

# Notes and constraints
Both keep locks, carry moves to the other half of a mirrored mesh, and leave points that did not
move exactly as they are. Faces are refused where they would join two parts, where an edge would
have more than two faces or faces that look opposite ways, and where the halves of a mirrored mesh
would no longer be alike. Nothing here writes the folder; `Editing` does.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use modelique_core::carry::{Change, Origin, Shares};
use modelique_core::model::Model;

use crate::faces::{Joints, paired, turned};
use crate::mesh::{Edge, Mesh, key, steps};
use crate::vec3::*;
use crate::working::{Mirror, Order, SAME, Seat, Working};

// ------------------------------------------------------------
/// What a change that did not fill them in is told to have lost.
// ------------------------------------------------------------
const BARE_FACES: &str = "material slot and shading";

// ----------------------------------------------------------------------
/// The share a point that went into another one has in it, so that what
/// refers to it goes along; too small to change a value.
// ----------------------------------------------------------------------
const MERGED: f64 = 1e-9;

// ============================================================
/// A mesh with other faces. Points and faces that stay need not keep their places.
// ============================================================
#[derive(Clone, Debug, Default)]
pub struct Rebuilt {
    // ------------------------------------------------------------
    /// Where each point is, in the world.
    // ------------------------------------------------------------
    pub co: Vec<V3>,

    // ------------------------------------------------------------
    /// Where each point is on the shape that points are kept on.
    // ------------------------------------------------------------
    pub shape: Vec<V3>,

    // ------------------------------------------------------------
    /// The faces, wound as `Working::faces` are.
    // ------------------------------------------------------------
    pub faces: Vec<Vec<usize>>,

    // ----------------------------------------------------------------------
    /// For each face the one from before that it was made of; it belongs to
    /// the same selections. None for one made where there was none; it
    /// belongs to no selection.
    // ----------------------------------------------------------------------
    pub faces_from: Vec<Option<usize>>,

    // ------------------------------------------------------------
    /// For each point from before its place now, or None when it is gone.
    // ------------------------------------------------------------
    pub points_to: Vec<Option<usize>>,

    // ----------------------------------------------------------------------
    /// On a mirrored mesh, which of the points made anew are each other's
    /// image; one in the middle is its own. Points from before keep their
    /// twins and are not named here.
    // ----------------------------------------------------------------------
    pub pairs: Vec<(usize, usize)>,

    // ----------------------------------------------------------------------
    /// For each point made anew, the points from before that it came from
    /// and their shares, so that weights, shape keys and UVs come along.
    /// Empty for all of them, or one entry for every point; the entries of
    /// points that stay are not looked at.
    // ----------------------------------------------------------------------
    pub from_points: Vec<Shares>,
}

// ============================================================
/// What a rebuild came to, before it is written.
// ============================================================
pub struct Built {
    // ------------------------------------------------------------
    /// The change of each part that is different, by its number.
    // ------------------------------------------------------------
    pub changes: Vec<(u32, Change)>,

    // ------------------------------------------------------------
    /// For each point from before its place now.
    // ------------------------------------------------------------
    pub points_to: Vec<Option<usize>>,

    // ----------------------------------------------------------------------
    /// Where the points kept their shape in the coordinates of their part,
    /// for each part that is different.
    // ----------------------------------------------------------------------
    pub shapes: Vec<(u32, Vec<V3>)>,

    ids: Vec<u32>,
    // Which part each point and face of the new mesh is in, and its place there.
    points: Vec<Seat>,
    faces: Vec<Seat>,
}

impl Built {
    // --------------------------------------------------------------------------------
    /// Reshape the parts of a model by the changes. A face made where there
    /// was none takes the material and shading of those beside it; one with
    /// none beside it takes the first material and is smooth, unless its part
    /// was flat all over. Returns what did not come along.
    // --------------------------------------------------------------------------------
    pub fn apply(&self, model: &mut Model) -> Result<Vec<String>, String> {
        let mut said = Vec::new();
        for (id, change) in &self.changes {
            // Faces of a part that was flat all over stay flat; else what has no neighbor is smooth.
            let smooth = model.part(*id).is_none_or(|part| {
                part.mesh.faces() == 0 || part.mesh.smooth.iter().any(|&smooth| smooth)
            });
            let lost = model.reshape(*id, change)?;
            let part = model.part_mut(*id).ok_or("a part is gone")?;
            let mesh = &mut part.mesh;
            let mut open: Vec<usize> = (0..mesh.faces())
                .filter(|&f| change.origin.faces[f].is_none())
                .collect();
            if !open.is_empty() {
                let mut beside: HashMap<(u32, u32), Vec<usize>> = HashMap::new();
                for f in 0..mesh.faces() {
                    for (a, b) in steps(mesh.face(f), true) {
                        beside.entry((a.min(b), a.max(b))).or_default().push(f);
                    }
                }
                // Row by row from the rim of what is made anew.
                loop {
                    let empty: HashSet<usize> = open.iter().copied().collect();
                    let found: Vec<(usize, usize)> = open
                        .iter()
                        .filter_map(|&f| {
                            let around: Vec<usize> = steps(mesh.face(f), true)
                                .into_iter()
                                .flat_map(|(a, b)| &beside[&(a.min(b), a.max(b))])
                                .copied()
                                .filter(|g| *g != f && !empty.contains(g))
                                .collect();
                            let same = |g: usize| {
                                let slot = mesh.slot[g];
                                around.iter().filter(|&&o| mesh.slot[o] == slot).count()
                            };
                            let from = around.iter().copied().rev().max_by_key(|&g| same(g))?;
                            Some((f, from))
                        })
                        .collect();
                    if found.is_empty() {
                        break;
                    }
                    for &(f, from) in &found {
                        mesh.slot[f] = mesh.slot[from];
                        mesh.smooth[f] = mesh.smooth[from];
                    }
                    let filled: HashSet<usize> = found.iter().map(|found| found.0).collect();
                    open.retain(|f| !filled.contains(f));
                }
            }
            for &f in &open {
                mesh.smooth[f] = smooth;
            }

            let name = &part.name;
            said.extend(
                lost.iter()
                    .filter(|lost| lost.what != BARE_FACES)
                    .map(|lost| format!("{name}: {lost}")),
            );
            // With one material or none there is no other for such a face to have had.
            if !open.is_empty() && part.materials.len() > 1 {
                said.push(format!(
                    "{name}: lost: {BARE_FACES} on {} faces",
                    open.len()
                ));
            }
        }
        Ok(said)
    }

    // The order of the new mesh by numbers, read from the model that was reshaped.
    pub(crate) fn order(&self, model: &Model) -> Option<Order> {
        let numbers = |seats: &[Seat], faces: bool| {
            seats
                .iter()
                .map(|seat| {
                    let id = self.ids[seat.part];
                    let mesh = &model.part(id)?.mesh;
                    let ids = if faces { &mesh.face_id } else { &mesh.point_id };
                    Some((id, *ids.get(seat.at)?))
                })
                .collect::<Option<Vec<_>>>()
        };
        Some(Order {
            points: numbers(&self.points, false)?,
            faces: numbers(&self.faces, true)?,
        })
    }
}

// Points of one half carried to the other: where both of a pair moved they meet in the middle.
fn mirrored(
    mirror: &Mirror,
    twins: &[Option<usize>],
    locked: &[bool],
    moved: impl Fn(usize) -> bool,
    co: &[V3],
) -> Vec<V3> {
    let mut out = co.to_vec();
    for v in (0..co.len()).filter(|&v| moved(v)) {
        match twins[v] {
            Some(w) if locked[w] => {}
            Some(w) if moved(w) => out[v] = scale(add(co[v], mirror.flip(co[w])), 0.5),
            Some(w) => out[w] = mirror.flip(co[v]),
            None => {}
        }
    }
    out
}

// Whether a point is no longer where it was.
pub(crate) fn away(from: &[V3], co: &[V3], v: usize) -> bool {
    distance(co[v], from[v]) > SAME
}

pub(crate) fn finite(points: &[V3]) -> Result<(), String> {
    match points
        .iter()
        .position(|point| point.iter().any(|x| !x.is_finite()))
    {
        Some(v) => Err(format!(
            "point {v} has no place: a coordinate of it is not a number"
        )),
        None => Ok(()),
    }
}

// Refuses places of points or faces that are not there.
pub(crate) fn known<'a>(
    thing: &str,
    numbers: impl IntoIterator<Item = &'a usize>,
    count: usize,
) -> Result<(), String> {
    match numbers.into_iter().find(|&&number| number >= count) {
        Some(number) => Err(format!("there is no {thing} at place {number} of {count}")),
        None => Ok(()),
    }
}

// From one order of points to another, to follow a run of edges.
struct Renumbering<'a> {
    points: &'a [Option<usize>],
    mesh: &'a Mesh,
    fresh: Vec<bool>,
}

impl<'a> Renumbering<'a> {
    fn new(points: &'a [Option<usize>], mesh: &'a Mesh) -> Renumbering<'a> {
        let mut fresh = vec![true; mesh.count];
        points.iter().flatten().for_each(|&v| fresh[v] = false);
        Renumbering {
            points,
            mesh,
            fresh,
        }
    }

    // The points strictly between a and b: none along an edge, or else the shortest way over fresh points.
    fn between(&self, a: usize, b: usize) -> Option<Vec<usize>> {
        let mut before = vec![None; self.mesh.count];
        let mut todo = VecDeque::from([a]);
        while let Some(v) = todo.pop_front() {
            for &w in &self.mesh.neighbors[v] {
                if w == b {
                    let mut way: Vec<usize> =
                        std::iter::successors(Some(v), |&v| before[v]).collect();
                    way.pop();
                    way.reverse();
                    return Some(way);
                }
                if self.fresh[w] && before[w].is_none() && w != a {
                    before[w] = Some(v);
                    todo.push_back(w);
                }
            }
        }
        None
    }

    // A run of points along edges, or None where it no longer holds together.
    fn run(&self, old: &[usize]) -> Option<Vec<usize>> {
        let mut seen = HashSet::new();
        let kept: Vec<usize> = old
            .iter()
            .filter_map(|&v| *self.points.get(v)?)
            .filter(|&v| seen.insert(v))
            .collect();
        if kept.len() < 2 {
            return None;
        }
        let mut out = Vec::new();
        for (a, b) in steps(&kept, false) {
            out.push(a);
            out.extend(self.between(a, b)?);
        }
        out.extend(kept.last());
        Some(out)
    }
}

impl Working {
    // region: moving points

    // --------------------------------------------------------------------------------
    /// Carry the moves of points to the other half of a mirrored mesh. A
    /// locked twin stays where it is.
    // --------------------------------------------------------------------------------
    pub fn mirrored(&self, co: Vec<V3>) -> Vec<V3> {
        match &self.mirror {
            Some(mirror) => mirrored(
                mirror,
                &self.twins,
                &self.locked,
                |v| away(&self.co, &co, v),
                &co,
            ),
            None => co,
        }
    }

    // The same, but points that are already where they belong keep their place to the last digit.
    pub(crate) fn evened(
        &self,
        twins: &[Option<usize>],
        locked: &[bool],
        moved: impl Fn(usize) -> bool,
        co: &[V3],
    ) -> Vec<V3> {
        let Some(mirror) = &self.mirror else {
            return co.to_vec();
        };
        let even = mirrored(mirror, twins, locked, moved, co);
        co.iter()
            .zip(even)
            .map(
                |(&at, even)| {
                    if distance(at, even) > SAME { even } else { at }
                },
            )
            .collect()
    }

    fn refuse_locked(&self, touched: impl Fn(usize) -> bool) -> Result<(), String> {
        let points: Vec<usize> = (0..self.co.len())
            .filter(|&v| self.locked[v] && touched(v))
            .collect();
        if points.is_empty() {
            return Ok(());
        }
        let names = self.locks_on(|v| self.locked[v] && touched(v)).join(", ");
        let shown = self.names(&points[..points.len().min(8)]).join(", ");
        Err(format!(
            "nothing was changed: it would change {} points locked by {names}, such as {shown}; \
             modelique mesh unlock opens them",
            points.len()
        ))
    }

    // ----------------------------------------------------------------------
    /// The points as they will be, moved ones on both halves and locked
    /// ones exactly where they were; an error when a locked one was moved.
    // ----------------------------------------------------------------------
    pub fn moved(&self, co: Vec<V3>) -> Result<Vec<V3>, String> {
        if co.len() != self.co.len() {
            return Err(format!(
                "the mesh has {} points, but {} were given",
                self.co.len(),
                co.len()
            ));
        }
        finite(&co)?;
        self.refuse_locked(|v| away(&self.co, &co, v))?;
        let mut co = self.evened(&self.twins, &self.locked, |v| away(&self.co, &co, v), &co);
        (0..co.len())
            .filter(|&v| self.locked[v])
            .for_each(|v| co[v] = self.co[v]);
        Ok(co)
    }

    // A place in the coordinates of its part, going from where a point of it is, so that what did not move along an
    // axis keeps its bits there.
    fn near(&self, seat: Seat, was: V3, local: V3, now: V3) -> V3 {
        if was.map(f64::to_bits) == now.map(f64::to_bits) {
            return local;
        }
        let way = self.parts[seat.part].local_way(sub(now, was));
        add(local, way)
    }

    // ------------------------------------------------------------
    /// Where a point is in the coordinates of its part.
    // ------------------------------------------------------------
    fn stored(&self, v: usize) -> V3 {
        let seat = self.seats[v];
        let id = self.parts[seat.part].id;
        let part = self.data.model.part(id).expect("a chosen part is there");
        part.mesh.co[seat.at]
    }

    // --------------------------------------------------------------------------------
    /// Places for all points as places in the coordinates of their parts, one
    /// list for each chosen part, in the order of its points. A point that is
    /// where it was keeps its bits.
    // --------------------------------------------------------------------------------
    pub fn local(&self, co: &[V3]) -> Vec<Vec<V3>> {
        let mut out: Vec<Vec<V3>> = self
            .parts
            .iter()
            .map(|chosen| {
                let part = self.data.model.part(chosen.id);
                part.map(|part| part.mesh.co.clone()).unwrap_or_default()
            })
            .collect();
        for (v, &now) in co.iter().enumerate() {
            let seat = self.seats[v];
            out[seat.part][seat.at] = self.near(seat, self.co[v], out[seat.part][seat.at], now);
        }
        out
    }

    // ----------------------------------------------------------------------
    /// Write the points that moved into their parts of a model, which is the
    /// one this was read from. Locks and mirror pairs are not looked at; see
    /// `moved`. Returns how many moved.
    // ----------------------------------------------------------------------
    pub fn write(&self, model: &mut Model, co: &[V3]) -> Result<usize, String> {
        if co.len() != self.co.len() {
            return Err(format!(
                "the mesh has {} points, but {} were given",
                self.co.len(),
                co.len()
            ));
        }
        finite(co)?;
        let mut count = 0;
        for (v, &now) in co.iter().enumerate() {
            if self.co[v].map(f64::to_bits) == now.map(f64::to_bits) {
                continue;
            }
            let seat = self.seats[v];
            let part = model.part_mut(self.parts[seat.part].id);
            let point = &mut part.ok_or("a part is gone")?.mesh.co[seat.at];
            *point = self.near(seat, self.co[v], *point, now);
            count += 1;
        }
        Ok(count)
    }

    // endregion: moving points

    // region: other faces

    // Refuses to touch what is locked: its points keep their place, and the edges and faces between them stay. Where
    // there was no face between them, one may be made.
    fn keeps_locked(
        &self,
        faces: &[Vec<usize>],
        points_from: &[Option<usize>],
        to: &Renumbering,
        co: &[V3],
    ) -> Result<(), String> {
        let moved = |v: usize| to.points[v].is_none_or(|w| distance(co[w], self.co[v]) > SAME);
        let mut touched: Vec<bool> = (0..self.co.len())
            .map(|v| self.locked[v] && moved(v))
            .collect();
        let edges = self.mesh.edges.iter();
        for &(a, b) in edges.filter(|&&(a, b)| self.locked[a] && self.locked[b]) {
            let stays = |(a, b): Edge| !to.mesh.faces_at(a, b).is_empty();
            if !to.points[a].zip(to.points[b]).is_some_and(stays) {
                (touched[a], touched[b]) = (true, true);
            }
        }
        // Faces with all corners locked, by the places from before.
        let locked = |face: &Vec<usize>| face.iter().all(|&v| self.locked[v]);
        let before = self.faces.iter().filter(|face| locked(face));
        let before: HashSet<Vec<usize>> = before.map(|face| turned(face)).collect();
        let now = faces.iter().filter_map(|face| {
            face.iter()
                .map(|&w| points_from[w])
                .collect::<Option<Vec<usize>>>()
        });
        let now: HashSet<Vec<usize>> = now.filter(locked).map(|face| turned(&face)).collect();
        before
            .difference(&now)
            .flatten()
            .for_each(|&v| touched[v] = true);
        self.refuse_locked(|v| touched[v])
    }

    // Refuses faces that are not joined as those of a surface are, except where they already were not.
    fn keeps_joined(&self, faces: &[Vec<usize>], to: &Renumbering) -> Result<(), String> {
        let (old, new) = (Joints::new(&self.faces), Joints::new(faces));
        let runs = |edges: &[Edge]| -> HashSet<Edge> {
            let runs = edges.iter().filter_map(|&(a, b)| to.run(&[a, b]));
            runs.flat_map(|run| steps(&run, false))
                .map(|(a, b)| key(a, b))
                .collect()
        };
        let (crowded, against) = (runs(&old.crowded), runs(&old.against));
        if let Some(edge) = new.crowded.iter().find(|edge| !crowded.contains(edge)) {
            return Err(format!(
                "nothing was changed: the edge {edge:?} would have more than two faces"
            ));
        }
        let opposite = |edge: &&Edge| !crowded.contains(edge) && !against.contains(edge);
        if let Some(edge) = new.against.iter().find(opposite) {
            return Err(format!(
                "nothing was changed: the two faces at the edge {edge:?} would look opposite ways"
            ));
        }
        let loose = |mesh: &Mesh, v: usize| mesh.faces_of[v].is_empty();
        let old = (0..self.co.len()).filter(|&v| loose(&self.mesh, v));
        let old: HashSet<usize> = old.filter_map(|v| to.points[v]).collect();
        match (0..to.mesh.count).find(|w| loose(to.mesh, *w) && !old.contains(w)) {
            Some(point) => Err(format!(
                "nothing was changed: the point at place {point} would have no face"
            )),
            None => Ok(()),
        }
    }

    // Refuses faces that no longer are the same on both halves of a mirrored mesh. Faces cannot be carried over as
    // moves of points are: only the caller knows which of them belong to one change. Where the halves differed before,
    // they may go on to differ.
    fn keeps_even(
        &self,
        faces: &[Vec<usize>],
        from: &[Option<usize>],
        twins: &[Option<usize>],
    ) -> Result<(), String> {
        if self.mirror.is_none() {
            return Ok(());
        }
        let (before, after) = (paired(&self.faces, &self.twins), paired(faces, twins));
        let lost: Vec<usize> = (0..faces.len())
            .filter(|&f| from[f].is_some_and(|f| before[f]) && !after[f])
            .collect();
        let Some(face) = lost.first().map(|&f| &faces[f]) else {
            return Ok(());
        };
        Err(format!(
            "nothing was changed: {} faces, such as the one at places {face:?}, would have no twin on the other half; \
             change both halves alike",
            lost.len()
        ))
    }

    // Pairs that stay whole stay pairs, and those that the caller made come to them.
    fn new_twins(
        &self,
        from: &[Option<usize>],
        to: &[Option<usize>],
        pairs: &[(usize, usize)],
    ) -> Result<Vec<Option<usize>>, String> {
        if self.mirror.is_none() {
            return Ok(vec![None; from.len()]);
        }
        let kept = |v: usize| to[self.twins[v]?];
        let mut twins: Vec<Option<usize>> = from.iter().map(|from| from.and_then(kept)).collect();
        // Both of a pair have to see each other.
        let seen = twins.clone();
        twins
            .iter_mut()
            .enumerate()
            .for_each(|(v, twin)| *twin = twin.filter(|&w| seen[w] == Some(v)));
        for &(a, b) in pairs {
            if from[a].is_some() || from[b].is_some() || twins[a].is_some() || twins[b].is_some() {
                return Err(format!(
                    "nothing was changed: {a} and {b} cannot be a new pair; one is not new"
                ));
            }
            (twins[a], twins[b]) = (Some(b), Some(a));
        }
        Ok(twins)
    }

    // Which chosen part each new point is in: that of the point it was, or else of the faces it is on.
    fn homes(
        &self,
        faces: &[Vec<usize>],
        points_from: &[Option<usize>],
        points_to: &[Option<usize>],
    ) -> Result<Vec<usize>, String> {
        const JOINS: &str =
            "nothing was changed: a face or point would join two parts; join the parts first";
        let mut home: Vec<Option<usize>> = points_from
            .iter()
            .map(|from| from.map(|v| self.seats[v].part))
            .collect();
        for (v, to) in points_to.iter().enumerate() {
            if to.is_some_and(|w| home[w] != Some(self.seats[v].part)) {
                return Err(JOINS.into());
            }
        }
        loop {
            let mut found = false;
            for face in faces {
                let Some(part) = face.iter().find_map(|&w| home[w]) else {
                    continue;
                };
                for &w in face {
                    match home[w] {
                        None => (home[w], found) = (Some(part), true),
                        Some(other) if other != part => return Err(JOINS.into()),
                        Some(_) => {}
                    }
                }
            }
            if !found {
                break;
            }
        }
        let only = (self.parts.len() == 1).then_some(0);
        home.into_iter()
            .map(|part| {
                part.or(only).ok_or_else(|| {
                    "nothing was changed: faces joined to none of the parts cannot be put into one; choose one part \
                     with --part"
                        .into()
                })
            })
            .collect()
    }

    // --------------------------------------------------------------------------------
    /// Put other faces in the place of all: check them and work out the
    /// change of each part.
    // --------------------------------------------------------------------------------
    pub fn rebuild(&self, new: Rebuilt) -> Result<Built, String> {
        let Rebuilt {
            co,
            shape,
            faces,
            faces_from,
            points_to,
            pairs,
            from_points,
        } = new;
        let count = co.len();
        if [shape.len(), points_to.len(), faces_from.len()] != [count, self.co.len(), faces.len()]
            || ![0, count].contains(&from_points.len())
        {
            return Err("the numbers of the new points and faces do not fit together".into());
        }
        let used = points_to.iter().flatten().chain(faces.iter().flatten());
        known("point", used, count)?;
        known("point", pairs.iter().flat_map(|(a, b)| [a, b]), count)?;
        known("face", faces_from.iter().flatten(), self.faces.len())?;
        finite(&co)?;
        finite(&shape)?;
        let shares = from_points.iter().flatten();
        for &(v, share) in shares {
            if v as usize >= self.co.len() || !(share > 0.0 && share.is_finite()) {
                return Err("a new point came from a point that is not there".into());
            }
        }
        let bent = |face: &&Vec<usize>| {
            face.len() < 3 || face.iter().collect::<HashSet<_>>().len() < face.len()
        };
        if let Some(face) = faces.iter().find(bent) {
            return Err(format!("nothing was changed: {face:?} would not be a face"));
        }

        let mesh = Mesh::new(faces.clone(), count);
        let to = Renumbering::new(&points_to, &mesh);
        let mut points_from: Vec<Option<usize>> = vec![None; count];
        for (v, to) in points_to.iter().enumerate().rev() {
            // Of points that became one, a locked one gives it its place.
            if let Some(w) = *to
                && !points_from[w].is_some_and(|other| self.locked[other] && !self.locked[v])
            {
                points_from[w] = Some(v);
            }
        }
        self.keeps_locked(&faces, &points_from, &to, &co)?;
        self.keeps_joined(&faces, &to)?;
        let twins = self.new_twins(&points_from, &points_to, &pairs)?;
        self.keeps_even(&faces, &faces_from, &twins)?;
        let home = self.homes(&faces, &points_from, &points_to)?;

        // Points made anew count as moved, wherever they are.
        let moved = |old: &[V3], new: &[V3], w: usize| {
            points_from[w].is_none_or(|v| distance(new[w], old[v]) > SAME)
        };
        let locked: Vec<bool> = points_from
            .iter()
            .map(|from| from.is_some_and(|v| self.locked[v]))
            .collect();
        let mut co = self.evened(&twins, &locked, |w| moved(&self.co, &co, w), &co);
        let free = vec![false; count];
        let shape = self.evened(&twins, &free, |w| moved(&self.shape, &shape, w), &shape);
        for (w, from) in points_from.iter().enumerate().filter(|&(w, _)| locked[w]) {
            co[w] = from.map_or(co[w], |v| self.co[v]);
        }

        let mut merged: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for (v, to) in points_to.iter().enumerate() {
            if let Some(w) = *to
                && points_from[w] != Some(v)
            {
                merged.entry(w).or_default().push(v);
            }
        }

        let mut point_seats = vec![Seat { part: 0, at: 0 }; count];
        let mut face_seats = vec![Seat { part: 0, at: 0 }; faces.len()];
        let (mut changes, mut shapes) = (Vec::new(), Vec::new());
        for (p, chosen) in self.parts.iter().enumerate() {
            let part = self.data.model.part(chosen.id).ok_or("a part is gone")?;
            let old = &part.mesh;
            let points: Vec<usize> = (0..count).filter(|&w| home[w] == p).collect();
            for (at, &w) in points.iter().enumerate() {
                point_seats[w] = Seat { part: p, at };
            }
            let own: Vec<usize> = (0..faces.len())
                .filter(|&f| home[faces[f][0]] == p)
                .collect();
            for (at, &f) in own.iter().enumerate() {
                face_seats[f] = Seat { part: p, at };
            }
            let local = |v: usize| self.seats[v].at as u32;
            let came = |w: usize| -> Vec<(usize, f64)> {
                match points_from[w] {
                    Some(v) => vec![(v, 1.0)],
                    None => from_points.get(w).map_or_else(Vec::new, |shares| {
                        let shares = shares.iter().map(|&(v, share)| (v as usize, share));
                        shares.filter(|&(v, _)| self.seats[v].part == p).collect()
                    }),
                }
            };

            let at = |w: usize| match points_from[w] {
                Some(v) => self.near(self.seats[v], self.co[v], self.stored(v), co[w]),
                None => chosen.local(co[w]),
            };
            let mut change = Change {
                co: points.iter().map(|&w| at(w)).collect(),
                faces: Vec::with_capacity(own.len()),
                keeps_points: points.iter().map(|&w| points_from[w].map(local)).collect(),
                keeps_faces: Vec::with_capacity(own.len()),
                origin: Origin::default(),
            };
            change.origin.points = points
                .iter()
                .map(|&w| {
                    let mut shares: Shares = came(w)
                        .into_iter()
                        .map(|(v, share)| (local(v), share))
                        .collect();
                    let into = merged.get(&w).into_iter().flatten();
                    shares.extend(into.map(|&v| (local(v), MERGED)));
                    shares
                })
                .collect();

            // Of the faces made of one, the one with the same points keeps its number, or else the first.
            let same = |f: usize, g: usize| {
                let now: Option<Vec<usize>> = faces[f].iter().map(|&w| points_from[w]).collect();
                now.is_some_and(|now| turned(&now) == turned(&self.faces[g]))
            };
            let from = |f: usize| faces_from[f].filter(|&g| self.face_seats[g].part == p);
            let mut keeper: HashMap<usize, usize> = HashMap::new();
            for &f in &own {
                if let Some(g) = from(f) {
                    let kept = keeper.entry(g).or_insert(f);
                    if *kept != f && same(f, g) && !same(*kept, g) {
                        *kept = f;
                    }
                }
            }

            // The corner of an old face at a point, in the stored order of that face.
            let corner = |g: usize, v: usize| -> Option<u32> {
                let face = self.face_seats[g].at;
                let found = old.face(face).iter().position(|&point| point == local(v))?;
                Some((old.span(face).start + found) as u32)
            };
            for &f in &own {
                let mut face = faces[f].clone();
                if chosen.flipped {
                    face.reverse();
                }
                change
                    .faces
                    .push(face.iter().map(|&w| point_seats[w].at as u32).collect());
                let g = from(f);
                change.keeps_faces.push(
                    g.filter(|g| keeper[g] == f)
                        .map(|g| self.face_seats[g].at as u32),
                );
                change
                    .origin
                    .faces
                    .push(g.map(|g| self.face_seats[g].at as u32));

                // Which old face the corners are taken from. A face made where there was none has UVs only when all
                // its points were there, taken from the face that has the most of them.
                let base = g.or_else(|| {
                    let all: Vec<Vec<(usize, f64)>> = face.iter().map(|&w| came(w)).collect();
                    if all.iter().any(Vec::is_empty) {
                        return None;
                    }
                    let mut seen: BTreeMap<usize, usize> = BTreeMap::new();
                    for &(v, _) in all.iter().flatten() {
                        for &h in &self.mesh.faces_of[v] {
                            *seen.entry(h).or_default() += 1;
                        }
                    }
                    let most = seen.iter().rev().max_by_key(|found| found.1);
                    most.map(|found| *found.0)
                });
                for &w in &face {
                    let shares = base.map(|base| {
                        let shares = came(w).into_iter().filter_map(|(v, share)| {
                            let found = corner(base, v).or_else(|| {
                                let other = *self.mesh.faces_of[v].first()?;
                                corner(other, v)
                            });
                            Some((found?, share))
                        });
                        shares.collect::<Shares>()
                    });
                    change.origin.corners.push(shares.unwrap_or_default());
                }
            }

            let still = change.co.len() == old.co.len()
                && change.faces.len() == old.faces()
                && change
                    .keeps_points
                    .iter()
                    .copied()
                    .eq((0..).take(old.co.len()).map(Some))
                && change
                    .co
                    .iter()
                    .zip(&old.co)
                    .all(|(a, b)| a.map(f64::to_bits) == b.map(f64::to_bits))
                && (0..old.faces()).all(|f| change.faces[f] == old.face(f));
            let own_shape = points
                .iter()
                .map(|&w| match shape[w] == co[w] {
                    true => at(w),
                    false => chosen.local(shape[w]),
                })
                .collect();
            shapes.push((chosen.id, own_shape));
            if !still {
                changes.push((chosen.id, change));
            }
        }
        shapes.retain(|(id, _)| changes.iter().any(|change| change.0 == *id));

        Ok(Built {
            changes,
            points_to,
            shapes,
            ids: self.parts.iter().map(|chosen| chosen.id).collect(),
            points: point_seats,
            faces: face_seats,
        })
    }

    // endregion: other faces
}
