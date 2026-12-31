/* BLOCK_HEADER_BEGIN =======================================================================
File    : rim.rs
Updated : 2026-12-31

# Description
The edge around an opening, and the band of surface along it.
========================================================================= BLOCK_HEADER_END */

use std::f64::consts::TAU;

use modelique_mesh::shared;
use modelique_mesh::surface::Spot;
use modelique_mesh::vec3::*;

use crate::dense::{robust, sum};
use crate::find::Form;
use crate::line::Flat;
use crate::middle::Frame;

// How many ways out from the middle of an opening its edge is looked for on.
const WAYS: usize = 72;
// Of the way to the picked places: from where to where a step is searched for, and between two
// looks.
const FROM_TO: [f64; 2] = [0.25, 1.5];
const LOOK: f64 = 0.004;
// Units: over how much of the way a step is measured, what it is at least, and what it counts at
// most.
const TREAD: f64 = 0.011;
const STEPS: [f64; 2] = [0.025, 0.15];
// What part of the highest step on the way another one is at least to count.
const CLEAR: f64 = 0.4;
// Units: what lies deeper behind the picked places counts as this deep.
const BOTTOM: f64 = 0.75;
// Of the way to the picked places: how much further out the edge may be from one way to the next,
// where the most sure step is on the other side, and how much less a step counts that is as far
// from the picked places as they are out.
const JAG: f64 = 0.12;
const OFF: f64 = 1.0;
// Units: places of the edge that are this close to its furthest one all say where its end is. Where
// an edge runs straight across there, one of them would jump from here to there with the least
// change.
const BLUNT: f64 = 0.015;
// Up to what part of the way to the edge the inside is looked at, and units: how deep it is there
// where it is open.
const HOLE: (f64, f64) = (0.6, 0.08);
// Outwards from the edge, in units: between two looks, and how far before and behind a place shows
// how it bends there.
const ALONG: f64 = 0.002;
const ARM: f64 = 0.014;
// Degrees: a bend this sharp is sure to be the end of the band. One at the far end of the band
// counts this much less.
const SHARP: f64 = 45.0;
const FURTHER: f64 = 0.3;
// Units: how much further out the band may end from one way to the next, where the most sure sign
// for it is on the other side.
const APART: f64 = 0.03;
// Units: what is on top of the surface ends where it goes down this much from one look to the next.
const CLIFF: f64 = 0.015;
// How far back from the edge, for each unit out from it and besides what a place of the edge is off
// by, something that ends there may lie to be on the surface along it. What lies deeper is where
// the surface itself goes out of sight, or something else behind that.
const BACK: f64 = 1.0;
// How many surfaces are looked at behind the first one.
const LAYERS: usize = 3;
// How many times the way out a surface that goes on under another one may go down at most.
const STEEP: f64 = 7.5;
// Of half the width of the opening: how far from the edge the bend may be, and up to where
// something on the surface hides it.
const BAND: [f64; 2] = [0.45, 1.0];
// With how many waves an even ring goes to the front and back, and units: how far off it a place
// may be.
const WAVES: usize = 5;
const UNEVEN: f64 = 0.015;

// The edge around an opening on one side.
#[derive(Clone)]
pub(crate) struct Ring {
    pub(crate) points: Vec<V3>,
    // The nearest to the middle, the furthest from it, the highest and the lowest.
    pub(crate) ends: [Spot; 4],
    // The way it is seen from, and the way to its second end and to its third one.
    pub(crate) seen: V3,
    pub(crate) across: [V3; 2],
    // Where the surface that begins at the edge first bends, on each of the same ways out. Empty
    // where nobody asked.
    pub(crate) outer: Vec<V3>,
    // What part of the inside lies deep behind the edge.
    pub(crate) open: f64,
}

impl Ring {
    pub(crate) fn center(&self, co: &[V3]) -> V3 {
        let ends = self.ends.map(|end| end.of(co));
        let along = |way: V3, a: V3, b: V3| scale(way, 0.5 * (dot(way, a) + dot(way, b)));
        let deep = median(
            &self
                .points
                .iter()
                .map(|&p| dot(p, self.seen))
                .collect::<Vec<_>>(),
        );
        add(
            add(
                along(self.across[0], ends[0], ends[1]),
                along(self.across[1], ends[2], ends[3]),
            ),
            scale(self.seen, deep),
        )
    }

    // The same on the other side of the middle.
    pub(crate) fn flipped(&self, frame: &Frame, image: impl Fn(&Spot) -> Spot) -> Ring {
        Ring {
            points: self.points.iter().map(|&p| frame.flip(p)).collect(),
            ends: self.ends.each_ref().map(image),
            seen: frame.flip_way(self.seen),
            across: self.across.map(|way| frame.flip_way(way)),
            outer: self.outer.iter().map(|&p| frame.flip(p)).collect(),
            open: self.open,
        }
    }

    // Whether a place is in the opening or on the band along its edge, as one sees it from there.
    pub(crate) fn holds(&self, co: &[V3], p: V3) -> bool {
        let line = if self.outer.is_empty() {
            &self.points
        } else {
            &self.outer
        };
        let [from, center] = [p, self.center(co)].map(|p| dot(p, self.seen));
        let [wide, high] = self.size(co);
        let flat = |q: V3| self.across.map(|way| dot(way, sub(q, p)));
        let passes = |k: usize| {
            let [a, b] = [k, (k + 1) % line.len()].map(|k| flat(line[k]));
            (a[1] > 0.0) != (b[1] > 0.0) && a[0] + (b[0] - a[0]) * a[1] / (a[1] - b[1]) > 0.0
        };
        // What is as far to the front or back as the opening is large is something else.
        (from - center).abs() < wide.max(high)
            && (0..line.len()).filter(|&k| passes(k)).count() % 2 == 1
    }

    // How wide and how high it is.
    pub(crate) fn size(&self, co: &[V3]) -> [f64; 2] {
        let ends = self.ends.map(|end| end.of(co));
        [
            dot(self.across[0], sub(ends[1], ends[0])).abs(),
            dot(self.across[1], sub(ends[3], ends[2])).abs(),
        ]
    }
}

// What one way out from the middle of an opening says about its edge.
struct Edge {
    // How much speaks for the edge at each distance.
    signs: Vec<f64>,
    // The clear steps: at which distance, and there how far out exactly, with how far it is from
    // there to its top.
    steps: Vec<(usize, (f64, f64))>,
    // What part of the inside lies deep.
    open: f64,
}

impl Edge {
    // The step at a distance, if there is one.
    fn at(&self, at: usize) -> Option<(f64, f64)> {
        self.steps
            .iter()
            .find(|step| step.0 == at)
            .map(|step| step.1)
    }
}

// A place on the edge with how deep it lies, and the way out from there.
struct Way {
    at: Flat,
    deep: f64,
    way: Flat,
}

impl Form<'_> {
    // The edge around an opening: on each way out from the middle of the picked places, the clear
    // step up nearest to where the picked places are.
    pub(crate) fn rim(&self, picks: [V3; 4], seen: V3, outer: bool) -> Result<Ring, String> {
        let unit_ = self.frame.unit;
        let across = self.frame.across(seen);
        let flat = |p: V3| [dot(p, across[0]), dot(p, across[1])];
        let [a, b, c, d] = picks.map(flat);
        let center = [(a[0] + b[0]) / 2.0, (c[1] + d[1]) / 2.0];
        let half = [(b[0] - a[0]) / 2.0, (d[1] - c[1]) / 2.0];
        if half.iter().any(|half| half.abs() < 0.01 * unit_) {
            return Err("the picked places are not around anything; pick the end nearest to the middle, the one \
                        furthest from it, the highest and the lowest"
                .into());
        }
        let level = median(&picks.map(|p| dot(p, seen)));
        let place = |at: Flat| {
            add(
                add(scale(across[0], at[0]), scale(across[1], at[1])),
                scale(seen, level),
            )
        };
        let looks = ((FROM_TO[1] - FROM_TO[0]) / LOOK) as usize;
        let ways: Vec<usize> = (0..WAYS).collect();
        let edge = |&k: &usize, out: &mut Vec<Edge>| {
            let (sin, cos) = (TAU * k as f64 / WAYS as f64).sin_cos();
            let way = [cos * half[0], sin * half[1]];
            let long = way[0].hypot(way[1]);
            let deep = |i: usize| {
                let by = FROM_TO[0] + LOOK * i as f64;
                let found = self.look(
                    place([center[0] + way[0] * by, center[1] + way[1] * by]),
                    seen,
                );
                found.map_or(-BOTTOM, |found| {
                    ((dot(found.0, seen) - level) / unit_).max(-BOTTOM)
                })
            };
            let deep: Vec<f64> = (0..looks).map(deep).collect();
            let tread = ((TREAD * unit_ / (long * LOOK)).round() as usize).clamp(2, looks / 4);
            let rise: Vec<f64> = (0..looks - tread)
                .map(|i| (deep[i + tread] - deep[i]).min(STEPS[1]))
                .collect();
            let highest = rise.iter().copied().fold(f64::MIN, f64::max);
            let at = |i: f64| FROM_TO[0] + LOOK * i;
            let by = |i: usize| at(i as f64 + tread as f64 / 2.0);
            let clear = |i: usize| {
                let beside = &rise[i.saturating_sub(tread)..(i + tread + 1).min(rise.len())];
                rise[i] >= (CLEAR * highest).max(STEPS[0])
                    && beside.iter().all(|other| *other <= rise[i])
            };
            // A sheer step is right where it is; one that slopes is taken in its middle.
            let exact = |i: usize| {
                let up = |m: &usize| (deep[m + 1] - deep[*m]).min(STEPS[1]);
                let steep = (i..i + tread)
                    .max_by(|a, b| up(a).total_cmp(&up(b)))
                    .unwrap_or(i);
                match up(&steep) > 0.5 * rise[i] {
                    true => (at(steep as f64 + 1.0), 0.0),
                    false => (by(i), tread as f64 * LOOK / 2.0),
                }
            };
            let inside = deep.iter().take(((HOLE.0 - FROM_TO[0]) / LOOK) as usize);
            let open =
                inside.clone().filter(|deep| **deep < -HOLE.1).count() as f64 / inside.len() as f64;
            let steps: Vec<_> = (0..rise.len())
                .filter(|&i| clear(i))
                .map(|i| (i, exact(i)))
                .collect();
            let mut signs = vec![0.0; looks];
            steps
                .iter()
                .for_each(|&(i, _)| signs[i + tread / 2] = 1.0 - OFF * (by(i) - 1.0).abs());
            let steps = steps
                .into_iter()
                .map(|(i, step)| (i + tread / 2, step))
                .collect();
            out.push(Edge { signs, steps, open });
        };
        let found = shared(&ways, 8, edge);
        let lacking = found.iter().filter(|edge| edge.steps.is_empty()).count();
        if lacking > WAYS * 3 / 10 {
            return Err(format!(
                "there is no edge around the picked places on {lacking} of {WAYS} ways out"
            ));
        }
        // One edge goes around all of it, so where a way out has several steps, those beside it say
        // which is meant.
        let even = around(
            &found.iter().map(|edge| &edge.signs[..]).collect::<Vec<_>>(),
            LOOK / JAG,
        );
        let open = found.iter().map(|edge| edge.open).sum::<f64>() / WAYS as f64;
        let found: Vec<Option<(f64, f64)>> = found
            .iter()
            .zip(&even)
            .map(|(edge, &at)| edge.at(at))
            .collect();
        let out = filled(
            &found
                .iter()
                .map(|found| Some((*found)?.0))
                .collect::<Vec<_>>(),
        );
        let edges: Vec<Flat> = (0..WAYS)
            .map(|k| {
                let (sin, cos) = (TAU * k as f64 / WAYS as f64).sin_cos();
                // On top of the step, not in the middle of it.
                let by = out[k] + found[k].map_or(0.0, |found| found.1);
                [
                    center[0] + cos * half[0] * by,
                    center[1] + sin * half[1] * by,
                ]
            })
            .collect();
        // What lies far behind the edge is seen through the opening.
        let on_edge = |at: Flat| {
            let found = self.look(place(at), seen);
            found.filter(|found| dot(found.0, seen) - level > -BOTTOM * unit_)
        };
        let points: Vec<V3> = edges
            .iter()
            .map(|&at| {
                let near = place(at);
                on_edge(at).map_or_else(|| self.onto(near).of(self.co), |found| found.0)
            })
            .collect();
        let deep = self.evened(
            &points
                .iter()
                .map(|&point| dot(point, seen))
                .collect::<Vec<_>>(),
        );
        let end = |k: usize, sign: f64| {
            let far = |i: usize| sign * edges[i % WAYS][k];
            let top = (0..WAYS)
                .max_by(|&i, &j| far(i).total_cmp(&far(j)))
                .unwrap_or(0);
            let near = |i: &usize| far(top) - far(*i) < BLUNT * unit_;
            let after = (top..top + WAYS / 4).take_while(near);
            let these = (1..WAYS / 4)
                .map(|i| top + WAYS - i)
                .take_while(near)
                .chain(after);
            let (mut beside, mut depth, mut whole) = (0.0, 0.0, 0.0);
            for i in these {
                let weight = 1.0 - (far(top) - far(i)) / (BLUNT * unit_);
                beside += weight * edges[i % WAYS][1 - k];
                depth += weight * deep[i % WAYS];
                whole += weight;
            }
            let mut at = edges[top];
            at[1 - k] = beside / whole;
            let at = place(at);
            self.onto(add(at, scale(seen, depth / whole - dot(at, seen))))
        };
        let signs = half.map(f64::signum);
        let ends = [
            end(0, -signs[0]),
            end(0, signs[0]),
            end(1, -signs[1]),
            end(1, signs[1]),
        ];
        let outer = if outer {
            let ways: Vec<Way> = edges
                .iter()
                .enumerate()
                .map(|(k, &at)| {
                    let (sin, cos) = (TAU * k as f64 / WAYS as f64).sin_cos();
                    let way = [cos * half[0], sin * half[1]];
                    Way {
                        at,
                        deep: deep[k],
                        way: way.map(|x| x / way[0].hypot(way[1])),
                    }
                })
                .collect();
            self.bend(&ways, half[0].abs(), seen, &place)
        } else {
            Vec::new()
        };
        let points = points
            .iter()
            .zip(deep)
            .map(|(point, deep)| add(*point, scale(seen, deep - dot(*point, seen))));
        Ok(Ring {
            points: points.collect(),
            ends,
            seen,
            across,
            outer,
            open,
        })
    }

    // How deep the surfaces lie that are hidden behind the first one, of those that look the same
    // way.
    fn under(&self, at: V3, seen: V3) -> Vec<f64> {
        let mut out = Vec::new();
        let mut from = self.look(at, seen).map(|found| found.0);
        while let Some(before) = from.filter(|_| out.len() < LAYERS) {
            let hit = self.surface.seen(
                sub(before, scale(seen, 1e-6 * self.frame.unit)),
                scale(seen, -1.0),
            );
            if let Some(hit) = &hit
                && dot(hit.normal, seen) * self.outward > 0.0
            {
                out.push(dot(hit.place, seen));
            }
            from = hit.map(|hit| hit.place);
        }
        out
    }

    // Where the surface that begins at each of the places first bends on the way out from there,
    // under what is on it.
    fn bend(
        &self,
        ways: &[Way],
        half: f64,
        seen: V3,
        place: &(impl Fn(Flat) -> V3 + Sync),
    ) -> Vec<V3> {
        let step = ALONG * self.frame.unit;
        let arm = (ARM / ALONG) as usize;
        let [near, all] = BAND.map(|band| (band * half / step) as usize);
        // The last bend also shows only in what is beyond it.
        let all = all.max(near + arm);
        let out = |k: usize, far: f64| {
            let Way { at, way, .. } = ways[k];
            place([at[0] + way[0] * far, at[1] + way[1] * far])
        };
        let deep =
            |k: usize, far: f64| self.look(out(k, far), seen).map(|found| dot(found.0, seen));
        let count = ways.len();
        let numbers: Vec<usize> = (0..count).collect();
        let looks = shared(&numbers, 8, |&k, found| {
            let at = |far: f64| deep(k, far * step);
            let mut deep: Vec<Option<f64>> = (0..all).map(|i| at(i as f64)).collect();
            // A surface that turns away steeply goes down as much from look to look, but not from
            // any place to the next.
            let falls = |i: usize, deep: &[Option<f64>]| {
                let (Some(mut a), Some(mut b)) = (deep[i - 1], deep[i]) else {
                    return false;
                };
                let (mut near, mut far) = (i as f64 - 1.0, i as f64);
                if ways[k].deep - a > BACK * near * step + UNEVEN * self.frame.unit {
                    return false;
                }
                for _ in 0..5 {
                    if a - b <= CLIFF * self.frame.unit {
                        return false;
                    }
                    let half = 0.5 * (near + far);
                    let Some(there) = at(half) else { return true };
                    if a - there > there - b {
                        (far, b) = (half, there)
                    } else {
                        (near, a) = (half, there)
                    }
                }
                true
            };
            // Under what is on top of the surface that one goes on, up to where the two meet.
            for end in (1..all)
                .rev()
                .filter(|&i| falls(i, &deep))
                .collect::<Vec<_>>()
            {
                let mut last = deep[end];
                for i in (1..end).rev() {
                    let goes_on =
                        |under: &f64| last.is_some_and(|last| (last - under).abs() < STEEP * step);
                    let under = self.under(out(k, i as f64 * step), seen);
                    let Some(under) = under.into_iter().find(goes_on) else {
                        break;
                    };
                    (last, deep[i]) = (Some(under), Some(under));
                }
            }
            // The surface comes to the front from the edge on, and where the band ends it turns
            // away.
            let cliff = (arm / 2..near).rev().find(|&i| falls(i, &deep));
            let slope = |a: usize, b: usize| {
                let up = deep[b]? - deep[a]?;
                Some(up.atan2((b - a) as f64 * step))
            };
            let turn = |i: usize| -> f64 {
                let before = slope(i.saturating_sub(arm), i);
                before
                    .zip(slope(i, i + arm))
                    .map_or(0.0, |(a, b)| (a - b).to_degrees() / SHARP)
            };
            let sign = |i: usize| match cliff {
                Some(cliff) => {
                    if i <= cliff {
                        -1.0
                    } else if i == cliff + 1 {
                        1.0
                    } else {
                        0.0
                    }
                }
                // So close to the edge one still sees the edge itself.
                None if i < arm / 2 => -1.0,
                None => turn(i).clamp(0.0, 1.0) * (1.0 - FURTHER * i as f64 / near as f64),
            };
            found.push(((0..near).map(sign).collect::<Vec<f64>>(), deep));
        });
        let even = around(
            &looks.iter().map(|look| &look.0[..]).collect::<Vec<_>>(),
            ALONG / APART,
        );
        let deep: Vec<Option<f64>> = (0..count).map(|k| looks[k].1[even[k]]).collect();
        let at = |(k, deep): (usize, f64)| {
            let p = out(k, even[k] as f64 * step);
            add(p, scale(seen, deep - dot(p, seen)))
        };
        self.evened(&filled(&deep))
            .into_iter()
            .enumerate()
            .map(at)
            .collect()
    }

    // How deep a ring lies: as it was found, but no place far off an even ring.
    fn evened(&self, deep: &[f64]) -> Vec<f64> {
        let wave = |k: usize| -> Vec<f64> {
            let angle = TAU * k as f64 / deep.len() as f64;
            let waves =
                (1..=WAVES).flat_map(|n| [(n as f64 * angle).cos(), (n as f64 * angle).sin()]);
            std::iter::once(1.0).chain(waves).collect()
        };
        let rows: Vec<Vec<f64>> = (0..deep.len()).map(wave).collect();
        let Some(found) = robust(&rows, deep, &vec![1.0; deep.len()], 1e-3 * self.frame.unit)
        else {
            return deep.to_vec();
        };
        let most = UNEVEN * self.frame.unit;
        let one = |(row, deep): (&Vec<f64>, &f64)| {
            sum(row, &found) + (deep - sum(row, &found)).clamp(-most, most)
        };
        rows.iter().zip(deep).map(one).collect()
    }
}

// Values around a ring, with those that are not known in line with the known ones on both sides of
// them.
fn filled(values: &[Option<f64>]) -> Vec<f64> {
    let count = values.len();
    let known = |mut all: std::ops::Range<usize>, at: &dyn Fn(usize) -> usize| {
        all.find_map(|i| Some((i as f64, values[at(i) % count]?)))
            .unwrap_or((0.0, 0.0))
    };
    let one = |k: usize| {
        let ((next, after), (last, before)) = (
            known(0..count, &|i| k + i),
            known(0..count, &|i| k + count - i),
        );
        let share = if next + last == 0.0 {
            0.0
        } else {
            last / (next + last)
        };
        before * (1.0 - share) + after * share
    };
    (0..count).map(one).collect()
}

// A distance for each way out, so that the most speaks for all of them together: each has signs at
// some distances, and one may not be far off those beside it: being off by `1 / tie` counts as much
// as the most sure sign.
fn around(signs: &[&[f64]], tie: f64) -> Vec<usize> {
    let (count, far) = (signs.len(), signs[0].len());
    let pull = |i: usize, j: usize| ((i as f64 - j as f64) * tie).powi(2);
    // Going around three times, the second one knows nothing of a beginning or an end.
    let mut best = vec![0.0; far];
    let mut from = Vec::with_capacity(3 * count);
    for k in 0..3 * count {
        let next = |i: usize| -> (f64, usize) {
            let all = (0..far).map(|j| (best[j] - pull(i, j), j));
            all.max_by(|a, b| a.0.total_cmp(&b.0)).unwrap_or((0.0, i))
        };
        let next: Vec<(f64, usize)> = (0..far).map(next).collect();
        best = next
            .iter()
            .zip(signs[k % count])
            .map(|(next, sign)| next.0 + sign)
            .collect();
        from.push(next.into_iter().map(|next| next.1).collect::<Vec<_>>());
    }
    let mut at = (0..far)
        .max_by(|&i, &j| best[i].total_cmp(&best[j]))
        .unwrap_or(0);
    let mut out = vec![0; count];
    for k in (count..3 * count).rev() {
        out[k % count] = at;
        at = from[k][at];
    }
    out
}
