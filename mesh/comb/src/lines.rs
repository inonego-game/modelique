/* BLOCK_HEADER_BEGIN =======================================================================
File    : lines.rs
Updated : 2026-12-31

# Description
The lines and bands of an area, where their flow is cut, and the folded lines and rims that carry
its form.

# Notes and constraints
A line goes straight on through points with four edges. A band is the row of faces between two
neighbouring lines. No flow runs on across a break, across a fold, or across a line that leaves a
break of a rim.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, BTreeSet, HashSet};

use modelique_mesh::mesh::{Edge, Mesh, key, steps};
use modelique_mesh::vec3::V3;

// Degrees: from here on the surface counts as folded at a line.
const FOLD: f64 = 30.0;

// A run of points or rungs; a closed one goes on from its end to its start.
#[derive(Clone)]
pub(crate) struct Run<T> {
    pub(crate) items: Vec<T>,
    pub(crate) closed: bool,
}

// A run of folded or rim edges.
pub(crate) struct Chain {
    pub(crate) points: Vec<usize>,
    pub(crate) closed: bool,
    // Belongs to an opening: the picked rim, or the folded line right beside it.
    pub(crate) opening: bool,
}

pub(crate) struct Flow {
    pub(crate) lines: Vec<Run<usize>>,
    pub(crate) bands: Vec<Run<Edge>>,
    pub(crate) chains: Vec<Chain>,
}

// Edges, with the far ends of the edges at each point.
#[derive(Default)]
struct Edges {
    all: HashSet<Edge>,
    near: BTreeMap<usize, BTreeSet<usize>>,
}

impl Edges {
    fn add(&mut self, pairs: impl IntoIterator<Item = Edge>) {
        for (a, b) in pairs {
            self.all.insert(key(a, b));
            self.near.entry(a).or_default().insert(b);
            self.near.entry(b).or_default().insert(a);
        }
    }

    fn has(&self, a: usize, b: usize) -> bool {
        self.all.contains(&key(a, b))
    }

    fn at(&self, v: usize) -> impl Iterator<Item = usize> {
        self.near.get(&v).into_iter().flatten().copied()
    }
}

// The unbroken parts of a line inside the area.
fn clip(mut line: Vec<usize>, closed: bool, inside: &[bool]) -> Vec<Run<usize>> {
    if closed {
        match line.iter().position(|&v| !inside[v]) {
            None => {
                return vec![Run {
                    items: line,
                    closed: true,
                }];
            }
            Some(outside) => line.rotate_left(outside),
        }
    }
    line.split(|&v| !inside[v])
        .filter(|part| part.len() > 1)
        .map(|part| Run {
            items: part.to_vec(),
            closed: false,
        })
        .collect()
}

// Cut a run at the marked places; the item there belongs to both parts.
fn split<T: Copy>(run: Run<T>, cut: impl Fn(usize) -> bool) -> Vec<Run<T>> {
    let cuts: Vec<usize> = (0..run.items.len()).filter(|&i| cut(i)).collect();
    let Some(&first) = cuts.first() else {
        return vec![run];
    };
    let mut items = run.items;
    let mut at: Vec<usize> = cuts
        .iter()
        .map(|&i| if run.closed { i - first } else { i })
        .collect();
    if run.closed {
        items.rotate_left(first);
        items.push(items[0]);
    } else {
        at.insert(0, 0);
    }
    at.push(items.len() - 1);
    at.dedup();
    at.windows(2)
        .map(|w| Run {
            items: items[w[0]..=w[1]].to_vec(),
            closed: false,
        })
        .collect()
}

// Whether one of the edges passes through point i of the run without going along it.
fn crosses(run: &Run<usize>, i: usize, edges: &Edges) -> bool {
    let n = run.items.len();
    let before = if i > 0 {
        Some(i - 1)
    } else {
        run.closed.then_some(n - 1)
    };
    let after = if i + 1 < n {
        Some(i + 1)
    } else {
        run.closed.then_some(0)
    };
    let beside = [before, after].map(|k| k.map(|k| run.items[k]));
    edges.at(run.items[i]).any(|w| !beside.contains(&Some(w)))
}

impl Flow {
    // Folds are judged on `shape`, the points as opened. `rim` is the outline of an opening, if one was picked.
    pub(crate) fn new(
        mesh: &Mesh,
        shape: &[V3],
        inside: &[bool],
        breaks: &[bool],
        rim: &Run<usize>,
    ) -> Flow {
        let mut rim_edges = Edges::default();
        if !rim.items.is_empty() {
            rim_edges.add(steps(&rim.items, rim.closed));
        }
        let on_rim: HashSet<usize> = rim.items.iter().copied().collect();

        let mut parts = Vec::new();
        for (line, closed) in mesh.lines_through(inside) {
            for run in clip(line, closed, inside) {
                let at = run.items.clone();
                parts.extend(split(run, |i| breaks[at[i]]));
            }
        }
        let mut folds = Edges::default();
        for run in &parts {
            if mesh.fold(shape, &run.items, run.closed) >= FOLD {
                folds.add(steps(&run.items, run.closed));
            }
        }

        // The lines that leave a break of the rim: the rings are meant to turn where they cross them.
        let mut leaving = Edges::default();
        for &v in rim.items.iter().filter(|&&v| breaks[v]) {
            for &w in mesh.neighbors[v].iter().filter(|&&w| !rim_edges.has(v, w)) {
                let line = mesh.walk(v, w).0;
                let end = line
                    .iter()
                    .skip(1)
                    .position(|q| on_rim.contains(q) || !inside[*q]);
                leaving.add(steps(&line[..end.map_or(line.len(), |k| k + 1)], false));
            }
        }
        let mut walls = Edges::default();
        walls.add(folds.all.iter().chain(&leaving.all).copied());
        let mut shapes = Edges::default();
        shapes.add(folds.all.iter().chain(&rim_edges.all).copied());

        let mut lines = Vec::new();
        for run in parts {
            let whole = run.clone();
            lines.extend(split(run, |i| crosses(&whole, i, &walls)));
        }
        let mut bands = Vec::new();
        for rungs in mesh.bands(inside) {
            let (first, last) = (rungs[0], rungs[rungs.len() - 1]);
            let beside = mesh.faces_at(last.0, last.1);
            let closed = rungs.len() > 2
                && mesh
                    .faces_at(first.0, first.1)
                    .iter()
                    .any(|f| beside.contains(f));
            let at = rungs.clone();
            bands.extend(split(
                Run {
                    items: rungs,
                    closed,
                },
                |i| walls.has(at[i].0, at[i].1),
            ));
        }

        let chains = chains(mesh, &shapes, &rim_edges, &leaving, &on_rim, breaks);
        Flow {
            lines,
            bands,
            chains,
        }
    }
}

// The runs of folded and rim edges, cut at the breaks and where a line leaving a break crosses them.
fn chains(
    mesh: &Mesh,
    shapes: &Edges,
    rim_edges: &Edges,
    leaving: &Edges,
    on_rim: &HashSet<usize>,
    breaks: &[bool],
) -> Vec<Chain> {
    let beside: HashSet<usize> = on_rim
        .iter()
        .flat_map(|&v| &mesh.neighbors[v])
        .copied()
        .filter(|w| shapes.near.contains_key(w) && !on_rim.contains(w))
        .collect();
    let stops = |v: usize| {
        let near = &shapes.near[&v];
        near.len() != 2 || breaks[v] || leaving.at(v).any(|w| !near.contains(&w))
    };
    let mut starts: Vec<usize> = shapes.near.keys().copied().collect();
    starts.sort_by_key(|&v| (!stops(v), v));

    let (mut seen, mut chains) = (HashSet::new(), Vec::new());
    for start in starts {
        for second in shapes.at(start) {
            if !seen.insert(key(start, second)) {
                continue;
            }
            let mut points = vec![start, second];
            let (mut before, mut at) = (start, second);
            while !stops(at) && at != start {
                let Some(next) = shapes.at(at).find(|&w| w != before) else {
                    break;
                };
                seen.insert(key(at, next));
                points.push(next);
                (before, at) = (at, next);
            }
            let on_the_rim = steps(&points, false)
                .iter()
                .all(|&(a, b)| rim_edges.has(a, b));
            let closed = points.len() > 2 && at == start && !stops(start);
            if closed {
                points.pop();
            }
            let wall = points.len() >= 4
                && points[1..points.len() - 1]
                    .iter()
                    .all(|v| beside.contains(v));
            chains.push(Chain {
                points,
                closed,
                opening: on_the_rim || wall,
            });
        }
    }
    chains
}
