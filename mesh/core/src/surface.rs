/* BLOCK_HEADER_BEGIN =======================================================================
File    : surface.rs
Updated : 2026-12-31

# Description
Places on a surface made of triangles: the nearest one to a point, and the first one along a line of
sight.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, HashMap};

use parry3d_f64::partitioning::{Bvh, BvhNode};
use parry3d_f64::query::{PointQuery, Ray};

use modelique_core::formats::{self, measured_triangles};

use crate::boxes::{bounds, span, tree};
use crate::mesh::key;
use crate::vec3::*;

// ================================================================================
/// A place on a surface that goes along when its points move: the corners of a
/// triangle, and how much of each.
// ================================================================================
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    // ------------------------------------------------------------
    /// The corners of the triangle.
    // ------------------------------------------------------------
    pub corners: [usize; 3],

    // ------------------------------------------------------------
    /// How much of each corner is in the place.
    // ------------------------------------------------------------
    pub parts: V3,
}

impl Spot {
    // ------------------------------------------------------------
    /// Where it is, or how it moves, given that of all points.
    // ------------------------------------------------------------
    pub fn of(&self, all: &[V3]) -> V3 {
        (0..3).fold(ZERO, |sum, k| {
            add(sum, scale(all[self.corners[k]], self.parts[k]))
        })
    }

    // ------------------------------------------------------------
    /// At a point.
    // ------------------------------------------------------------
    pub fn at(v: usize) -> Spot {
        Spot {
            corners: [v; 3],
            parts: [1.0, 0.0, 0.0],
        }
    }

    // ------------------------------------------------------------
    /// Where the surface looks there.
    // ------------------------------------------------------------
    pub fn normal(&self, co: &[V3]) -> V3 {
        let [a, b, c] = self.corners.map(|v| co[v]);
        unit(cross(sub(b, a), sub(c, a)))
    }
}

struct Triangle {
    corners: [usize; 3],
    at: [V3; 3],
    normal: V3,
}

// ============================================================
/// A place found on a surface.
// ============================================================
#[derive(Clone, Copy)]
pub struct Hit {
    // ------------------------------------------------------------
    /// Where it is.
    // ------------------------------------------------------------
    pub place: V3,

    // ------------------------------------------------------------
    /// Where the surface looks there.
    // ------------------------------------------------------------
    pub normal: V3,

    // ------------------------------------------------------------
    /// How far two places are apart.
    // ------------------------------------------------------------
    pub distance: f64,

    // ------------------------------------------------------------
    /// The same place by its triangle.
    // ------------------------------------------------------------
    pub spot: Spot,
}

// ======================================================================
/// Triangles, arranged so that places on them are found quickly.
// ======================================================================
pub struct Surface {
    triangles: Vec<Triangle>,
    tree: Bvh,
    /// How far a place that looks the same way as the point is searched for.
    reach: f64,
}

/// How many places are looked at to see whether they lie on a surface.
const SAMPLES: usize = 1000;

impl Surface {
    // ----------------------------------------------------------------------
    /// Whether at least half of these places are nearer to it than that.
    // ----------------------------------------------------------------------
    pub fn carries(&self, places: &[V3], within: f64) -> bool {
        let some = places.iter().step_by(places.len().div_ceil(SAMPLES).max(1));
        let near: Vec<bool> = some.map(|&p| self.hit(p, ZERO).distance < within).collect();
        2 * near.iter().filter(|near| **near).count() >= near.len()
    }

    // ------------------------------------------------------------
    /// Of these.
    // ------------------------------------------------------------
    pub fn new(co: &[V3], triangles: impl Iterator<Item = [usize; 3]>, reach: f64) -> Surface {
        let triangles: Vec<Triangle> = triangles
            .map(|corners| (corners, corners.map(|v| co[v])))
            .map(|(corners, at)| Triangle {
                corners,
                at,
                normal: cross(sub(at[1], at[0]), sub(at[2], at[0])),
            })
            .filter(|t| norm(t.normal) > 0.0)
            .map(|t| Triangle {
                normal: unit(t.normal),
                ..t
            })
            .collect();
        // A flat box has no inside, so rounding must not close it.
        let tree = tree(
            triangles
                .iter()
                .map(|t| span(&[0, 1, 2], &t.at, reach * 1e-9)),
        );
        Surface {
            triangles,
            tree,
            reach,
        }
    }

    // --------------------------------------------------------------------------------
    /// The nearest place on a side that looks the same way, or the nearest
    /// place at all.
    // --------------------------------------------------------------------------------
    pub fn hit(&self, point: V3, normal: V3) -> Hit {
        let nowhere = Spot {
            corners: [0; 3],
            parts: ZERO,
        };
        self.alike(point, normal)
            .or_else(|| self.nearest(point, normal, f64::MIN, f64::MAX))
            .unwrap_or(Hit {
                place: point,
                normal,
                distance: 0.0,
                spot: nowhere,
            })
    }

    // --------------------------------------------------------------------------------
    /// The nearest place on a side that looks the same way, if there is one
    /// within reach.
    // --------------------------------------------------------------------------------
    pub fn alike(&self, point: V3, normal: V3) -> Option<Hit> {
        self.nearest(point, normal, 0.3, self.reach)
    }

    // --------------------------------------------------------------------------------
    /// The first place that a line of sight meets, whichever way the surface
    /// looks there.
    // --------------------------------------------------------------------------------
    pub fn seen(&self, from: V3, way: V3) -> Option<Hit> {
        let way = unit(way);
        let ray = Ray::new(from.into(), way.into());
        let meets = |i: u32, _| meets(&self.triangles[i as usize].at, from, way);
        let (i, (distance, parts)) =
            self.tree
                .find_best(f64::MAX, |node, most| node.cast_ray(&ray, most), meets)?;
        let Triangle {
            corners, normal, ..
        } = self.triangles[i as usize];
        Some(Hit {
            place: add(from, scale(way, distance)),
            normal,
            distance,
            spot: Spot { corners, parts },
        })
    }

    /// Where triangles meet they are equally near; the one that looks most like the point counts.
    fn nearest(&self, point: V3, normal: V3, facing: f64, reach: f64) -> Option<Hit> {
        let hit = |i: u32| {
            let &Triangle {
                corners,
                at,
                normal: own,
            } = &self.triangles[i as usize];
            let looks = dot(own, normal);
            (looks > facing).then(|| {
                let (place, parts) = nearest_on(&at, point);
                let spot = Spot { corners, parts };
                (
                    Hit {
                        place,
                        normal: own,
                        distance: distance(place, point),
                        spot,
                    },
                    looks,
                )
            })
        };
        let away = |node: &BvhNode, _| node.aabb().distance_to_local_point(point.into(), true);
        let (_, least) = self
            .tree
            .find_best(reach, away, |i, _| hit(i).map(|(hit, _)| hit.distance))?;
        let within = least + self.reach * 1e-6;
        let near = bounds((point.map(|x| x - within), point.map(|x| x + within)));
        let near = self
            .tree
            .intersect_aabb(&near)
            .filter_map(|i| Some((i, hit(i)?)));
        // Of those that look alike too, the first one counts, in whatever order the tree has them.
        let better = |(i, (_, looks)): &(u32, (Hit, f64)), (j, (_, before)): &(u32, (Hit, f64))| {
            looks > before || (looks == before && i < j)
        };
        near.filter(|(_, (hit, _))| hit.distance <= within)
            .reduce(|best, next| if better(&next, &best) { next } else { best })
            .map(|(_, (hit, _))| hit)
    }
}

/// How far along a line of sight a triangle is met, and how much of each corner is in the place.
fn meets(&[a, b, c]: &[V3; 3], from: V3, way: V3) -> Option<(f64, V3)> {
    let (one, two, off) = (sub(b, a), sub(c, a), sub(from, a));
    let (side, turned) = (cross(way, two), cross(off, one));
    let whole = dot(one, side);
    if whole == 0.0 {
        return None;
    }
    let (u, v, distance) = (
        dot(off, side) / whole,
        dot(way, turned) / whole,
        dot(two, turned) / whole,
    );
    let inside = u >= -1e-9 && v >= -1e-9 && u + v <= 1.0 + 1e-9 && distance >= 0.0;
    inside.then_some((distance, [1.0 - u - v, u, v]))
}

/// The place on a triangle nearest to a point, and how much of each corner is in it.
fn nearest_on(&[a, b, c]: &[V3; 3], p: V3) -> (V3, V3) {
    let (ab, ac, ap) = (sub(b, a), sub(c, a), sub(p, a));
    let (d1, d2) = (dot(ab, ap), dot(ac, ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, [1.0, 0.0, 0.0]);
    }
    let bp = sub(p, b);
    let (d3, d4) = (dot(ab, bp), dot(ac, bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (b, [0.0, 1.0, 0.0]);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let along = d1 / (d1 - d3);
        return (add(a, scale(ab, along)), [1.0 - along, along, 0.0]);
    }
    let cp = sub(p, c);
    let (d5, d6) = (dot(ab, cp), dot(ac, cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (c, [0.0, 0.0, 1.0]);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let along = d2 / (d2 - d6);
        return (add(a, scale(ac, along)), [1.0 - along, 0.0, along]);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 >= d3 && d5 >= d6 {
        let along = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return (add(b, scale(sub(c, b), along)), [0.0, 1.0 - along, along]);
    }
    let whole = va + vb + vc;
    let (v, w) = (vb / whole, vc / whole);
    (add(a, add(scale(ab, v), scale(ac, w))), [1.0 - v - w, v, w])
}

// ------------------------------------------------------------
/// Twice the area of each triangle.
// ------------------------------------------------------------
pub fn areas(co: &[V3], triangles: &[[usize; 3]]) -> Vec<f64> {
    triangles
        .iter()
        .map(|&[a, b, c]| norm(cross(sub(co[b], co[a]), sub(co[c], co[a]))))
        .collect()
}

// --------------------------------------------------------------------------------
/// Places spread over triangles, evenly within each, and with as many on each
/// as its share of all shares. With the areas as shares they are spread evenly
/// over the surface.
// --------------------------------------------------------------------------------
pub fn samples(triangles: &[[usize; 3]], shares: &[f64], count: usize) -> Vec<Spot> {
    let whole: f64 = shares.iter().sum();
    let (mut out, mut passed) = (Vec::with_capacity(count), 0.0);
    for (corners, &own) in triangles.iter().zip(shares) {
        while passed + own > whole * (out.len() as f64 + 0.5) / count as f64 {
            // How far into the triangle it is says where in it the place is.
            let within = (whole * (out.len() as f64 + 0.5) / count as f64 - passed) / own;
            let (a, b) = (within.sqrt(), (out.len() as f64 * 0.618_034).fract());
            out.push(Spot {
                corners: *corners,
                parts: [1.0 - a, a * (1.0 - b), a * b],
            });
        }
        passed += own;
    }
    out
}

// --------------------------------------------------------------------------------
/// Cells: how far beside the end of a surface a point may be and still belong
/// to it.
// --------------------------------------------------------------------------------
pub const BEYOND: f64 = 0.05;

// ================================================================================
/// How the triangles of a surface go on from each other. Corners at the same
/// place count as one, so that split normals or UV seams do not end it.
// ================================================================================
pub struct Joined {
    // ------------------------------------------------------------
    /// The corners of each triangle.
    // ------------------------------------------------------------
    pub triangles: Vec<[usize; 3]>,

    // ------------------------------------------------------------
    /// For each point the first one at the same place.
    // ------------------------------------------------------------
    pub first: Vec<usize>,
    /// The triangles around each first point lie in `around`, from where `starts` says for it to where it says for the
    /// next one.
    starts: Vec<u32>,
    around: Vec<u32>,
}

impl Joined {
    // ----------------------------------------------------------------------
    /// Corners also count as one where they are off by a small part of a
    /// `cell`.
    // ----------------------------------------------------------------------
    pub fn new(co: &[V3], triangles: Vec<[usize; 3]>, cell: f64) -> Joined {
        let mut at: HashMap<[i64; 3], usize> = HashMap::with_capacity(co.len());
        let place = |p: &V3| p.map(|x| (x / cell * 1e4).round() as i64);
        let first: Vec<usize> = co
            .iter()
            .enumerate()
            .map(|(v, p)| *at.entry(place(p)).or_insert(v))
            .collect();
        drop(at);
        // How many there are around each, then where those of each end, then each put before the ones that are there.
        let mut starts = vec![0u32; co.len() + 1];
        triangles
            .as_flattened()
            .iter()
            .for_each(|&v| starts[first[v]] += 1);
        let mut passed = 0;
        for start in &mut starts {
            passed += *start;
            *start = passed;
        }
        let mut around = vec![0u32; 3 * triangles.len()];
        for (t, corners) in triangles.iter().enumerate().rev() {
            for &v in corners.iter().rev() {
                starts[first[v]] -= 1;
                around[starts[first[v]] as usize] = t as u32;
            }
        }
        Joined {
            triangles,
            first,
            starts,
            around,
        }
    }

    fn around(&self, v: usize) -> impl Iterator<Item = usize> {
        let v = self.first[v];
        self.around[self.starts[v] as usize..self.starts[v + 1] as usize]
            .iter()
            .map(|&t| t as usize)
    }

    fn sides(&self, corners: [usize; 3]) -> [(usize, usize); 3] {
        let corners = corners.map(|v| self.first[v]);
        [0, 1, 2].map(|k| (corners[k], corners[(k + 1) % 3]))
    }

    // ------------------------------------------------------------
    /// The number of the triangle with these corners.
    // ------------------------------------------------------------
    pub fn number(&self, corners: [usize; 3]) -> Option<usize> {
        self.around(corners[0])
            .find(|&t| self.triangles[t] == corners)
    }

    // --------------------------------------------------------------------------------
    /// The triangles that go on from this one at its sides and are wound the
    /// same way.
    // --------------------------------------------------------------------------------
    pub fn beside(&self, t: usize) -> impl Iterator<Item = usize> {
        let across = |(a, b)| {
            self.around(a)
                .find(|&t| self.sides(self.triangles[t]).contains(&(b, a)))
        };
        self.sides(self.triangles[t]).into_iter().filter_map(across)
    }

    /// Whether only one triangle has the side between these points.
    fn ends(&self, a: usize, b: usize) -> bool {
        let side = key(self.first[a], self.first[b]);
        let mut of = self.around(a).filter(|&t| {
            self.sides(self.triangles[t])
                .iter()
                .any(|&(a, b)| key(a, b) == side)
        });
        of.next().is_some() && of.next().is_none()
    }

    // --------------------------------------------------------------------------------
    /// How far beside the surface a point is, where it is past an end of it;
    /// the place nearest to it says nothing about it then.
    // --------------------------------------------------------------------------------
    pub fn past(&self, point: V3, nearest: &Hit) -> f64 {
        let Spot { corners, parts } = nearest.spot;
        let on_end =
            |k: usize| parts[k] < 1e-9 && self.ends(corners[(k + 1) % 3], corners[(k + 2) % 3]);
        let way = sub(nearest.place, point);
        if (0..3).any(on_end) {
            norm(sub(way, scale(nearest.normal, dot(way, nearest.normal))))
        } else {
            0.0
        }
    }
}

// --------------------------------------------------------------------------------
/// Which connected piece each triangle belongs to, 0 for the one with the
/// largest area. Points at the same place count as one, so that split normals
/// or UV seams do not cut a piece apart.
// --------------------------------------------------------------------------------
pub fn pieces(co: &[V3], triangles: &[[usize; 3]]) -> Vec<usize> {
    let (mut low, mut high) = ([f64::MAX; 3], [f64::MIN; 3]);
    for p in triangles.as_flattened().iter().map(|&v| co[v]) {
        for k in 0..3 {
            (low[k], high[k]) = (low[k].min(p[k]), high[k].max(p[k]));
        }
    }
    let long = distance(low, high);
    let place = |p: &V3| sub(*p, low).map(|x| (x / long * 1e6).round_ties_even() as i64);
    let mut first_at = HashMap::new();
    let mut parent: Vec<usize> = co
        .iter()
        .enumerate()
        .map(|(v, p)| *first_at.entry(place(p)).or_insert(v))
        .collect();
    fn root(parent: &mut [usize], mut v: usize) -> usize {
        while parent[v] != v {
            parent[v] = parent[parent[v]];
            v = parent[v];
        }
        v
    }
    for &[a, b, c] in triangles {
        let a = root(&mut parent, a);
        for v in [b, c] {
            let v = root(&mut parent, v);
            parent[v] = a;
        }
    }
    let piece: Vec<usize> = triangles
        .iter()
        .map(|triangle| root(&mut parent, triangle[0]))
        .collect();
    let mut sizes = BTreeMap::new();
    for (&[a, b, c], &name) in triangles.iter().zip(&piece) {
        *sizes.entry(name).or_insert(0.0) += norm(cross(sub(co[b], co[a]), sub(co[c], co[a])));
    }
    let mut order: Vec<(usize, f64)> = sizes.into_iter().collect();
    order.sort_by(|a, b| b.1.total_cmp(&a.1));
    let rank: HashMap<usize, usize> = order
        .iter()
        .enumerate()
        .map(|(rank, (name, _))| (*name, rank))
        .collect();
    piece.iter().map(|name| rank[name]).collect()
}

// ----------------------------------------------------------------------
/// A face of the mesh as triangles of its points, cut as
/// `measured_triangles` of the formats does.
// ----------------------------------------------------------------------
pub fn triangles(co: &[V3], face: &[usize]) -> Vec<[usize; 3]> {
    let cut = measured_triangles(co, face).into_iter();
    cut.map(|corners| corners.map(|k| face[k])).collect()
}

// --------------------------------------------------------------------------------
/// A face of a model that the mesh is compared with, as triangles of its
/// points: a quad is cut as it is shown, and as the faces of a file are; a
/// larger face as one of the mesh, so from its first corner where it can be.
// --------------------------------------------------------------------------------
pub fn source_triangles(co: &[V3], face: &[u32]) -> Vec<[usize; 3]> {
    if face.len() > 4 {
        let face: Vec<usize> = face.iter().map(|&v| v as usize).collect();
        return triangles(co, &face);
    }

    let cut = formats::triangles(co, face).into_iter();
    cut.map(|corners| corners.map(|k| face[k] as usize))
        .collect()
}
