/* BLOCK_HEADER_BEGIN =======================================================================
File    : mesh.rs
Updated : 2026-12-31

# Description
Connectivity of a mesh by the places of its points: lines through it, bands and rows of faces, and
simple measures.
========================================================================= BLOCK_HEADER_END */

use std::collections::HashSet;

use crate::vec3::*;

// ======================================================================
/// An edge as the places of its two points, the smaller one first.
// ======================================================================
pub type Edge = (usize, usize);

// ------------------------------------------------------------
/// The edge between two points, the same from either end.
// ------------------------------------------------------------
pub fn key(a: usize, b: usize) -> Edge {
    (a.min(b), a.max(b))
}

// --------------------------------------------------------------------------------
/// The steps from point to point of a run; a closed run also steps from its end
/// to its start.
// --------------------------------------------------------------------------------
pub fn steps<T: Copy>(run: &[T], closed: bool) -> Vec<(T, T)> {
    let mut out: Vec<_> = run.windows(2).map(|w| (w[0], w[1])).collect();
    if closed {
        out.push((run[run.len() - 1], run[0]));
    }
    out
}

/// Which faces meet at which edge.
#[derive(Clone)]
pub(crate) struct Joined {
    /// The edges in the order of their points.
    met: Vec<Met>,
    /// For each point, where in `met` the edges begin that go from it to points with higher numbers; the end is last.
    from: Vec<usize>,
    /// The faces at the first edge, those at the second, and so on.
    faces: Vec<usize>,
    /// For each of these faces whether it runs along the edge from the lower number to the higher.
    ahead: Vec<bool>,
}

#[derive(Clone)]
struct Met {
    edge: Edge,
    /// Where in the row of all sides of all faces the edge first comes up.
    first: usize,
    /// Its faces in `faces`.
    start: usize,
    end: usize,
}

/// The faces at one edge.
pub(crate) struct Sides<'a> {
    // ------------------------------------------------------------
    /// The points of each face, wound alike.
    // ------------------------------------------------------------
    pub faces: &'a [usize],
    ahead: &'a [bool],
}

impl Sides<'_> {
    // ----------------------------------------------------------------------
    /// Whether it joins two faces that are wound against each other.
    // ----------------------------------------------------------------------
    pub fn against(&self) -> bool {
        matches!(self.ahead, [one, other] if one == other)
    }
}

impl Joined {
    // ------------------------------------------------------------
    /// Of these.
    // ------------------------------------------------------------
    pub fn new(faces: &[Vec<usize>], count: usize) -> Joined {
        // The sides of the faces, sorted by their lower point: how many each point has, and then each to its place.
        let sides = || {
            faces.iter().enumerate().flat_map(|(f, face)| {
                (0..face.len())
                    .map(move |i| (f, face[i], face[if i + 1 < face.len() { i + 1 } else { 0 }]))
            })
        };
        let mut place = vec![0; count + 1];
        sides().for_each(|(_, a, b)| place[a.min(b) + 1] += 1);
        (0..count).for_each(|v| place[v + 1] += place[v]);
        let starts = place.clone();
        let mut row = vec![(0, 0, 0, false); starts[count]];
        for (n, (f, a, b)) in sides().enumerate() {
            let at = &mut place[a.min(b)];
            row[*at] = (a.max(b), n, f, a < b);
            *at += 1;
        }

        let (mut met, mut from) = (
            Vec::<Met>::with_capacity(row.len() / 2 + 1),
            Vec::with_capacity(count + 1),
        );
        for v in 0..count {
            from.push(met.len());
            let own = starts[v]..starts[v + 1];
            row[own.clone()].sort_unstable();
            for at in own {
                let edge = (v, row[at].0);
                match met.last_mut() {
                    Some(last) if last.edge == edge => last.end = at + 1,
                    _ => met.push(Met {
                        edge,
                        first: row[at].1,
                        start: at,
                        end: at + 1,
                    }),
                }
            }
        }
        from.push(met.len());
        let (faces, ahead) = row.into_iter().map(|(_, _, f, ahead)| (f, ahead)).unzip();
        Joined {
            met,
            from,
            faces,
            ahead,
        }
    }

    fn sides(&self, met: &Met) -> Sides<'_> {
        Sides {
            faces: &self.faces[met.start..met.end],
            ahead: &self.ahead[met.start..met.end],
        }
    }

    // ------------------------------------------------------------
    /// Every edge with its faces, in the order of the points.
    // ------------------------------------------------------------
    pub fn edges(&self) -> impl Iterator<Item = (Edge, Sides<'_>)> {
        self.met.iter().map(|met| (met.edge, self.sides(met)))
    }

    /// The edges in the order in which the faces come to them.
    fn in_turn(&self) -> Vec<Edge> {
        let mut turn: Vec<(usize, Edge)> =
            self.met.iter().map(|met| (met.first, met.edge)).collect();
        turn.sort_unstable();
        turn.into_iter().map(|(_, edge)| edge).collect()
    }

    fn faces_at(&self, (a, b): Edge) -> &[usize] {
        let own = &self.met[self.from[a]..self.from[a + 1]];
        own.binary_search_by_key(&b, |met| met.edge.1)
            .map_or(&[], |at| self.sides(&own[at]).faces)
    }
}

// ============================================================
/// The connectivity of a mesh.
// ============================================================
#[derive(Clone)]
pub struct Mesh {
    // ------------------------------------------------------------
    /// The points of each face, wound alike.
    // ------------------------------------------------------------
    pub faces: Vec<Vec<usize>>,

    // ------------------------------------------------------------
    /// How many points there are.
    // ------------------------------------------------------------
    pub count: usize,

    // ------------------------------------------------------------
    /// Every edge of the faces.
    // ------------------------------------------------------------
    pub edges: Vec<Edge>,

    // ------------------------------------------------------------
    /// The points that an edge leads to, for each point.
    // ------------------------------------------------------------
    pub neighbors: Vec<Vec<usize>>,

    // --------------------------------------------------------------------------------
    /// The piece each point belongs to, by the first point of it. Points that
    /// edges lead between are in one.
    // --------------------------------------------------------------------------------
    pub piece: Vec<usize>,

    // ------------------------------------------------------------
    /// Whether each point is on an open border.
    // ------------------------------------------------------------
    pub boundary: Vec<bool>,
    joined: Joined,

    // ------------------------------------------------------------
    /// The faces around each point.
    // ------------------------------------------------------------
    pub faces_of: Vec<Vec<usize>>,
    /// For an inner point with four edges, its neighbors in turning order.
    cross: Vec<Option<[usize; 4]>>,
}

impl Mesh {
    // ------------------------------------------------------------
    /// Of these.
    // ------------------------------------------------------------
    pub fn new(faces: Vec<Vec<usize>>, count: usize) -> Mesh {
        let joined = Joined::new(&faces, count);
        let (faces, joined) = match oriented(&faces, &joined) {
            Some(faces) => {
                let joined = Joined::new(&faces, count);
                (faces, joined)
            }
            None => (faces, joined),
        };
        let edges = joined.in_turn();
        let mut neighbors = vec![Vec::new(); count];
        for &(a, b) in &edges {
            neighbors[a].push(b);
            neighbors[b].push(a);
        }
        neighbors.iter_mut().for_each(|near| near.sort_unstable());
        let mut piece: Vec<usize> = (0..count).collect();
        for first in 0..count {
            // One that belongs to an earlier point is reached from there, with all of its own.
            let mut going = if piece[first] == first {
                vec![first]
            } else {
                Vec::new()
            };
            while let Some(v) = going.pop() {
                for &w in neighbors[v].iter().filter(|&&w| w > first) {
                    if piece[w] == w {
                        piece[w] = first;
                        going.push(w);
                    }
                }
            }
        }
        let mut boundary = vec![false; count];
        for ((a, b), _) in joined.edges().filter(|(_, sides)| sides.faces.len() != 2) {
            (boundary[a], boundary[b]) = (true, true);
        }
        let mut faces_of = vec![Vec::new(); count];
        for (f, face) in faces.iter().enumerate() {
            face.iter().for_each(|&v| faces_of[v].push(f));
        }
        let inner = |v: usize| {
            if boundary[v] {
                None
            } else {
                crossing(&faces, &faces_of[v], v)
            }
        };
        let cross = (0..count).map(inner).collect();
        Mesh {
            faces,
            count,
            edges,
            neighbors,
            piece,
            boundary,
            joined,
            faces_of,
            cross,
        }
    }

    // ------------------------------------------------------------
    /// The faces at the edge between two points.
    // ------------------------------------------------------------
    pub fn faces_at(&self, a: usize, b: usize) -> &[usize] {
        self.joined.faces_at(key(a, b))
    }

    // --------------------------------------------------------------------------------
    /// Straight on from a through b: the points, and whether the line closed,
    /// so that it went on along the same edge. A line may cross itself and then
    /// has that point twice.
    // --------------------------------------------------------------------------------
    pub fn walk(&self, a: usize, b: usize) -> (Vec<usize>, bool) {
        let (mut line, mut before, mut at) = (vec![a, b], a, b);
        while let Some(order) = self.cross[at]
            && let Some(i) = order.iter().position(|&w| w == before)
        {
            (before, at) = (at, order[(i + 2) % 4]);
            if (before, at) == (a, b) {
                line.pop();
                return (line, true);
            }
            line.push(at);
        }
        (line, false)
    }

    /// The whole straight line through an edge.
    fn straight(&self, a: usize, b: usize) -> (Vec<usize>, bool) {
        let (forward, closed) = self.walk(a, b);
        if closed {
            return (forward, true);
        }
        let mut line = self.walk(b, a).0;
        line.reverse();
        line.extend(&forward[2..]);
        (line, false)
    }

    // --------------------------------------------------------------------------------
    /// The whole line through an edge; along an open border it follows the
    /// border. None without such an edge.
    // --------------------------------------------------------------------------------
    pub fn line(&self, a: usize, b: usize) -> Option<(Vec<usize>, bool)> {
        match self.faces_at(a, b).len() {
            0 => None,
            1 => Some(self.border(a, b)),
            _ => Some(self.straight(a, b)),
        }
    }

    fn border(&self, a: usize, b: usize) -> (Vec<usize>, bool) {
        let (mut line, mut before, mut at) = (vec![a, b], a, b);
        loop {
            let onward = |&&w: &&usize| w != before && self.faces_at(at, w).len() == 1;
            let mut found = self.neighbors[at].iter().filter(onward);
            let (Some(&next), None) = (found.next(), found.next()) else {
                return (line, false);
            };
            if next == a || line.contains(&next) {
                return (line, next == a);
            }
            line.push(next);
            (before, at) = (at, next);
        }
    }

    // --------------------------------------------------------------------------------
    /// The faces within a number of rows from the points, staying inside the
    /// allowed ones.
    // --------------------------------------------------------------------------------
    pub fn grow(&self, points: &[usize], allowed: &[bool], rows: usize) -> Vec<bool> {
        let mut chosen = vec![false; self.faces.len()];
        let mut front = points.to_vec();
        for _ in 0..rows {
            let mut fresh = Vec::new();
            for f in front
                .iter()
                .flat_map(|&v| &self.faces_of[v])
                .copied()
                .filter(|&f| allowed[f])
            {
                if !chosen[f] {
                    chosen[f] = true;
                    fresh.push(f);
                }
            }
            if fresh.is_empty() {
                break;
            }
            front = fresh
                .iter()
                .flat_map(|&f| self.faces[f].iter().copied())
                .collect();
        }
        chosen
    }

    // --------------------------------------------------------------------------------
    /// Every straight line through any of the points, each once, as (points,
    /// closed).
    // --------------------------------------------------------------------------------
    pub fn lines_through(&self, points: &[bool]) -> Vec<(Vec<usize>, bool)> {
        let (mut seen, mut lines) = (HashSet::new(), Vec::new());
        for v in (0..self.count).filter(|&v| points[v]) {
            for &w in &self.neighbors[v] {
                if seen.contains(&key(v, w)) || self.faces_at(v, w).len() != 2 {
                    continue;
                }
                let (line, closed) = self.straight(v, w);
                seen.extend(steps(&line, closed).into_iter().map(|(a, b)| key(a, b)));
                lines.push((line, closed));
            }
        }
        lines
    }

    // --------------------------------------------------------------------------------
    /// Rows of quads crossed edge by edge, each as its rungs in order, inside
    /// the given points.
    // --------------------------------------------------------------------------------
    pub fn bands(&self, points: &[bool]) -> Vec<Vec<Edge>> {
        let inside = |rung: Edge| points[rung.0] && points[rung.1];
        let (mut seen, mut bands) = (HashSet::new(), Vec::new());
        for &start in &self.edges {
            if !inside(start) || !seen.insert(start) {
                continue;
            }
            let mut arms = [Vec::new(), Vec::new()];
            for (arm, &first) in arms.iter_mut().zip(self.faces_at(start.0, start.1)) {
                let (mut face, mut rung) = (Some(first), start);
                while let Some(f) = face.filter(|&f| self.faces[f].len() == 4) {
                    rung = self.across(f, rung);
                    if !inside(rung) || !seen.insert(key(rung.0, rung.1)) {
                        break;
                    }
                    arm.push(rung);
                    let mut others = self
                        .faces_at(rung.0, rung.1)
                        .iter()
                        .copied()
                        .filter(|&g| g != f);
                    face = others.next().filter(|_| others.next().is_none());
                }
            }
            let [ahead, mut band] = arms;
            band.reverse();
            band.push(start);
            band.extend(ahead);
            bands.push(band);
        }
        bands
    }

    /// The opposite edge of a quad, with its ends on the same sides as the given one.
    fn across(&self, face: usize, (a, b): Edge) -> Edge {
        let corners = &self.faces[face];
        let i = corners
            .iter()
            .position(|&v| v == a)
            .expect("the rung lies on the face");
        if corners[(i + 1) % 4] == b {
            (corners[(i + 3) % 4], corners[(i + 2) % 4])
        } else {
            (corners[(i + 1) % 4], corners[(i + 2) % 4])
        }
    }

    // ------------------------------------------------------------
    /// The points and those of every face that touches them.
    // ------------------------------------------------------------
    pub fn spread(&self, points: &[bool]) -> Vec<bool> {
        let mut out = points.to_vec();
        for face in &self.faces {
            if face.iter().any(|&v| points[v]) {
                face.iter().for_each(|&v| out[v] = true);
            }
        }
        out
    }

    // ------------------------------------------------------------
    /// Where the surface looks at each point.
    // ------------------------------------------------------------
    pub fn normals(&self, co: &[V3]) -> Vec<V3> {
        let mut out = vec![ZERO; self.count];
        for face in &self.faces {
            let area = face_area(co, face);
            face.iter().for_each(|&v| out[v] = add(out[v], area));
        }
        out.into_iter().map(unit).collect()
    }

    // ------------------------------------------------------------
    /// The mean length of the edges at each point.
    // ------------------------------------------------------------
    pub fn cell_size(&self, co: &[V3]) -> Vec<f64> {
        let mean = |v: usize| {
            let near = &self.neighbors[v];
            near.iter().map(|&w| distance(co[v], co[w])).sum::<f64>() / near.len() as f64
        };
        (0..self.count)
            .map(|v| {
                if self.neighbors[v].is_empty() {
                    1.0
                } else {
                    mean(v)
                }
            })
            .collect()
    }

    // --------------------------------------------------------------------------------
    /// Degrees the surface folds across a line: the median over its edges.
    // --------------------------------------------------------------------------------
    pub fn fold(&self, co: &[V3], line: &[usize], closed: bool) -> f64 {
        let mut angles = Vec::new();
        for (a, b) in steps(line, closed) {
            if let &[f, g] = self.faces_at(a, b) {
                let (x, y) = (
                    unit(face_area(co, &self.faces[f])),
                    unit(face_area(co, &self.faces[g])),
                );
                angles.push(dot(x, y).clamp(-1.0, 1.0).acos().to_degrees());
            }
        }
        median(&angles)
    }
}

// ------------------------------------------------------------
/// The normal of a face, as long as twice its area.
// ------------------------------------------------------------
pub fn face_area(co: &[V3], face: &[usize]) -> V3 {
    let side = |i: usize| {
        cross(
            co[face[i]],
            co[face[if i + 1 < face.len() { i + 1 } else { 0 }]],
        )
    };
    (0..face.len()).fold(ZERO, |sum, i| add(sum, side(i)))
}

/// The neighbors of a point in turning order, if exactly four faces go around it.
fn crossing(faces: &[Vec<usize>], around: &[usize], v: usize) -> Option<[usize; 4]> {
    let &[f, g, h, i] = around else { return None };
    let beside = [f, g, h, i].map(|f| {
        let face = &faces[f];
        let i = face.iter().position(|&w| w == v).unwrap_or(0);
        (
            face[(i + 1) % face.len()],
            face[(i + face.len() - 1) % face.len()],
        )
    });
    let turn = |from: usize| beside.iter().find(|step| step.0 == from).map(|step| step.1);
    let first = beside[0].0;
    let second = turn(first)?;
    let third = turn(second)?;
    let fourth = turn(third)?;
    let all = [first, second, third, fourth];
    (0..4).all(|i| !all[..i].contains(&all[i])).then_some(all)
}

/// The faces with one winding: a face wound against its neighbors is turned over, and in each connected part the
/// winding of the majority is kept. None when they all are already.
fn oriented(faces: &[Vec<usize>], joined: &Joined) -> Option<Vec<Vec<usize>>> {
    if !joined.edges().any(|(_, sides)| sides.against()) {
        return None;
    }
    let mut near = vec![Vec::new(); faces.len()];
    for (_, sides) in joined.edges() {
        if let &[f, g] = sides.faces {
            near[f].push((g, sides.against()));
            near[g].push((f, sides.against()));
        }
    }
    let mut turned: Vec<Option<bool>> = vec![None; faces.len()];
    for first in 0..faces.len() {
        if turned[first].is_some() {
            continue;
        }
        turned[first] = Some(false);
        let (mut part, mut next) = (vec![first], 0);
        while next < part.len() {
            let f = part[next];
            next += 1;
            for &(g, against) in &near[f] {
                if turned[g].is_none() {
                    turned[g] = turned[f].map(|flip| flip != against);
                    part.push(g);
                }
            }
        }
        let flips = part.iter().filter(|&&f| turned[f] == Some(true)).count();
        if flips * 2 > part.len() {
            part.iter()
                .for_each(|&f| turned[f] = turned[f].map(|flip| !flip));
        }
    }
    let wound = |(face, flip): (&Vec<usize>, Option<bool>)| match flip {
        Some(true) => face.iter().rev().copied().collect(),
        _ => face.clone(),
    };
    Some(faces.iter().zip(turned).map(wound).collect())
}
