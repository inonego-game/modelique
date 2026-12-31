/* BLOCK_HEADER_BEGIN =======================================================================
File    : follow.rs
Updated : 2026-12-31

# Description
What every point does when some of them are moved.
========================================================================= BLOCK_HEADER_END */

use std::f64::consts::PI;

use modelique_mesh::matrix::{M3, scaled, times};
use modelique_mesh::pose::around;
use modelique_mesh::surface::Spot;
use modelique_mesh::vec3::*;

use crate::marked::{Marked, gone};
use crate::rim::Ring;
use crate::rules::{Follow, Rules, Way};
use crate::spread::Spread;

// How many times further than told a place may go before it is told.
const SWELL: f64 = 1.5;

// What the user wants to be done with one point or rim.
#[derive(Clone, Copy)]
pub(crate) enum Told {
    // Go this way, in units.
    By(Way),
    // Lie at this share of the line that the rules measure it on.
    To(f64),
    // Become larger around the center and go this way.
    Rim { size: f64, by: Way },
}

// Where an opening and what is in it goes: larger around a center, then away.
#[derive(Clone)]
pub(crate) struct Opening {
    pub(crate) name: String,
    pub(crate) ring: Ring,
    pub(crate) center: V3,
    pub(crate) size: f64,
    pub(crate) shift: V3,
}

impl Opening {
    // How a place in it moves.
    pub(crate) fn of(&self, p: V3) -> V3 {
        add(scale(sub(p, self.center), self.size - 1.0), self.shift)
    }

    pub(crate) fn moves(&self) -> bool {
        self.size != 1.0 || self.shift != ZERO
    }
}

// How one point moves on one side.
#[derive(Clone)]
pub(crate) struct Pull {
    pub(crate) name: String,
    pub(crate) side: usize,
    pub(crate) spot: Spot,
    pub(crate) by: V3,
}

// All that moves, and what is kept in place.
pub(crate) struct Moves {
    pub(crate) pulls: Vec<Pull>,
    pub(crate) openings: Vec<Opening>,
    pub(crate) said: Vec<String>,
}

// The shortest turn that brings one way to another, with what it takes to be as long.
pub(crate) fn turned(from: V3, to: V3) -> M3 {
    let (long, now) = (norm(from), norm(to));
    if long == 0.0 {
        return around([0.0, 0.0, 1.0], 0.0);
    }
    let axis = cross(from, to);
    let turn = match norm(axis) {
        // Straight back, it is a half turn about whatever is square to it.
        0.0 if dot(from, to) < 0.0 => {
            let across = if from[0].abs() < 0.7 * long {
                [1.0, 0.0, 0.0]
            } else {
                [0.0, 1.0, 0.0]
            };
            around(unit(cross(from, across)), PI)
        }
        0.0 => around([0.0, 0.0, 1.0], 0.0),
        sin => around(unit(axis), sin.atan2(dot(from, to))),
    };
    scaled(&turn, now / long)
}

// The moves of all points when one is told what to do. Alone, no other follows it.
pub(crate) fn moves(
    marked: &Marked,
    rules: &Rules,
    name: &str,
    told: Told,
    alone: bool,
) -> Result<Moves, String> {
    let (finds, frame) = (&marked.finds, &marked.form.frame);
    let world = |way: Way, side: usize| {
        let way = scale(frame.way(way), frame.unit);
        if side == 1 { frame.flip_way(way) } else { way }
    };
    let known = || {
        let rims = finds.rings.iter().map(|ring| ring.0.as_str());
        let points = finds.points.iter().map(|point| point.0.as_str());
        rims.chain(points.filter(|name| rules.rim_of(name).is_none()))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let is_rim = finds.ring(name).is_some();
    if !is_rim && finds.point(name).is_none() {
        if let Some(lost) = finds
            .lost
            .iter()
            .find(|lost| lost.names.iter().any(|lost| lost == name))
        {
            return Err(gone(marked.body, &lost.why));
        }
        if rules.curve(name).is_some() {
            return Err(format!(
                "{name} is a line, which goes along with what is moved; to move are: {}",
                known()
            ));
        }
        let lost = finds.lost.first().map_or(String::new(), |lost| {
            format!(". Not found any more: {}", lost.why)
        });
        return Err(format!(
            "{name} is not known on the {}; known are: {}{lost}",
            marked.body.name(),
            known()
        ));
    }
    if let Some(rim) = rules.rim_of(name).filter(|_| !is_rim) {
        let rim = &rim.name;
        return Err(format!(
            "{name} is an end of the rim {rim}, which moves as a whole; move {rim} instead"
        ));
    }
    let told = match told {
        Told::By(by) if is_rim => Told::Rim { size: 1.0, by },
        Told::To(_) if is_rim => return Err(format!("{name} is a rim; it takes --by and --scale")),
        Told::Rim { .. } if !is_rim => {
            return Err(format!(
                "{name} is a point and has no size; it takes --by or --to"
            ));
        }
        told => told,
    };

    let mut openings = Vec::new();
    for (rim, rings) in &finds.rings {
        let (size, by) = match told {
            Told::Rim { size, by } if rim == name => (size, by),
            _ => (1.0, [0.0; 3]),
        };
        for (side, ring) in rings.iter().enumerate() {
            let center = ring.center(marked.form.co);
            openings.push(Opening {
                name: rim.clone(),
                ring: ring.clone(),
                center,
                size,
                shift: world(by, side),
            });
        }
    }

    let at = |name: &str, side: usize| {
        finds
            .places(name, marked.form.co)
            .map(|places| places[side.min(places.len() - 1)])
    };
    let first = |side: usize| -> Result<V3, String> {
        match told {
            Told::By(by) => {
                let alone = rules.middle && finds.point(name).is_some_and(|spots| spots.len() == 1);
                if alone && by[2] != 0.0 {
                    let can = "it can go front, back, up and down";
                    return Err(format!(
                        "{name} is in the middle and cannot go out or in; {can}"
                    ));
                }
                Ok(world(by, side))
            }
            Told::To(share) => {
                let ratio = rules
                    .ratios
                    .iter()
                    .find(|ratio| ratio.points.iter().any(|point| point == name));
                let none =
                    || format!("the rules have no ratio with {name}, so it has no share to go to");
                let ratio = ratio.ok_or_else(none)?;
                let ends = at(&ratio.from, side)
                    .zip(at(&ratio.to, side))
                    .zip(at(name, side));
                let ((from, to), here) =
                    ends.ok_or_else(|| format!("{} or {} is not marked", ratio.from, ratio.to))?;
                let now = passed(from, to, here).ok_or_else(|| {
                    format!(
                        "{} and {} are at the same place, so there is no way between them",
                        ratio.from, ratio.to
                    )
                })?;
                Ok(scale(sub(to, from), share - now))
            }
            Told::Rim { .. } => Ok(ZERO),
        }
    };

    let sides = finds
        .points
        .iter()
        .map(|point| point.1.len())
        .max()
        .unwrap_or(1);
    let mut said = Vec::new();
    // What is found so far, by name and side.
    let mut done: std::collections::HashMap<(&str, usize), V3> = std::collections::HashMap::new();
    for side in 0..sides {
        if !is_rim {
            done.insert((name, side), first(side)?);
        }
        for rim in &rules.rims {
            let Some(opening) = openings
                .iter()
                .filter(|opening| opening.name == rim.name)
                .nth(side)
            else {
                continue;
            };
            for end in &rim.ends {
                done.extend(at(end, side).map(|p| ((end.as_str(), side), opening.of(p))));
            }
        }
        // Each pass finds those whose points to follow are found; the rules have no circles.
        loop {
            let mut fresh = Vec::new();
            for (point, _) in finds
                .points
                .iter()
                .filter(|point| !done.contains_key(&(point.0.as_str(), side)))
            {
                let by = match rules.follow(point).filter(|_| !alone) {
                    None => Some(ZERO),
                    Some(follow) => {
                        let on = match follow {
                            Follow::Between(a, b) => vec![a, b],
                            Follow::With(a) => vec![a],
                        };
                        if let Some(lacking) = on.iter().find(|on| !finds.has(on)) {
                            if side == 0 {
                                said.push(format!(
                                    "{point} stays, as {lacking}, which it follows, is not known"
                                ));
                            }
                            Some(ZERO)
                        } else {
                            follows(
                                follow,
                                |on| {
                                    let ring = openings
                                        .iter()
                                        .filter(|opening| opening.name == on)
                                        .nth(side);
                                    Some((
                                        at(on, side)?,
                                        done.get(&(on, side))
                                            .copied()
                                            .or(ring.map(|ring| ring.shift))?,
                                    ))
                                },
                                at(point, side).unwrap_or(ZERO),
                            )
                        }
                    }
                };
                fresh.extend(by.map(|by| ((point.as_str(), side), by)));
            }
            if fresh.is_empty() {
                break;
            }
            done.extend(fresh);
        }
    }
    let mut pulls = Vec::new();
    for (point, spots) in &finds.points {
        for (side, spot) in spots.iter().enumerate() {
            let by = done.get(&(point.as_str(), side)).copied().unwrap_or(ZERO);
            // One in the middle stays in the middle.
            let by = if rules.middle && spots.len() == 1 {
                sub(by, scale(frame.out, dot(by, frame.out)))
            } else {
                by
            };
            pulls.push(Pull {
                name: point.clone(),
                side,
                spot: *spot,
                by,
            });
        }
    }
    Ok(Moves {
        pulls,
        openings,
        said,
    })
}

// Where the surface went much further than anything that was told to move, what it is that it
// swells between.
pub(crate) fn swell(
    marked: &Marked,
    moves: &Moves,
    Spread { by, carried, .. }: &Spread,
) -> Option<String> {
    let (co, unit) = (marked.form.co, marked.form.frame.unit);
    let named = moves.pulls.iter().map(|pull| norm(pull.by));
    let edges = moves
        .openings
        .iter()
        .flat_map(|opening| opening.ring.points.iter().map(|&p| norm(opening.of(p))));
    let told = named.chain(edges).fold(0.0, f64::max);
    let top = (0..by.len())
        .filter(|&v| !carried[v])
        .max_by(|&a, &b| norm(by[a]).total_cmp(&norm(by[b])))?;
    if norm(by[top]) <= SWELL * told {
        return None;
    }
    let nearest = |moves_on: bool| {
        let these = moves
            .pulls
            .iter()
            .filter(|pull| (pull.by != ZERO) == moves_on);
        let far = |pull: &Pull| distance(marked.at(&pull.spot), co[top]);
        these.min_by(|a, b| far(a).total_cmp(&far(b)))
    };
    let (goes, stays) = (nearest(true)?, nearest(false)?);
    let apart = distance(marked.at(&goes.spot), marked.at(&stays.spot)) / unit;
    Some(format!(
        "around point {top} the surface swells to {:.1} times what was told, as {} moves and {}, {apart:.2} units from \
         it, stays; move that one instead, or let one follow the other in the rules",
        norm(by[top]) / told,
        goes.name,
        stays.name
    ))
}

// What share of the way from one place to another a third one has passed. None where the two are at
// the same place.
pub(crate) fn passed(from: V3, to: V3, at: V3) -> Option<f64> {
    let line = sub(to, from);
    let share = dot(sub(at, from), line) / dot(line, line);
    share.is_finite().then_some(share)
}

// How a point moves that follows others, once it is known where those are and how they move.
fn follows<'a>(follow: &'a Follow, of: impl Fn(&'a str) -> Option<(V3, V3)>, at: V3) -> Option<V3> {
    match follow {
        Follow::With(a) => of(a).map(|(_, by)| by),
        Follow::Between(a, b) => {
            let ((p, by_p), (q, by_q)) = (of(a)?, of(b)?);
            // Exactly, as what does not move may be locked.
            if by_p == ZERO && by_q == ZERO {
                return Some(ZERO);
            }
            let (now, to) = (add(p, by_p), add(q, by_q));
            let turn = turned(sub(q, p), sub(to, now));
            Some(sub(add(now, times(&turn, sub(at, p))), at))
        }
    }
}
