/* BLOCK_HEADER_BEGIN =======================================================================
File    : curve.rs
Updated : 2026-12-31

# Description
Lines on a surface that the rules name: along an opening, beside a groove, or through picked places.
========================================================================= BLOCK_HEADER_END */

use std::collections::HashMap;

use modelique_mesh::length::{long, number, place_at, shares};
use modelique_mesh::line::straight;
use modelique_mesh::surface::Spot;
use modelique_mesh::vec3::*;

use crate::find::{Finds, Form};
use crate::middle::Side;
use crate::net::Net;
use crate::rules::{Course, Curve, Rules};

// Units between two places of a line.
const STEP: f64 = 0.02;
// Units: a line that begins or ends this close to the plane in the middle does so in it.
const MIDDLE: f64 = 0.04;
// How often one looks on the way from one line to another, and at how many places along them.
const LOOKS: usize = 80;
const ALONG: usize = 24;
// Units: a gap is where it goes down this much from one look to the next.
const GAP: f64 = 0.03;
// Units: places this much higher than the bottom of a groove are as good as at the bottom.
const FLAT: f64 = 0.002;
// Units: how far before and behind a place shows how the surface turns there, and degrees: how much
// is an edge.
const ARM: f64 = 0.014;
const SHARP: f64 = 45.0;
// Units: how far the edges on both sides of a groove are apart at least.
const SLIT: f64 = 0.005;
// What part of the way between the two lines that slit takes at most.
const ROOM: f64 = 0.2;
// Units: how far before and behind a place of a line shows which way it goes there.
const SPAN: f64 = 0.04;

// What one sees from look to look on the way in from a line.
type Looks = Vec<(V3, Spot)>;

// The name that one of the places picked for a line is kept under.
pub(crate) fn nth(name: &str, k: usize) -> String {
    format!("{name} {}", k + 1)
}

// The places picked for a line, in order.
pub(crate) fn picked(picks: &HashMap<String, V3>, name: &str) -> Vec<V3> {
    (0..)
        .map_while(|k| picks.get(&nth(name, k)).copied())
        .collect()
}

impl Form<'_> {
    // Find the lines of the rules, each on every side, and put them to what was found.
    pub(crate) fn curves(
        &self,
        rules: &Rules,
        picks: &HashMap<String, V3>,
        sides: &[Side],
        finds: &mut Finds,
    ) {
        for Curve { name, course } in &rules.curves {
            let own = picked(picks, name);
            if own.len() > 1 {
                finds.by_hand.push(name.clone());
            }
            let line = |&at: &Side| -> Result<Option<Vec<Spot>>, String> {
                let side = usize::from(at == Side::Second);
                if own.len() > 1 {
                    return Ok(Some(self.through(&own, at)));
                }
                if let (Course::Inner(rim) | Course::Outer(rim), Some(net)) = (course, &self.net) {
                    let Some(ring) = finds.ring(rim).map(|rings| &rings[side]) else {
                        return Ok(None);
                    };
                    let around = self
                        .band(net, &ring.points)
                        .ok_or_else(|| format!("{name}: no row of edges goes around {rim}"))?;
                    let outer = matches!(course, Course::Outer(_));
                    let one = |(on, next)| Spot::at(if outer { next } else { on });
                    return Ok(Some(around.into_iter().map(one).collect()));
                }
                Ok(match course {
                    Course::Inner(rim) => {
                        let ring = finds.ring(rim).map(|rings| &rings[side]);
                        ring.map(|ring| ring.points.iter().map(|&p| self.onto(p)).collect())
                    }
                    Course::Outer(rim) => {
                        let ring = finds.ring(rim).map(|rings| &rings[side]);
                        let spot = |&p: &V3, seen: V3| {
                            self.look(p, seen)
                                .map_or_else(|| self.onto(p), |found| found.1)
                        };
                        ring.map(|ring| ring.outer.iter().map(|p| spot(p, ring.seen)).collect())
                    }
                    Course::Edge(a, b) => {
                        let ends = finds.curve(a).zip(finds.curve(b));
                        ends.map(|(a, b)| self.edge(&a[side], &b[side], at))
                    }
                    Course::Here => None,
                })
            };
            // One that is not found says nothing about the others.
            let found = sides
                .iter()
                .map(line)
                .collect::<Result<Option<Vec<_>>, String>>()
                .unwrap_or_else(|why| {
                    finds.said.push(format!("{why}, so it is left out"));
                    None
                });
            let Some(mut lines) = found else {
                if matches!(course, Course::Here) {
                    finds.missing.push(name.clone());
                }
                continue;
            };
            if rules.middle && lines.len() == 1 {
                lines.push(lines[0].iter().map(|spot| self.image(spot)).collect());
            }
            finds.curves.push((name.clone(), lines));
        }
    }

    // The points of the row of edges along an opening, each with the one beside it.
    pub(crate) fn band(&self, net: &Net, around: &[V3]) -> Option<Vec<(usize, usize)>> {
        let line = net.trail(self.co, around, true)?;
        let outside = net.outside(&line);
        let pair = |k: usize| Some((line[k], net.beside(self.co, &line, k, true, &outside)?));
        (0..line.len()).map(pair).collect()
    }

    // The line on the skin through some places. An end close to the middle is in it.
    fn through(&self, places: &[V3], side: Side) -> Vec<Spot> {
        let mut places: Vec<V3> = places
            .iter()
            .map(|&p| self.frame.on_side(p, side))
            .collect();
        for k in [0, places.len() - 1] {
            if side != Side::Only && self.frame.side(places[k]).abs() < MIDDLE * self.frame.unit {
                places[k] = self.frame.drop(places[k]);
            }
        }
        straight(&places, STEP * self.frame.unit, |p| self.onto(p))
    }

    // Straight in from one line to the side where the other one is, as one sees it from the front:
    // from each of the places along it, the way and how long it is.
    fn inwards(&self, a: &[V3], b: &[V3], side: Side) -> Vec<(V3, V3, f64)> {
        let front = self.frame.front;
        let flat = |p: &V3| sub(*p, scale(front, dot(front, *p)));
        let [a_flat, b_flat]: [Vec<V3>; 2] = [a, b].map(|line| line.iter().map(flat).collect());
        let near = |p: V3, q: V3| distance(p, q) < MIDDLE * self.frame.unit;
        // Where the line goes on: at its end into the other one, and through the plane in the
        // middle to its image.
        let image = |line: &[V3]| -> Vec<V3> {
            match side != Side::Only && self.frame.side(line[0]).abs() < 1e-6 * self.frame.unit {
                true => line[1..].iter().map(|&p| self.frame.flip(p)).collect(),
                false => Vec::new(),
            }
        };
        let before: Vec<V3> = image(&a_flat).into_iter().rev().collect();
        let mut whole = [&before[..], &a_flat[..]].concat();
        if near(a[a.len() - 1], b[b.len() - 1]) {
            whole.extend(b_flat.iter().rev().skip(1));
            whole.extend(image(&b_flat));
        }
        let (whole_long, before_long) = (long(&whole, false), long(&whole[..=before.len()], false));
        let (own_long, whole_shares) = (long(&a_flat, false), shares(&whole, false));
        let [along_a, along_flat, along_b] = [a, &a_flat, &b_flat].map(|line| shares(line, false));
        let places: Vec<(V3, V3, V3)> = (0..=ALONG)
            .map(|k| {
                let share = k as f64 / ALONG as f64;
                let (k, part) = number(&along_a, share);
                let place = place_at(a, (k, part));
                let far = along_flat[k] + part * (along_flat[k + 1] - along_flat[k]);
                let beside = |by: f64| {
                    let far = before_long + far * own_long + by * SPAN * self.frame.unit;
                    place_at(
                        &whole,
                        number(
                            &whole_shares,
                            (far / whole_long.max(1e-300)).clamp(0.0, 1.0),
                        ),
                    )
                };
                let across = unit(cross(front, sub(beside(1.0), beside(-1.0))));
                (
                    place,
                    across,
                    sub(place_at(&b_flat, number(&along_b, share)), flat(&place)),
                )
            })
            .collect();
        let side = places
            .iter()
            .map(|(_, across, over)| dot(*across, *over))
            .sum::<f64>()
            .signum();
        // No longer than the two lines are apart where they are furthest from each other.
        let most = places
            .iter()
            .map(|(_, _, over)| norm(*over))
            .fold(0.0, f64::max);
        let one = |(place, across, _): (V3, V3, V3)| {
            let (from, way) = (flat(&place), scale(across, side));
            let meets = |pair: &[V3]| {
                let (to, along) = (sub(pair[0], from), sub(pair[1], pair[0]));
                let turn = dot(front, cross(way, along));
                let (far, share) = (
                    dot(front, cross(to, along)) / turn,
                    dot(front, cross(to, way)) / turn,
                );
                (turn != 0.0 && (0.0..=1.0).contains(&share) && far > 0.0).then_some(far)
            };
            (
                place,
                way,
                b_flat.windows(2).filter_map(meets).fold(most, f64::min),
            )
        };
        places.into_iter().map(one).collect()
    }

    // Straight in from one line towards another, seen from the front: where the surface ends before
    // a gap, where it turns down into one, or how far it goes down into the deepest groove. Where
    // the edges of both sides meet there stays a slit between them.
    fn edge(&self, a: &[Spot], b: &[Spot], side: Side) -> Vec<Spot> {
        let [a, b] = [a, b].map(|line| {
            line.iter()
                .map(|spot| spot.of(self.co))
                .collect::<Vec<V3>>()
        });
        let (own, other) = (self.brinks(&a, &b, side), self.brinks(&b, &a, side));
        let front = self.frame.front;
        let flat = |p: V3| sub(p, scale(front, dot(front, p)));
        let other: Vec<V3> = other
            .iter()
            .map(|(looks, end)| flat(looks[*end].0))
            .collect();
        let b: Vec<V3> = b.into_iter().map(flat).collect();
        let apart = |p: V3, other: &[V3]| {
            let near = |pair: &[V3]| {
                let share = share_to(p, pair[0], pair[1]);
                distance(p, add(pair[0], scale(sub(pair[1], pair[0]), share)))
            };
            other.windows(2).map(near).fold(f64::MAX, f64::min)
        };
        let one = |(looks, end): &(Looks, usize)| {
            let far = |i: usize| apart(flat(looks[i].0), &other);
            // Where the lines themselves come together there is no room for it.
            let slit = (SLIT * self.frame.unit).min(ROOM * apart(flat(looks[0].0), &b));
            let least = (0.5 * (slit + far(*end))).min(slit);
            looks[(0..=*end).rev().find(|&i| far(i) >= least).unwrap_or(*end)].1
        };
        own.iter().map(one).collect()
    }

    // For each place along a line what one sees straight in from there, and at which look the edge
    // is.
    fn brinks(&self, a: &[V3], b: &[V3], side: Side) -> Vec<(Looks, usize)> {
        let front = self.frame.front;
        let one = |(from, way, far): (V3, V3, f64)| {
            let step = far / LOOKS as f64;
            let look = |i: usize| self.look(add(from, scale(way, i as f64 * step)), front);
            let mut all: Looks = (0..=LOOKS).map_while(look).collect();
            // Where the line is just past the edge already, one sees nothing there or something far
            // behind it.
            let past = |seen: &(V3, Spot)| dot(sub(from, seen.0), front) > GAP * self.frame.unit;
            if all.first().is_none_or(past) {
                all.insert(0, (from, self.onto(from)));
                all.truncate(LOOKS + 1);
            }
            let deep = |i: usize| dot(all[i].0, front);
            let last = all.len() - 1;
            let gap = (0..last).find(|&i| deep(i) - deep(i + 1) > GAP * self.frame.unit);
            let gap = gap.or((last < LOOKS).then_some(last));
            let bottom = (0..=last).map(deep).fold(f64::MAX, f64::min) + FLAT * self.frame.unit;
            let lowest = (0..=last).find(|&i| deep(i) <= bottom).unwrap_or(last);
            let arm = (ARM * self.frame.unit / step.max(1e-300))
                .round()
                .clamp(1.0, LOOKS as f64) as usize;
            let slope = |i: usize, j: usize| {
                ((deep(i) - deep(j)) / ((j - i) as f64 * step))
                    .atan()
                    .to_degrees()
            };
            let turns = (arm..lowest).filter(|i| i + arm <= last);
            let turns = turns.map(|i| (slope(i, i + arm) - slope(i - arm, i), i));
            let sharp = turns
                .max_by(|a, b| a.0.total_cmp(&b.0))
                .filter(|turn| turn.0 > SHARP)
                .map(|turn| turn.1);
            (all, gap.or(sharp).unwrap_or(lowest))
        };
        self.inwards(a, b, side).into_iter().map(one).collect()
    }
}
