/* BLOCK_HEADER_BEGIN =======================================================================
File    : cut.rs
Updated : 2026-12-31

# Description
Where a part leaves the surface it stands on: along the shortest way around it that lies in the
crease.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, VecDeque};

use modelique_mesh::mesh::{Edge, face_area, key};
use modelique_mesh::vec3::*;

// What a way along an edge in a crease costs at least, against one of the same length over an even
// surface.
const CREASE: f64 = 0.05;

// Which of the faces belong to the part, given some that surely do (`Some(true)`) and some that
// surely do not. Nothing separates two faces but the edge between them, and the sharper that lies
// in a crease the less it costs.
pub(crate) fn part(
    co: &[V3],
    faces: &[Vec<usize>],
    outward: f64,
    sure: &[Option<bool>],
) -> Vec<bool> {
    let looks: Vec<V3> = faces
        .iter()
        .map(|face| scale(unit(face_area(co, face)), outward))
        .collect();
    let middle = |face: &[usize]| {
        scale(
            face.iter().fold(ZERO, |sum, &v| add(sum, co[v])),
            1.0 / face.len() as f64,
        )
    };
    let middles: Vec<V3> = faces.iter().map(|face| middle(face)).collect();
    let mut sides: BTreeMap<Edge, Vec<usize>> = BTreeMap::new();
    for (f, face) in faces.iter().enumerate() {
        (0..face.len()).for_each(|k| {
            sides
                .entry(key(face[k], face[(k + 1) % face.len()]))
                .or_default()
                .push(f)
        });
    }
    let mut flow = Flow::new(faces.len() + 2);
    let (inside, outside) = (faces.len(), faces.len() + 1);
    for ((a, b), beside) in sides {
        for (k, &f) in beside.iter().enumerate() {
            for &g in &beside[k + 1..] {
                let turned = dot(looks[f], looks[g]).clamp(-1.0, 1.0);
                let crease = dot(looks[f], sub(middles[g], middles[f])) > 0.0;
                let cost = if crease {
                    (0.5 + 0.5 * turned).powi(2).max(CREASE)
                } else {
                    1.0
                };
                flow.join(f, g, distance(co[a], co[b]) * cost);
            }
        }
    }
    for (f, sure) in sure.iter().enumerate() {
        match sure {
            Some(true) => flow.join(inside, f, f64::MAX),
            Some(false) => flow.join(f, outside, f64::MAX),
            None => {}
        }
    }
    let mut out = flow.cut(inside, outside);
    out.truncate(faces.len());
    out
}

// Pipes between places, for how much can go from one place to another.
struct Flow {
    // Per pipe where it leads and how much still fits in; the way back is the pipe with the last
    // bit turned.
    pipes: Vec<(usize, f64)>,
    from: Vec<Vec<usize>>,
}

impl Flow {
    fn new(count: usize) -> Flow {
        Flow {
            pipes: Vec::new(),
            from: vec![Vec::new(); count],
        }
    }

    fn join(&mut self, a: usize, b: usize, room: f64) {
        self.from[a].push(self.pipes.len());
        self.pipes.push((b, room));
        self.from[b].push(self.pipes.len());
        self.pipes.push((a, room));
    }

    // How many pipes away from `start` each place is as long as something fits in.
    fn away(&self, start: usize) -> Vec<Option<usize>> {
        let mut away = vec![None; self.from.len()];
        away[start] = Some(0);
        let mut next = VecDeque::from([start]);
        while let Some(at) = next.pop_front() {
            for &pipe in &self.from[at] {
                let (to, room) = self.pipes[pipe];
                if room > 0.0 && away[to].is_none() {
                    away[to] = away[at].map(|away| away + 1);
                    next.push_back(to);
                }
            }
        }
        away
    }

    // Fill it up from `start` to `end`. The places that are still reached then are on the side of
    // `start`.
    fn cut(&mut self, start: usize, end: usize) -> Vec<bool> {
        loop {
            let away = self.away(start);
            if away[end].is_none() {
                return away.iter().map(Option::is_some).collect();
            }
            // Which pipe of each place is tried next.
            let mut tried = vec![0; self.from.len()];
            let mut way: Vec<usize> = Vec::new();
            loop {
                let at = way.last().map_or(start, |&pipe| self.pipes[pipe].0);
                if at == end {
                    let fits = way
                        .iter()
                        .map(|&pipe| self.pipes[pipe].1)
                        .fold(f64::MAX, f64::min);
                    for &pipe in &way {
                        self.pipes[pipe].1 -= fits;
                        self.pipes[pipe ^ 1].1 += fits;
                    }
                    way.clear();
                    continue;
                }
                match self.from[at].get(tried[at]) {
                    Some(&pipe) => {
                        let (to, room) = self.pipes[pipe];
                        if room > 0.0 && away[to] == away[at].map(|away| away + 1) {
                            way.push(pipe);
                        } else {
                            tried[at] += 1;
                        }
                    }
                    // Nothing goes on from here, so nor does the pipe that leads here.
                    None => match way.pop() {
                        Some(pipe) => tried[self.pipes[pipe ^ 1].0] += 1,
                        None => break,
                    },
                }
            }
        }
    }
}
