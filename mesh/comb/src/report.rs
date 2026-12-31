/* BLOCK_HEADER_BEGIN =======================================================================
File    : report.rs
Updated : 2026-12-31

# Description
What is off in one state of the points. Used to report and to paint, never to solve.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, BTreeSet};

use modelique_mesh::faces::{CROSSED, Faults, LAPPED, Worse};
use modelique_mesh::marks::{Color, Marks};
use modelique_mesh::mesh::{key, steps};
use modelique_mesh::vec3::*;
use modelique_mesh::working::Working;

use crate::area::Area;
use crate::curve::{Fit, Rows, differences, spline, trust};
use crate::reference::REACH;

pub(crate) const LEGEND: &str = "\
    red dot: sideways bend | orange face: pressed flat | green face: folded | black face: turned over | \
    white edge: runs through its own piece | gray edge: runs through another piece | \
    magenta dot: turns back | purple dot: over half a cell from its shape | yellow edge: uneven cell length | \
    cyan edge: uneven band width | blue face: looks off its curve";
// Bends and face directions are compared with a curve of at most this many control points, so without waves.
const CONTROLS: usize = 5;
const ROUNDS: usize = 16;
// How often a size is averaged with the ones before and after it to say what it should be.
const PASSES: usize = 3;

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Kind {
    Bend,
    Length,
    Width,
    Face,
}

pub(crate) const KINDS: [Kind; 4] = [Kind::Bend, Kind::Length, Kind::Width, Kind::Face];

impl Kind {
    fn limit(self) -> f64 {
        [20.0, 12.0, 12.0, 10.0][self as usize]
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Kind::Bend => "sideways bend over 20 deg",
            Kind::Length => "cell length over 12% uneven",
            Kind::Width => "band width over 12% uneven",
            Kind::Face => "face direction over 10 deg off",
        }
    }
}

// A place that is off: how far, and its points. For a face they are listed around it.
pub(crate) struct Off {
    pub(crate) amount: f64,
    pub(crate) points: Vec<usize>,
}

pub(crate) struct Report {
    // Per kind, the worst first.
    off: [Vec<Off>; 4],
    pub(crate) turned: Vec<usize>,
    pub(crate) faults: Faults,
    // The shortest edge as a part of the usual one, where there is an edge.
    pub(crate) shortest: Option<f64>,
    // Per moving point, how many cells it is from its shape.
    apart: Vec<(usize, f64)>,
    pub(crate) farthest: (usize, f64),
    // How many points are too far from the source to belong there, and how many are so far past where it ends.
    strangers: usize,
    beside: usize,
    ahead: bool,
}

impl Report {
    pub(crate) fn new(area: &Area, co: &[V3]) -> Report {
        let mesh = &area.working.mesh;
        let normal = mesh.normals(co);
        let mut off: [BTreeMap<Vec<usize>, Off>; 4] = Default::default();
        let mut judge = |kind: Kind, closed: bool, places: Vec<Vec<usize>>, values: Vec<V3>| {
            for (points, amount) in places.into_iter().zip(deviations(kind, &values, closed)) {
                let spot = if kind == Kind::Bend {
                    points[1..2].to_vec()
                } else {
                    points
                };
                let mut place = spot.clone();
                place.sort_unstable();
                let known = off[kind as usize]
                    .get(&place)
                    .map_or(0.0, |found| found.amount);
                if amount > kind.limit().max(known) {
                    off[kind as usize].insert(
                        place,
                        Off {
                            amount,
                            points: spot,
                        },
                    );
                }
            }
        };
        let touches = |points: &[usize]| points.iter().any(|&v| area.moving[v]);

        let mut turned = Vec::new();
        for run in &area.flow.lines {
            let n = run.items.len();
            let middles = if run.closed { 0..n } else { 1..n - 1 };
            let threes: Vec<Vec<usize>> = middles
                .map(|i| {
                    vec![
                        run.items[(i + n - 1) % n],
                        run.items[i],
                        run.items[(i + 1) % n],
                    ]
                })
                .collect();
            for three in &threes {
                let (a, b, c) = (co[three[0]], co[three[1]], co[three[2]]);
                if area.moving[three[1]] && dot(sub(b, a), sub(c, b)) < 0.0 {
                    turned.push(three[1]);
                }
            }
            let bends = threes
                .iter()
                .map(|t| [bend(co, &normal, t), 0.0, 0.0])
                .collect();
            judge(Kind::Bend, run.closed, threes, bends);
            let cells = steps(&run.items, run.closed);
            judge(
                Kind::Length,
                run.closed,
                cells.iter().map(|&(a, b)| vec![a, b]).collect(),
                sizes(co, &cells),
            );
        }
        for band in area.flow.bands.iter().filter(|band| band.items.len() > 1) {
            let rungs = band.items.iter().map(|&(a, b)| vec![a, b]).collect();
            judge(Kind::Width, band.closed, rungs, sizes(co, &band.items));
            let faces: Vec<Vec<usize>> = steps(&band.items, band.closed)
                .into_iter()
                .map(|(one, two)| vec![one.0, one.1, two.1, two.0])
                .collect();
            let looks = faces
                .iter()
                .map(|f| unit(cross(sub(co[f[2]], co[f[0]]), sub(co[f[3]], co[f[1]]))))
                .collect();
            judge(Kind::Face, band.closed, faces, looks);
        }
        turned.sort_unstable();
        turned.dedup();

        let inside = mesh
            .edges
            .iter()
            .filter(|&&(a, b)| area.moving[a] && area.moving[b]);
        let lengths: Vec<f64> = inside.map(|&(a, b)| distance(co[a], co[b])).collect();
        let shortest = lengths
            .iter()
            .copied()
            .reduce(f64::min)
            .map(|shortest| shortest / median(&lengths));
        let apart: Vec<(usize, f64)> = (0..mesh.count)
            .filter(|&v| area.moving[v])
            .map(|v| (v, area.reference.apart(v, co[v], normal[v]) / area.size[v]))
            .collect();
        let farthest = apart
            .iter()
            .copied()
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .unwrap_or_default();
        let strangers = area.reference.strangers(&apart);
        let off = off.map(|found| {
            let mut found: Vec<Off> = found
                .into_values()
                .filter(|off| touches(&off.points))
                .collect();
            found.sort_by(|a, b| b.amount.total_cmp(&a.amount));
            found
        });
        let (ahead, beside) = (area.reference.ahead, area.reference.beside());
        let faults = Faults::new(mesh, co, &area.moving);
        Report {
            off,
            turned,
            faults,
            shortest,
            apart,
            farthest,
            strangers,
            beside,
            ahead,
        }
    }

    pub(crate) fn off(&self, kind: Kind) -> &[Off] {
        &self.off[kind as usize]
    }

    // What to look at first where the source is not where the points are.
    pub(crate) fn advice(&self) -> Vec<String> {
        if self.ahead {
            let why = "the mesh does not lie on the source yet, so it is held on its own shape";
            return vec![format!(
                "{why}; put it there first if it shall look like the source"
            )];
        }
        let all = self.apart.len();
        let beside = (self.beside > 0).then(|| {
            format!(
                "{} of {all} points are more than {REACH} cells past where the source ends, so they are held on their \
                 own shape",
                self.beside
            )
        });
        let strangers = (self.strangers > 0).then(|| {
            format!(
                "{} of {all} points are more than {REACH} cells from the source they are held on. A few do not matter; \
                 if it is a whole part, the source may not have it, so name it with --loose",
                self.strangers
            )
        });
        beside.into_iter().chain(strangers).collect()
    }

    // The points of the places farthest off.
    pub(crate) fn worst(&self, kind: Kind, count: usize) -> Vec<usize> {
        let mut out = Vec::new();
        for &v in self.off(kind).iter().flat_map(|off| &off.points) {
            if out.len() < count && !out.contains(&v) {
                out.push(v);
            }
        }
        out
    }

    pub(crate) fn marks(&self) -> Marks {
        const COLORS: [(Kind, Color); 3] = [
            (Kind::Length, [250, 215, 30]),
            (Kind::Width, [40, 215, 230]),
            (Kind::Face, [70, 120, 255]),
        ];
        let (mut edges, mut dots) = (BTreeMap::new(), BTreeMap::new());
        for (kind, color) in COLORS {
            for off in self.off(kind) {
                for (a, b) in steps(&off.points, kind == Kind::Face) {
                    edges.insert(key(a, b), color);
                }
            }
        }
        for corner in &self.faults.flat {
            for (a, b) in steps(
                &[corner.at, corner.after, corner.across, corner.before],
                true,
            ) {
                edges.insert(key(a, b), [255, 140, 0]);
            }
        }
        for fold in &self.faults.folded {
            edges.extend(
                steps(&fold.quad, true)
                    .into_iter()
                    .map(|(a, b)| (key(a, b), [60, 200, 60])),
            );
        }
        for face in &self.faults.over {
            edges.extend(
                steps(face, true)
                    .into_iter()
                    .map(|(a, b)| (key(a, b), [0, 0, 0])),
            );
        }
        edges.extend(
            self.faults
                .lapped
                .iter()
                .map(|&edge| (edge, [130, 130, 130])),
        );
        edges.extend(
            self.faults
                .crossed
                .iter()
                .map(|&edge| (edge, [255, 255, 255])),
        );
        dots.extend(
            self.apart
                .iter()
                .filter(|(_, cells)| *cells > 0.5)
                .map(|&(v, _)| (v, [150, 70, 220])),
        );
        dots.extend(
            self.off(Kind::Bend)
                .iter()
                .map(|off| (off.points[0], [230, 30, 30])),
        );
        dots.extend(self.turned.iter().map(|&v| (v, [240, 40, 200])));
        Marks {
            edges: edges
                .into_iter()
                .map(|((a, b), color)| (a, b, color))
                .collect(),
            dots: dots.into_iter().collect(),
            ..Marks::default()
        }
    }
}

// How far a line turns sideways at the middle of three points, as the tangent of the angle.
fn bend(co: &[V3], normal: &[V3], three: &[usize]) -> f64 {
    let (a, b, c) = (co[three[0]], co[three[1]], co[three[2]]);
    let (first, second) = (distance(a, b).max(1e-12), distance(b, c).max(1e-12));
    let side = unit(cross(normal[three[1]], sub(c, a)));
    dot(side, sub(b, a)) / first - dot(side, sub(c, b)) / second
}

// The logarithm of each length. What is shorter than a hundredth of the usual one counts as that.
fn sizes(co: &[V3], pairs: &[(usize, usize)]) -> Vec<V3> {
    let lengths: Vec<f64> = pairs.iter().map(|&(a, b)| distance(co[a], co[b])).collect();
    let least = (median(&lengths) / 100.0).max(1e-12);
    lengths
        .iter()
        .map(|length| [length.max(least).ln(), 0.0, 0.0])
        .collect()
}

// How far each value of a run is from what the run says it should be: degrees for bends and faces, percent for
// sizes. Nothing where there are too few to say.
fn deviations(kind: Kind, values: &[V3], closed: bool) -> Vec<f64> {
    if values.len() < 4 {
        return Vec::new();
    }
    let target = match kind {
        Kind::Length | Kind::Width => evened(values, closed),
        Kind::Bend | Kind::Face => stiff(values, closed),
    };
    let off = |(&value, target): (&V3, V3)| match kind {
        Kind::Face => dot(value, unit(target))
            .clamp(-1.0, 1.0)
            .acos()
            .to_degrees(),
        Kind::Bend => (value[0] - target[0]).abs().atan().to_degrees(),
        Kind::Length | Kind::Width => (value[0] - target[0]).abs().exp_m1() * 100.0,
    };
    values.iter().zip(target).map(off).collect()
}

// Each value averaged with the ones before and after it, so a lone step shows and a slow change does not.
fn evened(values: &[V3], closed: bool) -> Vec<V3> {
    let n = values.len();
    let mut out = values.to_vec();
    for _ in 0..PASSES {
        let old = out.clone();
        for i in if closed { 0..n } else { 1..n - 1 } {
            out[i] = add(
                scale(old[i], 0.5),
                scale(add(old[(i + n - 1) % n], old[(i + 1) % n]), 0.25),
            );
        }
    }
    out
}

// A stiff curve through the values on which strays count for little.
fn stiff(values: &[V3], closed: bool) -> Vec<V3> {
    let n = values.len();
    let at: Vec<f64> = (0..n)
        .map(|i| i as f64 / if closed { n } else { n - 1 } as f64)
        .collect();
    let fit = |count: usize| {
        let bends: Rows = differences(count, closed, &[1.0, -2.0, 1.0]);
        Fit::new(spline(&at, count, closed), count, &bends, 0.02, 1e-9)
    };
    let fits: Vec<Fit> = (4..=n.min(CONTROLS)).map(fit).collect();
    let mut weights = vec![1.0; n];
    let mut curve = Vec::new();
    for round in 0..ROUNDS {
        curve = fits[round.min(fits.len() - 1)].through(values, &weights);
        let off: Vec<f64> = curve
            .iter()
            .zip(values)
            .map(|(&a, &b)| distance(a, b))
            .collect();
        let cut = (2.0 * median(&off)).max(1e-4) * (3.0 - round as f64 * 0.3).max(1.0);
        weights = off.iter().map(|&off| trust(off, cut)).collect();
    }
    curve
}

// What there is more of in `now` than in `before`, with the names of some that are new. Both are faults of the same
// faces, before and after points moved.
pub(crate) fn risen(working: &Working, before: &Faults, now: &Faults) -> Vec<String> {
    const SHOWN: usize = 6;
    let points = |faults: &Faults| -> [Vec<Vec<usize>>; 5] {
        let edges = |edges: &[(usize, usize)]| edges.iter().map(|&(a, b)| vec![a, b]).collect();
        [
            faults.flat.iter().map(|corner| vec![corner.at]).collect(),
            faults
                .folded
                .iter()
                .map(|fold| fold.quad.to_vec())
                .collect(),
            faults.over.clone(),
            edges(&faults.crossed),
            edges(&faults.lapped),
        ]
    };
    let sorted = |points: &[usize]| {
        let mut points = points.to_vec();
        points.sort_unstable();
        points
    };
    let names = [
        "faces pressed flat",
        "faces folded",
        "faces turned over",
        CROSSED,
        LAPPED,
    ];
    let mut out = Vec::new();
    for ((what, before), now) in names.into_iter().zip(points(before)).zip(points(now)) {
        let old: BTreeSet<Vec<usize>> = before.iter().map(|points| sorted(points)).collect();
        let fresh = now.iter().filter(|points| !old.contains(&sorted(points)));
        let fresh: Vec<String> = fresh
            .take(SHOWN)
            .map(|points| working.names(points).join("-"))
            .collect();
        let at = if what == names[0] { "at points " } else { "" };
        let places = format!("new {at}[{}]", fresh.join(", "));
        out.extend(
            Worse::than(what, before.len(), now.len(), places).map(|worse| worse.to_string()),
        );
    }
    out
}
