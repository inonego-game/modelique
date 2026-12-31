/* BLOCK_HEADER_BEGIN =======================================================================
File    : faces.rs
Updated : 2026-12-31

# Description
Faces that are no longer proper: pressed flat at a corner, folded, turned over, running through each
other, or not joined to their neighbours as faces of a surface are.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use crate::boxes::{Boxes, span};
use crate::mesh::{Edge, Joined, Mesh, face_area, key, steps};
use crate::vec3::*;
use modelique_core::threads::shared;

// ----------------------------------------------------------------------
/// What the two kinds of edges that run through faces are called.
// ----------------------------------------------------------------------
pub const CROSSED: &str = "edges through their own piece";

// ------------------------------------------------------------
/// What edges that run through another piece are called.
// ------------------------------------------------------------
pub const LAPPED: &str = "edges through another piece";

// ============================================================
/// The faces that lost their form where points moved.
// ============================================================
pub struct Faults {
    // ------------------------------------------------------------
    /// Corners pressed flat, the widest first.
    // ------------------------------------------------------------
    pub flat: Vec<Corner>,

    // ------------------------------------------------------------
    /// Quads folded over a diagonal, the furthest first.
    // ------------------------------------------------------------
    pub folded: Vec<Fold>,

    // ------------------------------------------------------------
    /// The corners of each face turned over.
    // ------------------------------------------------------------
    pub over: Vec<Vec<usize>>,

    // --------------------------------------------------------------------------------
    /// Edges that run through a face of the piece of the mesh that they belong
    /// to.
    // --------------------------------------------------------------------------------
    pub crossed: Vec<Edge>,

    // --------------------------------------------------------------------------------
    /// Edges that run through a face of another piece. Often that is meant:
    /// parts that were put into one another.
    // --------------------------------------------------------------------------------
    pub lapped: Vec<Edge>,
}

impl Faults {
    // ------------------------------------------------------------
    /// Those of faces that have a point among `these`.
    // ------------------------------------------------------------
    pub fn new(mesh: &Mesh, co: &[V3], these: &[bool]) -> Faults {
        let mut flat = flat(mesh, co, these);
        flat.sort_by(|a, b| b.angle.total_cmp(&a.angle));
        let mut folded = folded(mesh, co, these);
        folded.sort_by(|a, b| b.degrees().total_cmp(&a.degrees()));
        let over = Among::all(mesh, these)
            .into_iter()
            .filter(|among| among.away(mesh, co) > OVER);
        let over = over.map(|among| mesh.faces[among.face].clone()).collect();
        let through = Parts::new(mesh, these).crossed(co);
        let of = |own: bool| {
            through
                .iter()
                .filter(|(_, which)| which[own as usize])
                .map(|(edge, _)| *edge)
                .collect()
        };
        Faults {
            flat,
            folded,
            over,
            crossed: of(true),
            lapped: of(false),
        }
    }

    // --------------------------------------------------------------------------------
    /// What there is more of than before, with some of those that are new.
    /// `now` tells the place that a point of before has now, if it is still
    /// there, and `name` what a point of now is called.
    // --------------------------------------------------------------------------------
    pub fn risen(
        &self,
        before: &Faults,
        now: impl Fn(usize) -> Option<usize>,
        name: impl Fn(usize) -> String,
    ) -> Vec<Worse> {
        const SHOWN: usize = 6;
        let same = |points: &[usize]| {
            let mut points: Option<Vec<usize>> = points.iter().map(|&v| now(v)).collect();
            points.iter_mut().for_each(|points| points.sort_unstable());
            points
        };
        let sorted = |points: &[usize]| {
            let mut points = points.to_vec();
            points.sort_unstable();
            points
        };
        let known = |these: Vec<Vec<usize>>| -> HashSet<Vec<usize>> {
            these.iter().filter_map(|v| same(v)).collect()
        };
        let old = known(before.flat.iter().map(|corner| vec![corner.at]).collect());
        let corners = self
            .flat
            .iter()
            .map(|corner| corner.at)
            .filter(|&v| !old.contains(&vec![v]));
        let corners: Vec<String> = corners.take(SHOWN).map(&name).collect();
        let old = known(
            before
                .folded
                .iter()
                .map(|fold| fold.quad.to_vec())
                .collect(),
        );
        let named = |points: &[usize]| {
            let names: Vec<String> = points.iter().map(|&v| name(v)).collect();
            names.join("-")
        };
        let folded = self
            .folded
            .iter()
            .map(|fold| fold.quad)
            .filter(|quad| !old.contains(&sorted(quad)));
        let folded: Vec<String> = folded.take(SHOWN).map(|quad| named(&quad)).collect();
        let old = known(before.over.clone());
        let over: Vec<String> = self
            .over
            .iter()
            .filter(|face| !old.contains(&sorted(face)))
            .take(SHOWN)
            .map(|face| named(face))
            .collect();
        let edges = |old: &[Edge], new: &[Edge]| {
            let old = known(old.iter().map(|&(a, b)| vec![a, b]).collect());
            let fresh = new
                .iter()
                .filter(|&&(a, b)| !old.contains(&sorted(&[a, b])));
            let fresh: Vec<String> = fresh.take(SHOWN).map(|&(a, b)| named(&[a, b])).collect();
            format!("new [{}]", fresh.join(", "))
        };
        let crossed = edges(&before.crossed, &self.crossed);
        let lapped = edges(&before.lapped, &self.lapped);
        let kinds = [
            (
                "faces pressed flat",
                before.flat.len(),
                self.flat.len(),
                format!("new at points [{}]", corners.join(", ")),
            ),
            (
                "faces folded",
                before.folded.len(),
                self.folded.len(),
                format!("new [{}]", folded.join(", ")),
            ),
            (
                "faces turned over",
                before.over.len(),
                self.over.len(),
                format!("new [{}]", over.join(", ")),
            ),
            (CROSSED, before.crossed.len(), self.crossed.len(), crossed),
            (LAPPED, before.lapped.len(), self.lapped.len(), lapped),
        ];
        kinds
            .into_iter()
            .filter_map(|(what, before, now, places)| Worse::than(what, before, now, places))
            .collect()
    }
}

// ============================================================
/// A kind of fault that there is more of than before.
// ============================================================
pub struct Worse {
    // ------------------------------------------------------------
    /// What kind of fault.
    // ------------------------------------------------------------
    pub what: &'static str,

    // ------------------------------------------------------------
    /// How many there were.
    // ------------------------------------------------------------
    pub before: usize,

    // ------------------------------------------------------------
    /// How many there are.
    // ------------------------------------------------------------
    pub now: usize,

    // ------------------------------------------------------------
    /// Where to look, or nothing.
    // ------------------------------------------------------------
    pub places: String,
}

impl Worse {
    // ------------------------------------------------------------
    /// The note for a kind, if there is more of it now.
    // ------------------------------------------------------------
    pub fn than(what: &'static str, before: usize, now: usize, places: String) -> Option<Worse> {
        (now > before).then_some(Worse {
            what,
            before,
            now,
            places,
        })
    }
}

impl std::fmt::Display for Worse {
    fn fmt(&self, to: &mut std::fmt::Formatter) -> std::fmt::Result {
        let Worse {
            what,
            before,
            now,
            places,
        } = self;
        let gap = if places.is_empty() { "" } else { ", " };
        write!(to, "worse: {what}: {before} -> {now}{gap}{places}")
    }
}

// ================================================================================
/// How faces are joined at their edges. In a sound surface no edge is `crowded`
/// or `against`.
// ================================================================================
#[derive(Default)]
pub struct Joints {
    // ------------------------------------------------------------
    /// Edges of only one face.
    // ------------------------------------------------------------
    pub open: Vec<Edge>,

    // ------------------------------------------------------------
    /// Edges of more than two faces.
    // ------------------------------------------------------------
    pub crowded: Vec<Edge>,

    // ------------------------------------------------------------
    /// Edges whose two faces are wound against each other.
    // ------------------------------------------------------------
    pub against: Vec<Edge>,
}

impl Joints {
    // ------------------------------------------------------------
    /// Of these.
    // ------------------------------------------------------------
    pub fn new(faces: &[Vec<usize>]) -> Joints {
        let count = faces.iter().flatten().max().map_or(0, |&v| v + 1);
        let mut out = Joints::default();
        for (edge, sides) in Joined::new(faces, count).edges() {
            match sides.faces.len() {
                1 => out.open.push(edge),
                2 if sides.against() => out.against.push(edge),
                2 => {}
                _ => out.crowded.push(edge),
            }
        }
        out
    }
}

// --------------------------------------------------------------------------------
/// The same face, beginning at its lowest corner, so that equal faces are equal
/// lists.
// --------------------------------------------------------------------------------
pub fn turned(face: &[usize]) -> Vec<usize> {
    let mut out = face.to_vec();
    let low = (0..face.len()).min_by_key(|&i| face[i]).unwrap_or(0);
    out.rotate_left(low);
    out
}

// --------------------------------------------------------------------------------
/// For each face whether the other half has the same one: the twins of its
/// corners, in turn, are those of a face.
// --------------------------------------------------------------------------------
pub fn paired(faces: &[Vec<usize>], twins: &[Option<usize>]) -> Vec<bool> {
    // Which way a face looks is not asked here.
    let either = |mut face: Vec<usize>| {
        let one = turned(&face);
        face.reverse();
        one.min(turned(&face))
    };
    let all: HashSet<Vec<usize>> = faces.iter().cloned().map(either).collect();
    let other = |face: &Vec<usize>| {
        face.iter()
            .map(|&v| twins[v])
            .collect::<Option<Vec<usize>>>()
    };
    faces
        .iter()
        .map(|face| other(face).is_some_and(|face| all.contains(&either(face))))
        .collect()
}

// --------------------------------------------------------------------------------
/// For each face the one on the other half with the twins of its corners.
// --------------------------------------------------------------------------------
pub fn images(faces: &[Vec<usize>], twins: &[Option<usize>]) -> Vec<Option<usize>> {
    let sorted = |mut face: Vec<usize>| {
        face.sort_unstable();
        face
    };
    let all: HashMap<Vec<usize>, usize> = faces
        .iter()
        .enumerate()
        .map(|(f, face)| (sorted(face.clone()), f))
        .collect();
    let other = |face: &Vec<usize>| {
        face.iter()
            .map(|&v| twins[v])
            .collect::<Option<Vec<usize>>>()
    };
    faces
        .iter()
        .map(|face| all.get(&sorted(other(face)?)).copied())
        .collect()
}

// ----------------------------------------------------------------------
/// Degrees: from here on a corner of a face counts as pressed flat.
// ----------------------------------------------------------------------
pub const FLAT: f64 = 150.0;
/// The part of the longest side of a face that is as good as nothing.
const NONE: f64 = 1e-9;

// ================================================================================
/// A corner pressed flat, with the corners before and after it and the one
/// across.
// ================================================================================
#[derive(Clone, Copy)]
pub struct Corner {
    // ------------------------------------------------------------
    /// Where a point goes.
    // ------------------------------------------------------------
    pub at: usize,

    // ------------------------------------------------------------
    /// How many there were.
    // ------------------------------------------------------------
    pub before: usize,

    // ------------------------------------------------------------
    /// The corner after it.
    // ------------------------------------------------------------
    pub after: usize,

    // ------------------------------------------------------------
    /// The corner across.
    // ------------------------------------------------------------
    pub across: usize,

    // ------------------------------------------------------------
    /// Between the sides there, in degrees.
    // ------------------------------------------------------------
    pub angle: f64,
}

/// Between the sides at corner i of a face, in degrees; over 180 where the face is dented. In a face that is only bent
/// a corner looks away from the whole too, so a dent is one that looks clearly the other way.
fn angle(co: &[V3], face: &[usize], i: usize, normal: V3) -> f64 {
    let n = face.len();
    let at = co[face[i]];
    let (ahead, back) = (
        sub(co[face[(i + 1) % n]], at),
        sub(co[face[(i + n - 1) % n]], at),
    );
    let turned = cross(ahead, back);
    let own = norm(turned).atan2(dot(ahead, back)).to_degrees();
    if dot(normal, turned) < -0.5 * norm(turned) {
        360.0 - own
    } else {
        own
    }
}

// ------------------------------------------------------------
/// The quads with a point among `these` that are folded.
// ------------------------------------------------------------
pub fn folded(mesh: &Mesh, co: &[V3], these: &[bool]) -> Vec<Fold> {
    quads(mesh, these)
        .map(|(_, quad)| Fold::of(co, quad))
        .filter(|fold| fold.degrees() > BENT)
        .collect()
}

// --------------------------------------------------------------------------------
/// The widest corner of every quad that has a point among `these` and a corner
/// pressed flat. One without an area, or with a side of no length, is as flat
/// as can be.
// --------------------------------------------------------------------------------
pub fn flat(mesh: &Mesh, co: &[V3], these: &[bool]) -> Vec<Corner> {
    let widest = |face: &Vec<usize>| {
        let &[a, b, c, d] = face.as_slice() else {
            return None;
        };
        let whole = cross(sub(co[c], co[a]), sub(co[d], co[b]));
        let sides = [(a, b), (b, c), (c, d), (d, a)].map(|(a, b)| distance(co[a], co[b]));
        let (short, long) = sides.iter().fold((f64::MAX, 0.0f64), |(low, high), &x| {
            (low.min(x), high.max(x))
        });
        let closed = short <= NONE * long || norm(whole) <= NONE * long * long;
        let normal = unit(whole);
        let angles = [0, 1, 2, 3].map(|i| angle(co, face, i, normal));
        let i = (0..4).max_by(|&i, &j| angles[i].total_cmp(&angles[j]))?;
        let point = |k: usize| face[(i + k) % 4];
        let angle = if closed { 180.0 } else { angles[i] };
        Some(Corner {
            at: point(0),
            after: point(1),
            across: point(2),
            before: point(3),
            angle,
        })
    };
    let near = mesh
        .faces
        .iter()
        .filter(|face| face.iter().any(|&v| these[v]));
    near.filter_map(widest)
        .filter(|corner| corner.angle > FLAT)
        .collect()
}

// ----------------------------------------------------------------------
/// Every quad that has a point among `these`, with its number.
// ----------------------------------------------------------------------
pub fn quads(mesh: &Mesh, these: &[bool]) -> impl Iterator<Item = (usize, [usize; 4])> {
    let quads = mesh
        .faces
        .iter()
        .enumerate()
        .filter_map(|(f, face)| Some((f, face.as_slice().try_into().ok()?)));
    quads.filter(|(_, quad): &(usize, [usize; 4])| quad.iter().any(|&v| these[v]))
}

// --------------------------------------------------------------------------------
/// Degrees: a quad folded further than this over a diagonal counts as folded.
// --------------------------------------------------------------------------------
pub const BENT: f64 = 90.0;

// ============================================================
/// A quad as two halves with a diagonal between them.
// ============================================================
#[derive(Clone, Copy)]
pub struct Fold {
    // --------------------------------------------------------------------------------
    /// The corners around the quad; the diagonal goes from the first to the
    /// third.
    // --------------------------------------------------------------------------------
    pub quad: [usize; 4],

    // ------------------------------------------------------------
    /// The diagonal.
    // ------------------------------------------------------------
    pub along: V3,

    // --------------------------------------------------------------------------------
    /// Twice the area of the halves with the second and with the fourth corner,
    /// the way they look.
    // --------------------------------------------------------------------------------
    pub halves: [V3; 2],

    // --------------------------------------------------------------------------------
    /// Between the ways the halves look, in radians; below 0 where they are
    /// folded towards the front.
    // --------------------------------------------------------------------------------
    pub angle: f64,
}

impl Fold {
    // ------------------------------------------------------------
    /// Over the diagonal from the first to the third corner.
    // ------------------------------------------------------------
    pub fn over(co: &[V3], quad: [usize; 4]) -> Fold {
        let [a, b, c, d] = quad.map(|v| co[v]);
        let along = sub(c, a);
        let [one, two] = [cross(sub(b, a), along), cross(along, sub(d, a))];
        Fold {
            quad,
            along,
            halves: [one, two],
            angle: dot(cross(one, two), unit(along)).atan2(dot(one, two)),
        }
    }

    // ------------------------------------------------------------
    /// Over the diagonal that the quad is folded less over.
    // ------------------------------------------------------------
    pub fn of(co: &[V3], [a, b, c, d]: [usize; 4]) -> Fold {
        let [one, two] = [[a, b, c, d], [b, c, d, a]].map(|quad| Fold::over(co, quad));
        if one.angle.abs() <= two.angle.abs() {
            one
        } else {
            two
        }
    }

    // ------------------------------------------------------------
    /// How far it is folded, either way.
    // ------------------------------------------------------------
    pub fn degrees(&self) -> f64 {
        self.angle.abs().to_degrees()
    }
}

// --------------------------------------------------------------------------------
/// Degrees: a face that looks further away than this from where the faces
/// around it look counts as turned over.
// --------------------------------------------------------------------------------
pub const OVER: f64 = 90.0;

// ============================================================
/// A face and those beside it.
// ============================================================
pub struct Among {
    // ------------------------------------------------------------
    /// The face.
    // ------------------------------------------------------------
    pub face: usize,

    // ------------------------------------------------------------
    /// The faces beside it.
    // ------------------------------------------------------------
    pub beside: Vec<usize>,
}

impl Among {
    // --------------------------------------------------------------------------------
    /// Every face that has others beside it and can come to look another way
    /// than they do where `these` points move: it has one of them, or a face
    /// beside it has.
    // --------------------------------------------------------------------------------
    pub fn all(mesh: &Mesh, these: &[bool]) -> Vec<Among> {
        let moves = |face: usize| mesh.faces[face].iter().any(|&v| these[v]);
        let among = |face: usize| {
            let points = &mesh.faces[face];
            let beside = |(a, b): (usize, usize)| match mesh.faces_at(a, b) {
                &[f, g] => Some(if f == face { g } else { f }),
                _ => None,
            };
            let beside: Vec<usize> = steps(points, true).into_iter().filter_map(beside).collect();
            (!beside.is_empty() && (moves(face) || beside.iter().any(|&f| moves(f))))
                .then_some(Among { face, beside })
        };
        (0..mesh.faces.len()).filter_map(among).collect()
    }

    // ------------------------------------------------------------
    /// Where the faces around look, together.
    // ------------------------------------------------------------
    pub fn around(&self, mesh: &Mesh, co: &[V3]) -> V3 {
        self.beside.iter().fold(ZERO, |sum, &f| {
            add(sum, unit(face_area(co, &mesh.faces[f])))
        })
    }

    // ------------------------------------------------------------
    /// Degrees from there to where the face itself looks.
    // ------------------------------------------------------------
    pub fn away(&self, mesh: &Mesh, co: &[V3]) -> f64 {
        let (own, around) = (face_area(co, &mesh.faces[self.face]), self.around(mesh, co));
        norm(cross(own, around))
            .atan2(dot(own, around))
            .to_degrees()
    }
}

// ----------------------------------------------------------------------
/// The triangles of a face; those of a quad with either diagonal.
// ----------------------------------------------------------------------
pub fn halves(face: &[usize]) -> impl Iterator<Item = [usize; 3]> {
    let quad = face.len() == 4;
    let count = if quad {
        4
    } else {
        face.len().saturating_sub(2)
    };
    (0..count).map(move |i| match quad {
        true => [[0, 1, 2], [0, 2, 3], [0, 1, 3], [1, 2, 3]][i].map(|k| face[k]),
        false => [face[0], face[i + 1], face[i + 2]],
    })
}

/// Whether the way from p to q runs through the triangle. Of its sides (ab, bc, ca) only the inner ones, those that
/// lie within the face it is a part of, belong to it: what meets the rim of a face only touches it.
fn pierces(p: V3, q: V3, [a, b, c]: [V3; 3], inner: impl Fn(usize) -> bool) -> bool {
    let (way, one, two) = (sub(q, p), sub(b, a), sub(c, a));
    let side = cross(way, two);
    let whole = dot(one, side);
    if whole.abs() <= 1e-12 * norm(way) * norm(one) * norm(two) {
        return false;
    }
    let from = sub(p, a);
    let u = dot(from, side) / whole;
    let turned = cross(from, one);
    let (v, t) = (dot(way, turned) / whole, dot(two, turned) / whole);
    let within = |far: f64, side: usize| far > 0.0 || (far == 0.0 && inner(side));
    t > 0.0 && t < 1.0 && within(v, 0) && within(1.0 - (u + v), 1) && within(u, 2)
}

// ======================================================================
/// Edges that run through faces: (edge, number of the face).
// ======================================================================
pub type Through = BTreeSet<(Edge, usize)>;

// --------------------------------------------------------------------------------
/// Those of them where a piece of the mesh runs through itself. Pieces that lie
/// in one another were put there.
// --------------------------------------------------------------------------------
pub fn itself(mesh: &Mesh, through: &Through) -> Through {
    through
        .iter()
        .filter(|((a, _), f)| mesh.piece[*a] == mesh.piece[mesh.faces[*f][0]])
        .copied()
        .collect()
}

/// How many times edges may run through faces where each is listed: 1 GB of them, as a tidying keeps some lists at
/// once.
const LISTED: usize = (1 << 30) / (6 * size_of::<(Edge, usize)>());

// ======================================================================
/// The parts of a mesh at some points and right beside them.
// ======================================================================
pub struct Parts<'a> {
    // ------------------------------------------------------------
    /// The mesh they are parts of.
    // ------------------------------------------------------------
    pub mesh: &'a Mesh,

    // ------------------------------------------------------------
    /// The points asked about.
    // ------------------------------------------------------------
    pub these: &'a [bool],

    // ------------------------------------------------------------
    /// The points of each face, wound alike.
    // ------------------------------------------------------------
    pub faces: Vec<usize>,

    // ------------------------------------------------------------
    /// The points of those faces.
    // ------------------------------------------------------------
    pub points: Vec<usize>,

    // ------------------------------------------------------------
    /// Every edge of the faces.
    // ------------------------------------------------------------
    pub edges: Vec<Edge>,
}

impl<'a> Parts<'a> {
    // ------------------------------------------------------------
    /// Of these.
    // ------------------------------------------------------------
    pub fn new(mesh: &'a Mesh, these: &'a [bool]) -> Parts<'a> {
        let near = mesh.spread(these);
        let faces: Vec<usize> = (0..mesh.faces.len())
            .filter(|&f| mesh.faces[f].iter().any(|&v| near[v]))
            .collect();
        let mut points: Vec<usize> = faces
            .iter()
            .flat_map(|&f| mesh.faces[f].iter().copied())
            .collect();
        points.sort_unstable();
        points.dedup();
        let edges = faces
            .iter()
            .flat_map(|&f| steps(&mesh.faces[f], true))
            .map(|(a, b)| key(a, b));
        let mut edges: Vec<Edge> = edges.collect();
        edges.sort_unstable();
        edges.dedup();
        Parts {
            mesh,
            these,
            faces,
            points,
            edges,
        }
    }

    // --------------------------------------------------------------------------------
    /// The points of edges that run through faces, and those right beside them.
    // --------------------------------------------------------------------------------
    pub fn around(&self, through: &Through) -> Vec<bool> {
        let mut points = vec![false; self.mesh.count];
        for &((a, b), f) in through {
            self.mesh.faces[f]
                .iter()
                .chain([&a, &b])
                .for_each(|&v| points[v] = true);
        }
        self.mesh.spread(&points)
    }

    // --------------------------------------------------------------------------------
    /// Every edge that runs through a face, where one of the two has a point
    /// among `these`, and whether one of these faces belongs to another piece
    /// of the mesh and whether one belongs to its own.
    // --------------------------------------------------------------------------------
    pub fn crossed(&self, co: &[V3]) -> Vec<(Edge, [bool; 2])> {
        let Mesh {
            piece,
            faces: corners,
            ..
        } = self.mesh;
        self.crossing(co, |edge, faces, out| {
            let mut which = [false; 2];
            while which != [true; 2]
                && let Some(f) = faces.next()
            {
                which[(piece[corners[f][0]] == piece[edge.0]) as usize] = true;
            }
            out.extend((which != [false; 2]).then_some((edge, which)));
        })
    }

    // --------------------------------------------------------------------------------
    /// The same with every face that each edge runs through; an error where
    /// there is no room to list them.
    // --------------------------------------------------------------------------------
    pub fn through(&self, co: &[V3]) -> Result<Through, String> {
        let count = AtomicUsize::new(0);
        let found = self.crossing(co, |edge, faces, out| {
            let before = out.len();
            out.extend(
                faces
                    .take_while(|_| count.load(Relaxed) <= LISTED)
                    .map(|f| (edge, f)),
            );
            count.fetch_add(out.len() - before, Relaxed);
        });
        if count.into_inner() > LISTED {
            return Err(format!(
                "edges run through faces more than {LISTED} times here; to list them takes more than 1 GB"
            ));
        }
        Ok(found.into_iter().collect())
    }

    /// What `tell` puts out for the edges, each with the faces that it runs through.
    fn crossing<R: Send>(
        &self,
        co: &[V3],
        tell: impl Fn(Edge, &mut dyn Iterator<Item = usize>, &mut Vec<R>) + Sync,
    ) -> Vec<R> {
        let Parts {
            mesh,
            these,
            faces,
            edges,
            ..
        } = self;
        let boxes = Boxes::new(faces.iter().map(|&f| span(&mesh.faces[f], co, 0.0)));
        let of_edge = |&(a, b): &Edge, out: &mut Vec<R>| {
            let runs = |&f: &usize| {
                let face = &mesh.faces[f];
                let ours = these[a] || these[b] || face.iter().any(|&v| these[v]);
                if !ours || (face.contains(&a) && face.contains(&b)) {
                    return false;
                }
                // An edge at one corner of a quad can still run through the half across from it.
                let through = |three: [usize; 3]| {
                    let inner =
                        |k: usize| !mesh.faces_at(three[k], three[(k + 1) % 3]).contains(&f);
                    !three.contains(&a)
                        && !three.contains(&b)
                        && pierces(co[a], co[b], three.map(|v| co[v]), inner)
                };
                halves(face).any(through)
            };
            let near = boxes.beside(span(&[a, b], co, 0.0));
            tell(
                (a, b),
                &mut near.into_iter().map(|i| faces[i]).filter(runs),
                out,
            );
        };
        shared(edges, 300, of_edge)
    }
}
