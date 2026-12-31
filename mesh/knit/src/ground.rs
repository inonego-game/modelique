/* BLOCK_HEADER_BEGIN =======================================================================
File    : ground.rs
Updated : 2026-12-31

# Description
What faces are made on: the source set with `mesh source`, or without one the shape that the mesh
is kept on.

# Notes and constraints
The ground is the source, or else the shape that the mesh is kept on.
========================================================================= BLOCK_HEADER_END */

use std::collections::{HashMap, HashSet};

use modelique_mesh::boxes::span;
use modelique_mesh::length::long;
use modelique_mesh::mesh::{face_area, key};
use modelique_mesh::surface::{BEYOND, Joined, Surface, triangles};
use modelique_mesh::vec3::*;
use modelique_mesh::working::{Body, Mirror, Working};

// --------------------------------------------------------------------------------
/// How often a place is put on the surface and into the middle in turn.
// --------------------------------------------------------------------------------
const TURNS: usize = 12;

// ============================================================
/// The surface that faces are laid on.
// ============================================================
pub struct Ground<'a> {
    co: &'a [V3],
    joined: Joined,

    // ----------------------------------------------------------------------
    /// For each triangle where it looks, as long as twice its area.
    // ----------------------------------------------------------------------
    areas: Vec<V3>,
    surface: Surface,

    // ------------------------------------------------------------
    /// The mirror of the mesh, where it is symmetric.
    // ------------------------------------------------------------
    pub mirror: Option<&'a Mirror>,

    // --------------------------------------------------------------------------------
    /// Which half faces are made on: 1 or -1 along the axis of the mirror. The
    /// other one gets their images.
    // --------------------------------------------------------------------------------
    pub side: f64,

    // ------------------------------------------------------------
    /// How far it reaches from one end to the other.
    // ------------------------------------------------------------
    pub wide: f64,
}

impl<'a> Ground<'a> {
    // ------------------------------------------------------------
    /// The ground for the half that `side` says.
    // ------------------------------------------------------------
    pub fn new(working: &'a Working, side: f64) -> Result<Ground<'a>, String> {
        let body = if working.kept_on().is_some() {
            Body::Source
        } else {
            Body::Mesh
        };
        let co = if body == Body::Source {
            working.points_of(body)?
        } else {
            &working.shape
        };
        let triangles: Vec<[usize; 3]> = match body {
            Body::Source => working.triangles_of(body),
            Body::Mesh => working
                .mesh
                .faces
                .iter()
                .flat_map(|face| triangles(co, face))
                .collect(),
        };
        if triangles.is_empty() {
            return Err("there is neither a source nor a face to go by; give one with modelique mesh source".into());
        }
        let areas: Vec<V3> = triangles
            .iter()
            .map(|&[a, b, c]| cross(sub(co[b], co[a]), sub(co[c], co[a])))
            .collect();
        let (low, high) = span(triangles.as_flattened(), co, 0.0);
        let wide = distance(low, high);
        let size = median(
            &areas
                .iter()
                .map(|&area| norm(area).sqrt())
                .collect::<Vec<_>>(),
        )
        .max(wide * 1e-6);
        let (surface, joined) = std::thread::scope(|scope| {
            let surface = scope.spawn(|| Surface::new(co, triangles.iter().copied(), wide));
            let joined = Joined::new(co, triangles.clone(), size);
            (
                surface.join().expect("building the surface does not fail"),
                joined,
            )
        });
        Ok(Ground {
            co,
            surface,
            joined,
            areas,
            mirror: working.mirror.as_ref(),
            side,
            wide,
        })
    }

    // ------------------------------------------------------------
    /// How large it is.
    // ------------------------------------------------------------
    pub fn area(&self) -> f64 {
        self.areas.iter().map(|&area| norm(area)).sum::<f64>() / 2.0
    }

    // --------------------------------------------------------------------------------
    /// Where the surface looks around a place on one of its triangles, no matter
    /// its folds and grain: together over `reach`, as far as it goes on from
    /// there. The other side of a thin sheet is as near, but has no say.
    // --------------------------------------------------------------------------------
    fn looks(&self, at: V3, triangle: usize, reach: f64) -> V3 {
        let near = |t: usize| {
            let (low, high) = span(&self.joined.triangles[t], self.co, reach);
            (0..3).all(|k| low[k] <= at[k] && at[k] <= high[k])
        };
        // Of a triangle that goes far beyond it counts no more than would fill the surroundings.
        let most = 2.0 * (2.0 * reach).powi(2);
        let area = |t: usize| {
            scale(
                self.areas[t],
                (most / norm(self.areas[t]).max(1e-300)).min(1.0),
            )
        };
        let mut seen = HashSet::from([triangle]);
        let mut todo = vec![triangle];
        let mut sum = ZERO;
        while let Some(t) = todo.pop() {
            sum = add(sum, area(t));
            todo.extend(
                self.joined
                    .beside(t)
                    .filter(|&next| near(next) && seen.insert(next)),
            );
        }
        unit(if norm(sum) > 0.0 {
            sum
        } else {
            self.areas[triangle]
        })
    }

    // --------------------------------------------------------------------------------
    /// The nearest place on a side of the surface that looks that way, and where
    /// it looks there. Where there is none, the place itself.
    // --------------------------------------------------------------------------------
    pub fn onto(&self, at: V3, looks: V3, reach: f64) -> (V3, V3) {
        let Some(hit) = self.surface.alike(at, looks) else {
            return (at, looks);
        };
        let on = self
            .joined
            .number(hit.spot.corners)
            .map_or(looks, |triangle| self.looks(hit.place, triangle, reach));
        (hit.place, on)
    }

    // ------------------------------------------------------------
    /// The same, and in the middle between the halves.
    // ------------------------------------------------------------
    pub fn flat(&self, at: V3, looks: V3, reach: f64) -> (V3, V3) {
        let (mut at, mut found) = (self.middled(at), looks);
        for _ in 0..TURNS {
            let on;
            (on, found) = self.onto(at, looks, reach);
            at = self.middled(on);
        }
        (at, unit(self.along_middle(found)))
    }

    // --------------------------------------------------------------------------------
    /// The nearest place that the surface has under a face. None where it ends
    /// before that.
    // --------------------------------------------------------------------------------
    pub fn under(&self, at: V3, looks: V3, cell: f64) -> Option<V3> {
        let hit = self.surface.alike(at, looks)?;
        (self.joined.past(at, &hit) <= BEYOND * cell).then_some(hit.place)
    }

    // --------------------------------------------------------------------------------
    /// The way that the surface looks at a point of the mesh, whose faces may look
    /// the other way.
    // --------------------------------------------------------------------------------
    pub fn facing_at(&self, working: &Working, v: usize) -> V3 {
        let (co, mesh) = (&working.co, &working.mesh);
        let looks = unit(
            mesh.faces_of[v]
                .iter()
                .fold(ZERO, |sum, &f| add(sum, face_area(co, &mesh.faces[f]))),
        );
        let far = |way: V3| {
            self.surface
                .alike(co[v], way)
                .map_or(f64::MAX, |hit| hit.distance)
        };
        let back = scale(looks, -1.0);
        if far(back) < far(looks) { back } else { looks }
    }

    // ------------------------------------------------------------ the two halves

    // ------------------------------------------------------------
    /// How far to the side that faces are made on a place is.
    // ------------------------------------------------------------
    pub fn aside(&self, at: V3) -> f64 {
        self.mirror.map_or(f64::MAX, |mirror| {
            (at[mirror.axis] - mirror.origin) * self.side
        })
    }

    // ------------------------------------------------------------
    /// Whether a place is in the middle, but for rounding.
    // ------------------------------------------------------------
    pub fn in_middle(&self, at: V3) -> bool {
        self.aside(at).abs() < self.wide * 1e-9
    }

    // ------------------------------------------------------------
    /// A place, put on the middle plane when it is next to it.
    // ------------------------------------------------------------
    pub fn middled(&self, mut at: V3) -> V3 {
        if let Some(mirror) = self.mirror {
            at[mirror.axis] = mirror.origin;
        }
        at
    }

    // ------------------------------------------------------------
    /// Of a way what runs along the middle.
    // ------------------------------------------------------------
    pub fn along_middle(&self, mut way: V3) -> V3 {
        if let Some(mirror) = self.mirror {
            way[mirror.axis] = 0.0;
        }
        way
    }

    // ------------------------------------------------------------
    /// The image of a place in the mirror.
    // ------------------------------------------------------------
    pub fn flip(&self, at: V3) -> V3 {
        self.mirror.map_or(at, |mirror| mirror.flip(at))
    }

    // ------------------------------------------------------------
    /// The same for a direction.
    // ------------------------------------------------------------
    pub fn flip_way(&self, mut way: V3) -> V3 {
        if let Some(mirror) = self.mirror {
            way[mirror.axis] = -way[mirror.axis];
        }
        way
    }

    // ------------------------------------------------------------ cutting

    // --------------------------------------------------------------------------------
    /// Where a plane cuts the surface: every run of places, and whether it is
    /// closed.
    // --------------------------------------------------------------------------------
    pub fn cut(&self, on: V3, normal: V3) -> Vec<(Vec<V3>, bool)> {
        let one = |at: &V3| {
            let far = dot(sub(*at, on), normal);
            if far == 0.0 { f64::MIN_POSITIVE } else { far }
        };
        let far: Vec<f64> = self.co.iter().map(one).collect();
        let (mut at, mut number, mut sides) = (Vec::new(), HashMap::new(), Vec::new());
        for corners in &self.joined.triangles {
            let above = corners.map(|v| far[v] > 0.0);
            if above == [true; 3] || above == [false; 3] {
                continue;
            }
            let corners = corners.map(|v| self.joined.first[v]);
            let mut ends = Vec::new();
            for (a, b) in [0, 1, 2].map(|k| (corners[k], corners[(k + 1) % 3])) {
                let (from, to) = (far[a], far[b]);
                if (from > 0.0) != (to > 0.0) {
                    let place = || {
                        add(
                            self.co[a],
                            scale(sub(self.co[b], self.co[a]), from / (from - to)),
                        )
                    };
                    ends.push(*number.entry(key(a, b)).or_insert_with(|| {
                        at.push(place());
                        at.len() - 1
                    }));
                }
            }
            if let [a, b] = ends[..] {
                sides.push((a, b));
            }
        }
        let mut beside = vec![Vec::new(); at.len()];
        for (a, b) in sides {
            beside[a].push(b);
            beside[b].push(a);
        }
        let places = |run: Vec<usize>| run.into_iter().map(|k| at[k]).collect();
        runs(&beside)
            .into_iter()
            .map(|(run, closed)| (places(run), closed))
            .collect()
    }

    // --------------------------------------------------------------------------------
    /// Of a run around both halves the longest stretch on the side that faces are
    /// made on, with its ends in the middle.
    // --------------------------------------------------------------------------------
    pub fn half(&self, run: &[V3], closed: bool) -> Vec<V3> {
        let count = run.len();
        let on = |k: usize| self.aside(run[k % count]) > 0.0;
        // Begin where it comes over from the other side.
        let start = if closed {
            (0..count).find(|&k| !on(k) && on(k + 1)).unwrap_or(0)
        } else {
            0
        };
        let steps = if closed { count } else { count - 1 };
        let (mut best, mut now): (Vec<V3>, Vec<V3>) = (Vec::new(), Vec::new());
        for k in start..start + steps {
            let (a, b) = (run[k % count], run[(k + 1) % count]);
            let middle = || {
                let (from, to) = (self.aside(a), self.aside(b));
                self.middled(add(a, scale(sub(b, a), from / (from - to))))
            };
            if on(k) && now.is_empty() {
                now.push(a);
            }
            if on(k) != on(k + 1) {
                now.push(middle());
            }
            if on(k + 1) {
                now.push(b);
            }
            if !on(k + 1) || k + 1 == start + steps {
                if long(&now, false) > long(&best, false) {
                    best = std::mem::take(&mut now);
                }
                now.clear();
            }
        }
        best
    }
}

// --------------------------------------------------------------------------------
/// The runs that things beside each other make up, each once, and whether they
/// are closed.
// --------------------------------------------------------------------------------
fn runs(beside: &[Vec<usize>]) -> Vec<(Vec<usize>, bool)> {
    let mut left = vec![true; beside.len()];
    let mut out = Vec::new();
    // Ends first, so that a run that has some begins at one.
    let ends = (0..beside.len()).filter(|&v| beside[v].len() == 1);
    for first in ends.chain(0..beside.len()) {
        if !left[first] {
            continue;
        }
        left[first] = false;
        let mut run = vec![first];
        while let Some(&next) = beside[run[run.len() - 1]].iter().find(|&&w| left[w]) {
            left[next] = false;
            run.push(next);
        }
        let closed = run.len() > 2 && beside[first].contains(&run[run.len() - 1]);
        out.push((run, closed));
    }
    out
}
