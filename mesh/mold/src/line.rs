/* BLOCK_HEADER_BEGIN =======================================================================
File    : line.rs
Updated : 2026-12-31

# Description
The line in the middle: where the plane there cuts the surface, and the way along it from one place
to another.
========================================================================= BLOCK_HEADER_END */

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap};

use modelique_mesh::surface::Spot;
use modelique_mesh::vec3::*;

use crate::middle::Frame;

// Units between the places that the line is looked at.
pub(crate) const STEP: f64 = 0.006;
// Units: how wide a gap may be that the way goes over, and how many times its width that counts.
const JUMP: (f64, f64) = (0.08, 5.0);
// Units around the picked places that the line is looked at, or as far as the furthest two of them
// are apart.
const AROUND: f64 = 1.5;

// A place in the plane: how far to the front and how far up, in units.
pub(crate) type Flat = [f64; 2];

pub(crate) fn minus(a: Flat, b: Flat) -> Flat {
    [a[0] - b[0], a[1] - b[1]]
}

pub(crate) fn times(a: Flat, b: Flat) -> f64 {
    a[0] * b[0] + a[1] * b[1]
}

pub(crate) fn apart(a: Flat, b: Flat) -> f64 {
    let d = minus(a, b);
    d[0].hypot(d[1])
}

// The way straight to the front of the line from a to b.
pub(crate) fn ahead(a: Flat, b: Flat) -> Flat {
    let d = minus(b, a);
    let long = d[0].hypot(d[1]).max(1e-12);
    let way = [-d[1] / long, d[0] / long];
    if way[0] < 0.0 {
        [-way[0], -way[1]]
    } else {
        way
    }
}

#[derive(Clone, Copy)]
pub(crate) struct Station {
    pub(crate) at: Flat,
    pub(crate) spot: Spot,
}

struct Node {
    station: Station,
    // Which cut through a triangle it is on.
    cut: usize,
}

pub(crate) struct Line {
    nodes: Vec<Node>,
    // The nodes in each square as wide as a jump.
    squares: HashMap<[i64; 2], Vec<usize>>,
}

fn square(at: Flat) -> [i64; 2] {
    at.map(|x| (x / JUMP.0).floor() as i64)
}

// A share of the way from one place in a triangle to another.
fn between(a: &Station, b: &Station, share: f64) -> Station {
    let parts = add(scale(a.spot.parts, 1.0 - share), scale(b.spot.parts, share));
    let at = [0, 1].map(|k| a.at[k] + (b.at[k] - a.at[k]) * share);
    Station {
        at,
        spot: Spot {
            corners: a.spot.corners,
            parts,
        },
    }
}

impl Line {
    // Cut the triangles, but look only around the given places.
    pub(crate) fn new(frame: &Frame, co: &[V3], triangles: &[[usize; 3]], around: &[V3]) -> Line {
        let flat = |p: V3| {
            [
                dot(frame.front, p) / frame.unit,
                dot(frame.up, p) / frame.unit,
            ]
        };
        let around: Vec<Flat> = around.iter().map(|&p| flat(p)).collect();
        let pairs = around
            .iter()
            .flat_map(|&a| around.iter().map(move |&b| apart(a, b)));
        let reach = pairs.fold(AROUND, f64::max);
        // A point as good as in the plane is in it.
        let side = |p: V3| {
            Some(frame.side(p))
                .filter(|side| side.abs() > 1e-7 * frame.unit)
                .unwrap_or(0.0)
        };
        let sides: Vec<f64> = co.iter().map(|&p| side(p)).collect();
        // An edge in the plane belongs to the faces on one of its sides. A half has faces on one
        // side only.
        let cuts = |over: &dyn Fn(f64) -> bool| {
            let cut = |corners: &[usize; 3]| {
                let crossing = |k: usize| {
                    let (i, j) = (k, (k + 1) % 3);
                    let (a, b) = (sides[corners[i]], sides[corners[j]]);
                    (over(a) != over(b)).then(|| {
                        let mut parts = ZERO;
                        parts[j] = a / (a - b);
                        parts[i] = 1.0 - parts[j];
                        let spot = Spot {
                            corners: *corners,
                            parts,
                        };
                        Station {
                            at: flat(spot.of(co)),
                            spot,
                        }
                    })
                };
                let mut found = (0..3).filter_map(crossing);
                Some([found.next()?, found.next()?])
            };
            let near = |cut: &[Station; 2]| {
                let middle = between(&cut[0], &cut[1], 0.5).at;
                around.iter().any(|&place| apart(place, middle) < reach)
            };
            triangles
                .iter()
                .filter_map(cut)
                .filter(near)
                .collect::<Vec<_>>()
        };
        let long = |cuts: &[[Station; 2]]| cuts.iter().map(|[a, b]| apart(a.at, b.at)).sum::<f64>();
        let (one, other) = (cuts(&|side| side >= 0.0), cuts(&|side| side > 0.0));
        let cuts = if long(&other) > long(&one) {
            other
        } else {
            one
        };

        let mut line = Line {
            nodes: Vec::new(),
            squares: HashMap::new(),
        };
        for (cut, [a, b]) in cuts.iter().enumerate() {
            let count = (apart(a.at, b.at) / STEP).ceil().max(1.0) as usize;
            for k in 0..=count {
                let station = between(a, b, k as f64 / count as f64);
                line.squares
                    .entry(square(station.at))
                    .or_default()
                    .push(line.nodes.len());
                line.nodes.push(Node { station, cut });
            }
        }
        line
    }

    fn around(&self, at: Flat) -> impl Iterator<Item = usize> + '_ {
        let [x, y] = square(at);
        let near = (0..9).filter_map(move |k| self.squares.get(&[x + k % 3 - 1, y + k / 3 - 1]));
        near.flatten().copied()
    }

    // The place on it nearest to another, and how far that is.
    pub(crate) fn nearest(&self, at: Flat) -> Option<(usize, f64)> {
        let away = self
            .nodes
            .iter()
            .enumerate()
            .map(|(i, node)| (i, apart(node.station.at, at)));
        away.min_by(|a, b| a.1.total_cmp(&b.1))
    }

    pub(crate) fn station(&self, node: usize) -> Station {
        self.nodes[node].station
    }

    // The place furthest out that way, of those no further from one than `reach`.
    pub(crate) fn far(&self, from: Flat, reach: f64, way: Flat) -> Option<usize> {
        let near =
            (0..self.nodes.len()).filter(|&i| apart(self.nodes[i].station.at, from) <= reach);
        near.max_by(|&i, &j| {
            times(self.nodes[i].station.at, way).total_cmp(&times(self.nodes[j].station.at, way))
        })
    }

    // The shortest way along the line from one place to another, in even steps. Going over a gap
    // counts as much more than its width, so the way goes over one where the line ends or runs into
    // a narrow fold, and nowhere else.
    pub(crate) fn way(&self, from: usize, to: usize) -> Option<Vec<Station>> {
        let mut far = vec![f64::MAX; self.nodes.len()];
        let mut before = vec![usize::MAX; self.nodes.len()];
        // Lengths are compared as whole numbers of a tiny step.
        let whole = |long: f64| (long * 1e9) as u64;
        let mut todo = BinaryHeap::from([Reverse((0, from))]);
        far[from] = 0.0;
        while let Some(Reverse((long, i))) = todo.pop() {
            if i == to {
                break;
            }
            if long > whole(far[i]) {
                continue;
            }
            let node = &self.nodes[i];
            for j in self.around(node.station.at) {
                let other = &self.nodes[j];
                let wide = apart(node.station.at, other.station.at);
                let counts = if node.cut == other.cut {
                    wide
                } else {
                    wide * JUMP.1
                };
                if (wide <= JUMP.0 || node.cut == other.cut) && far[i] + counts < far[j] {
                    (far[j], before[j]) = (far[i] + counts, i);
                    todo.push(Reverse((whole(far[j]), j)));
                }
            }
        }
        if far[to] == f64::MAX {
            return None;
        }
        let mut nodes = vec![to];
        while let Some(&last) = nodes.last().filter(|&&last| last != from) {
            nodes.push(before[last]);
        }
        nodes.reverse();
        let mut out = vec![self.station(from)];
        let mut left = STEP;
        for pair in nodes.windows(2) {
            let [a, b] = [&self.nodes[pair[0]], &self.nodes[pair[1]]];
            let long = apart(a.station.at, b.station.at);
            let mut passed = 0.0;
            while long - passed >= left {
                passed += left;
                left = STEP;
                let share = passed / long;
                // Over a gap there is no place in between.
                let share = if a.cut == b.cut { share } else { share.round() };
                out.push(if share == 1.0 {
                    b.station
                } else {
                    between(&a.station, &b.station, share)
                });
            }
            left -= long - passed;
        }
        out.push(self.station(to));
        Some(out)
    }
}
