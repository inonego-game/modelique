/* BLOCK_HEADER_BEGIN =======================================================================
File    : net.rs
Updated : 2026-12-31

# Description
The surface of a mesh as a net of places that hang together.
========================================================================= BLOCK_HEADER_END */

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap, HashMap, HashSet};

use modelique_mesh::length::long;
use modelique_mesh::matrix::{ALL, scaled};
use modelique_mesh::shared;
use modelique_mesh::surface::{Surface, pieces};
use modelique_mesh::vec3::*;
use modelique_mesh::working::{Body, Working};
use modelique_mesh_solve::system::System;

// Units: a loose piece that is smaller goes along as a whole.
const SMALL: f64 = 0.19;

// Units: a point that is nearer to the surface than this counts as being this far from it.
const TOUCHES: f64 = 1e-6;

// The surface of the mesh with points at the same place counted once.
pub(crate) struct Net {
    // For each point the one that stands for all at its place.
    pub(crate) first: Vec<usize>,
    pub(crate) triangles: Vec<[usize; 3]>,
    // Per point: its neighbors with how much each counts for how the surface bends.
    pub(crate) near: Vec<Vec<(usize, f64)>>,
    pub(crate) area: Vec<f64>,
    // Per point: the others at the ends of the edges of its faces, not of the triangles these are
    // cut into.
    pub(crate) joined: Vec<Vec<usize>>,
    // The connected piece of each point, or none for a point without faces.
    pub(crate) piece: Vec<Option<usize>>,
}

impl Net {
    pub(crate) fn new(working: &Working, unit: f64) -> Net {
        let co = &working.co;
        let mut at: HashMap<[i64; 3], usize> = HashMap::new();
        let place = |p: &V3| p.map(|x| (x / unit * 4e3).round() as i64);
        let same: Vec<usize> = co
            .iter()
            .enumerate()
            .map(|(v, p)| *at.entry(place(p)).or_insert(v))
            .collect();
        // The one that stands for the mirror image of a place is the twin of the one that stands
        // for it.
        let mut stands: Vec<usize> = (0..co.len()).collect();
        for (v, &twin) in working.twins.iter().enumerate() {
            let first = |v: usize| stands[same[v]];
            if first(v) == v
                && let Some(w) = twin.filter(|&w| w > v && first(w) != w && first(w) != v)
            {
                stands[same[w]] = w;
            }
        }
        let first: Vec<usize> = same.into_iter().map(|v| stands[v]).collect();
        let all = working.triangles_of(Body::Mesh);
        let triangles: Vec<[usize; 3]> = all
            .into_iter()
            .map(|corners| corners.map(|v| first[v]))
            .filter(|[a, b, c]| a != b && b != c && c != a)
            .collect();
        let mut near: Vec<Vec<(usize, f64)>> = vec![Vec::new(); co.len()];
        let mut area = vec![0.0; co.len()];
        for &corners in &triangles {
            for k in 0..3 {
                let [a, b, c] = [0, 1, 2].map(|l| corners[(k + l) % 3]);
                let (p, q) = (sub(co[a], co[c]), sub(co[b], co[c]));
                let wide = norm(cross(p, q));
                let weight = (dot(p, q) / wide.max(1e-300)).clamp(0.02, 20.0) / 2.0;
                area[c] += wide / 6.0;
                for (v, w) in [(a, b), (b, a)] {
                    match near[v].iter_mut().find(|entry| entry.0 == w) {
                        Some(entry) => entry.1 += weight,
                        None => near[v].push((w, weight)),
                    }
                }
            }
        }
        let mut piece = vec![None; co.len()];
        for (corners, own) in triangles.iter().zip(pieces(co, &triangles)) {
            corners.iter().for_each(|&v| piece[v] = Some(own));
        }
        let mut joined: Vec<Vec<usize>> = vec![Vec::new(); co.len()];
        for (a, b) in working
            .mesh
            .edges
            .iter()
            .map(|&(a, b)| (first[a], first[b]))
            .filter(|(a, b)| a != b)
        {
            for (v, w) in [(a, b), (b, a)] {
                if !joined[v].contains(&w) {
                    joined[v].push(w);
                }
            }
        }
        Net {
            first,
            triangles,
            near,
            area,
            joined,
            piece,
        }
    }

    // How far each point is from the nearest of some along the edges; no further than `reach`.
    pub(crate) fn far(
        &self,
        co: &[V3],
        from: impl IntoIterator<Item = usize>,
        reach: f64,
    ) -> HashMap<usize, f64> {
        let mut far: HashMap<usize, f64> = HashMap::new();
        let mut todo = BinaryHeap::new();
        // Lengths in the queue are whole numbers of a tiny part of the reach.
        let whole = |long: f64| (long / reach * 1e12) as u64;
        for v in from {
            far.insert(v, 0.0);
            todo.push(Reverse((0, v)));
        }
        while let Some(Reverse((long, v))) = todo.pop() {
            let own = far[&v];
            if long > whole(own) {
                continue;
            }
            for &(w, _) in &self.near[v] {
                let next = own + distance(co[v], co[w]);
                if next <= reach && far.get(&w).is_none_or(|&old| next < old) {
                    far.insert(w, next);
                    todo.push(Reverse((whole(next), w)));
                }
            }
        }
        far
    }

    // The points that hang together among some, group by group.
    pub(crate) fn groups(&self, these: &[usize]) -> Vec<Vec<usize>> {
        let mut left: HashSet<usize> = these.iter().copied().collect();
        let mut out = Vec::new();
        for &v in these {
            if !left.remove(&v) {
                continue;
            }
            let mut group = vec![v];
            let mut next = 0;
            while next < group.len() {
                for &(w, _) in &self.near[group[next]] {
                    if left.remove(&w) {
                        group.push(w);
                    }
                }
                next += 1;
            }
            out.push(group);
        }
        out
    }

    // The points along the edges that follow a line, from its beginning to its end, or once around.
    // Around what is smaller than a face there are none.
    pub(crate) fn trail(&self, co: &[V3], line: &[V3], closed: bool) -> Option<Vec<usize>> {
        let used = self.used();
        let off = |p: V3| {
            let part = |pair: &[V3]| {
                let share = share_to(p, pair[0], pair[1]);
                distance(p, add(pair[0], scale(sub(pair[1], pair[0]), share)))
            };
            let last = [*line.last().unwrap_or(&p), line[0]];
            let all = line.windows(2).map(part).fold(f64::MAX, f64::min);
            if closed { all.min(part(&last)) } else { all }
        };
        let nearest = |p: V3| {
            used.iter()
                .copied()
                .min_by(|&v, &w| distance(co[v], p).total_cmp(&distance(co[w], p)))
        };
        // Along a closed line it does not matter where exactly one begins, but it has to be on the
        // line.
        let whole = long(line, true);
        let on_line = |p: V3| {
            let reach = nearest(p)
                .map_or(0.0, |v| 2.0 * distance(co[v], p))
                .max(whole / 16.0);
            let near = used.iter().copied().filter(|&v| distance(co[v], p) < reach);
            near.min_by(|&v, &w| off(co[v]).total_cmp(&off(co[w])))
        };
        let stops: Vec<usize> = match closed {
            true => (0..=4)
                .map(|k| on_line(line[k * line.len() / 4 % line.len()]))
                .collect::<Option<_>>()?,
            false => vec![nearest(line[0])?, nearest(line[line.len() - 1])?],
        };
        let long = long(line, false);
        let mut out = vec![stops[0]];
        for pair in stops.windows(2) {
            // An edge counts for more the further it is from the line, measured by its own length.
            let mut far: HashMap<usize, (f64, usize)> = HashMap::from([(pair[0], (0.0, pair[0]))]);
            let whole = |far: f64| (far / long * 1e9) as u64;
            let mut todo = BinaryHeap::from([Reverse((0, pair[0]))]);
            while let Some(Reverse((counted, v))) = todo.pop() {
                if v == pair[1] {
                    break;
                }
                let own = far[&v].0;
                if counted > whole(own) || own > 4.0 * long {
                    continue;
                }
                for &w in &self.joined[v] {
                    let edge = distance(co[v], co[w]);
                    let beside = off(co[w]) / edge.max(1e-300);
                    let next = own + edge * (1.0 + 20.0 * beside * beside);
                    if far.get(&w).is_none_or(|&(old, _)| next < old) {
                        far.insert(w, (next, v));
                        todo.push(Reverse((whole(next), w)));
                    }
                }
            }
            let mut back = vec![pair[1]];
            while let Some(&last) = back.last().filter(|&&last| last != pair[0]) {
                back.push(far.get(&last)?.1);
            }
            out.extend(back.into_iter().rev().skip(1));
        }
        if closed {
            out.pop();
        }
        let mut once = HashSet::new();
        let around = !closed || out.len() > 2;
        (around && out.iter().all(|v| once.insert(*v))).then_some(out)
    }

    // Whether each point is on the larger side of a line that closes off a part of the piece it is
    // on.
    pub(crate) fn outside(&self, line: &[usize]) -> Vec<bool> {
        let mut seen = vec![false; self.piece.len()];
        line.iter().for_each(|&v| seen[v] = true);
        let own: HashSet<Option<usize>> = line.iter().map(|&v| self.piece[v]).collect();
        let mut best = (0.0, Vec::new());
        for v in self
            .used()
            .into_iter()
            .filter(|&v| own.contains(&self.piece[v]))
        {
            if std::mem::replace(&mut seen[v], true) {
                continue;
            }
            let mut these = vec![v];
            let mut next = 0;
            while next < these.len() {
                for &w in &self.joined[these[next]] {
                    if !std::mem::replace(&mut seen[w], true) {
                        these.push(w);
                    }
                }
                next += 1;
            }
            let area = these.iter().map(|&v| self.area[v]).sum::<f64>();
            if area > best.0 {
                best = (area, these);
            }
        }
        let mut out = vec![false; self.piece.len()];
        best.1.into_iter().for_each(|v| out[v] = true);
        out
    }

    // The point next to one of a line on its outer side; where there are several, the one most
    // straight away from it.
    pub(crate) fn beside(
        &self,
        co: &[V3],
        line: &[usize],
        k: usize,
        closed: bool,
        outside: &[bool],
    ) -> Option<usize> {
        let count = line.len();
        let (last, next) = match closed {
            true => ((k + count - 1) % count, (k + 1) % count),
            false => (k.saturating_sub(1), (k + 1).min(count - 1)),
        };
        let along = unit(sub(co[line[next]], co[line[last]]));
        let askew = |v: usize| dot(unit(sub(co[v], co[line[k]])), along).abs();
        let others = self.joined[line[k]].iter().copied().filter(|&v| outside[v]);
        others.min_by(|&v, &w| askew(v).total_cmp(&askew(w)))
    }

    // How some points move when each goes as those beside it do on average. A strip that hangs on
    // at one end goes as that end does, and one that is held at both changes evenly from one to the
    // other. With `drawn`, one for each, a point also goes its own way, the more the higher the
    // number with it.
    pub(crate) fn even(
        &self,
        working: &Working,
        these: &[usize],
        by: &[V3],
        drawn: &[(V3, f64)],
    ) -> Result<Vec<V3>, String> {
        if these.is_empty() {
            return Ok(Vec::new());
        }
        let mut system = System::new(working, these);
        let own: HashSet<usize> = these.iter().copied().collect();
        for &v in these {
            for &(w, weight) in self.near[v]
                .iter()
                .filter(|near| near.0 > v || !own.contains(&near.0))
            {
                let (points, ways) = ([v, w], [1.0, -1.0]);
                let rest = system.still(by, &points, &ways);
                system.relate(&points, &ways, &scaled(&ALL, weight), rest);
            }
        }
        for (&v, &(way, much)) in these.iter().zip(drawn) {
            let to = add(system.from[v], way);
            system.relate(&[v], &[1.0], &scaled(&ALL, much), to);
        }
        let order = system.order();
        let still = vec![[ZERO; 3]; system.points.len()];
        let factor = system.factored(&still, &system.open, &order);
        let ways = factor
            .map_err(|why| format!("nothing was changed: {why}"))?
            .solve(&system.right);
        let placed = system.places(&ways);
        Ok(these
            .iter()
            .map(|&v| sub(placed[v], system.from[v]))
            .collect())
    }

    // The points that are on faces, each place once.
    pub(crate) fn used(&self) -> Vec<usize> {
        (0..self.piece.len())
            .filter(|&v| self.piece[v].is_some())
            .collect()
    }

    // The pieces that none of the given places is on, with their points.
    pub(crate) fn loose(&self, bent: impl Fn(usize) -> bool) -> BTreeMap<usize, Vec<usize>> {
        let mut out: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        for v in self.used().into_iter().filter(|&v| !bent(v)) {
            out.entry(self.piece[v].unwrap_or(0)).or_default().push(v);
        }
        out
    }
}

// The surface that loose pieces go along with.
pub(crate) struct Under<'a> {
    working: &'a Working,
    net: &'a Net,
    surface: Surface,
    unit: f64,
}

impl<'a> Under<'a> {
    pub(crate) fn new(
        working: &'a Working,
        net: &'a Net,
        on: impl Fn(usize) -> bool,
        unit: f64,
    ) -> Under<'a> {
        let own = net
            .triangles
            .iter()
            .copied()
            .filter(|t| t.iter().all(|&v| on(v)));
        Under {
            working,
            net,
            surface: Surface::new(&working.co, own, unit),
            unit,
        }
    }

    // How the points of a loose piece move: each with the nearest place on the surface, a small
    // piece as a whole. The further off the surface is, the more a point goes as those beside it on
    // the piece do, so that a piece between two surfaces that go different ways bends and does not
    // tear.
    pub(crate) fn along(&self, piece: &[usize], by: &[V3]) -> Result<Vec<V3>, String> {
        let co = &self.working.co;
        let near: Vec<(V3, f64)> = shared(piece, 256, |&v, out| {
            let hit = self.surface.hit(co[v], ZERO);
            out.push((hit.spot.of(by), hit.distance.max(TOUCHES * self.unit)));
        });
        let (low, high) = span(piece.iter().map(|&v| co[v]));
        if distance(low, high) < SMALL * self.unit {
            let sum = near.iter().fold(ZERO, |sum, near| add(sum, near.0));
            return Ok(vec![
                scale(sum, 1.0 / piece.len().max(1) as f64);
                piece.len()
            ]);
        }
        let drawn =
            |(&v, &(way, far)): (&usize, &(V3, f64))| (way, self.net.area[v] / (2.0 * far).powi(2));
        let drawn: Vec<(V3, f64)> = piece.iter().zip(&near).map(drawn).collect();
        self.net.even(self.working, piece, by, &drawn)
    }
}

// The corners of the box around some places.
pub(crate) fn span(points: impl Iterator<Item = V3>) -> (V3, V3) {
    points.fold(([f64::MAX; 3], [f64::MIN; 3]), |(low, high), p| {
        (
            [0, 1, 2].map(|k| low[k].min(p[k])),
            [0, 1, 2].map(|k| high[k].max(p[k])),
        )
    })
}
