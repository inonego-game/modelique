/* BLOCK_HEADER_BEGIN =======================================================================
File    : find.rs
Updated : 2026-12-31

# Description
Finding the points: the places picked in a picture say roughly where, the rules say exactly where.
========================================================================= BLOCK_HEADER_END */

use std::collections::HashMap;

use modelique_mesh::surface::{Hit, Spot, Surface, pieces};
use modelique_mesh::vec3::*;

use crate::line::{Flat, Line, STEP, Station, ahead, apart, minus, times};
use crate::middle::{Frame, Side};
use crate::net::Net;
use crate::rim::Ring;
use crate::rules::{Center, Course, Curve, Rule, Rules};

// Units: how far from its picked place a point is searched for.
const NEAR: f64 = 0.13;
// Units: a picked place that is this far off the surface is told.
const OFF: f64 = 0.075;
// Units: a hollow that is not this deep is told.
const SHALLOW: f64 = 0.015;
// How many steps to each side a bulge has to be the highest of.
const WIDE: usize = 4;
// Units between two looks at the surface on the way out to where it ends, and how much lower it may
// be at the next.
const STRIDE: f64 = 0.01;
const DROP: f64 = 0.17;
// Where the surface goes back steeply and then levels off, another part begins: over how many
// strides that is looked at, how much lower it is at least after so many, and at most after as many
// more.
const BEND: usize = 3;
const VALLEY: [f64; 2] = [0.15, 0.05];
// How often the last stride is halved to find the end.
const CLOSER: usize = 20;
// Units: how far behind the near side of a gap the far side may be, and how far from the middle a
// gap may begin.
const BEHIND: f64 = 0.075;
const INNER: f64 = 0.5;

// A surface to find points on.
pub(crate) struct Form<'a> {
    pub(crate) co: &'a [V3],
    // All of it.
    pub(crate) triangles: Vec<[usize; 3]>,
    // The pieces that the points of the unit are on. Other pieces may lie before or behind them.
    pub(crate) skin: Vec<[usize; 3]>,
    pub(crate) whole: Surface,
    pub(crate) surface: Surface,
    pub(crate) frame: Frame,
    // 1 where the triangles of the skin look outwards, and -1 where they look inwards.
    pub(crate) outward: f64,
    // How the points hang together. On the mesh the band along an opening is its first row of
    // faces; elsewhere the shape has to say how wide it is.
    pub(crate) net: Option<Net>,
}

// What part of the inside of an opening lies deep at least when it is open.
const OPEN: f64 = 0.5;

// Units: how far beyond the middle the end of a rim is at least to be on the other side.
const ACROSS: f64 = 0.02;

// What was picked but is not to be found on the shape as it is.
pub(crate) struct Lost {
    // The names that it is about.
    pub(crate) names: Vec<String>,
    pub(crate) why: String,
}

// What was found.
#[derive(Default)]
pub(crate) struct Finds {
    // Each with one place in the middle, or with one on each side.
    pub(crate) points: Vec<(String, Vec<Spot>)>,
    pub(crate) rings: Vec<(String, Vec<Ring>)>,
    // Lines on the surface, one on each side.
    pub(crate) curves: Vec<(String, Vec<Vec<Spot>>)>,
    // The lines that go through picked places.
    pub(crate) by_hand: Vec<String>,
    // The picked places on the surface, to find the points from again.
    pub(crate) picks: Vec<(String, Spot)>,
    // Points that have no picked place yet, or are found from one that has none.
    pub(crate) missing: Vec<String>,
    // These say nothing about the others, which are found all the same.
    pub(crate) lost: Vec<Lost>,
    // What to look at more closely.
    pub(crate) said: Vec<String>,
}

impl Finds {
    pub(crate) fn point(&self, name: &str) -> Option<&Vec<Spot>> {
        self.points
            .iter()
            .find(|point| point.0 == name)
            .map(|point| &point.1)
    }

    pub(crate) fn curve(&self, name: &str) -> Option<&Vec<Vec<Spot>>> {
        self.curves
            .iter()
            .find(|curve| curve.0 == name)
            .map(|curve| &curve.1)
    }

    pub(crate) fn ring(&self, name: &str) -> Option<&Vec<Ring>> {
        self.rings
            .iter()
            .find(|ring| ring.0 == name)
            .map(|ring| &ring.1)
    }

    // Where the point is on each side, or the center of the opening of this name.
    pub(crate) fn places(&self, name: &str, co: &[V3]) -> Option<Vec<V3>> {
        let point = self
            .point(name)
            .map(|spots| spots.iter().map(|spot| spot.of(co)).collect());
        point.or_else(|| {
            self.ring(name)
                .map(|rings| rings.iter().map(|ring| ring.center(co)).collect())
        })
    }

    fn lose(&mut self, names: &[&String], why: String) {
        self.lost.push(Lost {
            names: names.iter().map(|name| name.to_string()).collect(),
            why,
        });
    }

    // Whether there is a point or an opening of this name.
    pub(crate) fn has(&self, name: &str) -> bool {
        self.point(name).is_some() || self.ring(name).is_some()
    }
}

impl Form<'_> {
    // The surface of these triangles, with the pieces that the given places are on, or the largest
    // one.
    pub(crate) fn new<'a>(
        co: &'a [V3],
        triangles: Vec<[usize; 3]>,
        on: &[V3],
        frame: Frame,
    ) -> Form<'a> {
        let whole = Surface::new(co, triangles.iter().copied(), frame.unit);
        let piece = pieces(co, &triangles);
        let of: HashMap<[usize; 3], usize> = triangles
            .iter()
            .copied()
            .zip(piece.iter().copied())
            .collect();
        let mut wanted: Vec<usize> = on
            .iter()
            .map(|&p| of[&whole.hit(p, ZERO).spot.corners])
            .collect();
        if wanted.is_empty() {
            wanted.push(0);
        }
        let skin = triangles
            .iter()
            .zip(&piece)
            .filter(|(_, piece)| wanted.contains(piece));
        let skin: Vec<[usize; 3]> = skin.map(|(corners, _)| *corners).collect();
        let surface = Surface::new(co, skin.iter().copied(), frame.unit);
        let center = scale(
            skin.iter()
                .fold(ZERO, |sum, corners| add(sum, co[corners[0]])),
            1.0 / skin.len() as f64,
        );
        let volume = |corners: &[usize; 3]| {
            let [a, b, c] = corners.map(|v| sub(co[v], center));
            dot(a, cross(b, c))
        };
        let outward = if skin.iter().map(volume).sum::<f64>() < 0.0 {
            -1.0
        } else {
            1.0
        };
        Form {
            co,
            triangles,
            skin,
            whole,
            surface,
            frame,
            outward,
            net: None,
        }
    }

    // The place on the skin nearest to another.
    pub(crate) fn onto(&self, p: V3) -> Spot {
        self.surface.hit(p, ZERO).spot
    }

    fn flat(&self, p: V3) -> Flat {
        let frame = &self.frame;
        [
            dot(frame.front, p) / frame.unit,
            dot(frame.up, p) / frame.unit,
        ]
    }

    // The first place of the skin that one sees looking against `seen`, before or behind the given
    // one.
    pub(crate) fn look(&self, at: V3, seen: V3) -> Option<(V3, Spot)> {
        let back = 1e3 * self.frame.unit;
        let hit = self
            .surface
            .seen(add(at, scale(seen, back)), scale(seen, -1.0))?;
        Some((hit.place, hit.spot))
    }

    // The same place on the other side of the middle, on a surface that is alike there.
    pub(crate) fn image(&self, spot: &Spot) -> Spot {
        self.whole.hit(self.frame.flip(spot.of(self.co)), ZERO).spot
    }

    // How far to the front the middle of the skin is.
    fn depth(&self) -> f64 {
        let sum: f64 = self
            .skin
            .iter()
            .map(|corners| dot(self.co[corners[0]], self.frame.front))
            .sum();
        sum / self.skin.len() as f64
    }

    // The furthest that the skin reaches that way from a place inside. None where it is open: what
    // one sees there looks away, as it is the inside of the other side.
    fn outside(&self, from: V3, way: V3) -> Option<Hit> {
        let hit = self.surface.seen(
            add(from, scale(way, 1e3 * self.frame.unit)),
            scale(way, -1.0),
        )?;
        (dot(hit.normal, way) * self.outward > 0.0).then_some(hit)
    }

    // A place inside, in the middle: as high as some points, and as far to the front as others or
    // as the middle of the shape there.
    fn center(&self, center: &Center, at: impl Fn(&str) -> Option<V3>) -> Option<V3> {
        let mean = |names: &[String], way: V3| -> Option<f64> {
            let all = names
                .iter()
                .map(|name| Some(dot(at(name)?, way)))
                .collect::<Option<Vec<f64>>>()?;
            Some(all.iter().sum::<f64>() / all.len() as f64)
        };
        let Frame {
            front,
            up,
            out,
            middle,
            ..
        } = self.frame;
        let level = add(scale(up, mean(&center.up, up)?), scale(out, middle));
        let far = if center.front.is_empty() {
            let inside = add(level, scale(front, self.depth()));
            let end = |way: V3| Some(dot(self.outside(inside, way)?.place, front));
            (end(front)? + end(scale(front, -1.0))?) / 2.0
        } else {
            mean(&center.front, front)?
        };
        Some(add(level, scale(front, far)))
    }

    // Find all points of the rules that the picked places allow for.
    pub(crate) fn find(&self, rules: &Rules, picks: &HashMap<String, V3>) -> Result<Finds, String> {
        let mut finds = Finds::default();
        // Where both sides are alike one of them says all, so that no small thing makes them
        // differ.
        let sides: &[Side] = match rules.middle {
            true if self.frame.alike => &[Side::First],
            true => &[Side::First, Side::Second],
            false => &[Side::Only],
        };
        let both = rules.middle && self.frame.alike;
        let count = if rules.middle { 2 } else { 1 };

        for rim in &rules.rims {
            let Some(ends) = rim
                .ends
                .iter()
                .map(|end| picks.get(end).copied())
                .collect::<Option<Vec<V3>>>()
            else {
                for end in &rim.ends {
                    match picks.get(end) {
                        Some(&pick) => finds.picks.push((end.clone(), self.onto(pick))),
                        None => finds.missing.push(end.clone()),
                    }
                }
                continue;
            };
            let out = [0, 1].map(|k| self.frame.side(ends[k]) / self.frame.unit);
            if rules.middle && out[0] * out[1] < 0.0 && out.iter().all(|out| out.abs() > ACROSS) {
                let why = format!(
                    "{} goes from one side of the middle to the other; pick all its ends on one side. An opening that \
                     lies in the middle needs rules without one, and a mesh opened with --mirror none",
                    rim.name
                );
                finds.lose(&rim.names(), why);
                continue;
            }
            let bent =
                |curve: &Curve| matches!(&curve.course, Course::Outer(name) if *name == rim.name);
            let bent = rules.curves.iter().any(bent);
            let ring = |&side: &Side| {
                let ends = [0, 1, 2, 3].map(|k| self.frame.on_side(ends[k], side));
                self.rim(
                    ends,
                    self.frame.way_on(self.frame.way(rim.seen), side),
                    bent,
                )
            };
            let rings = sides
                .iter()
                .map(ring)
                .collect::<Result<Vec<Ring>, _>>()
                .and_then(|rings| {
                    let open = rings.iter().map(|ring| ring.open).fold(1.0, f64::min);
                    match self.net.is_some() || open >= OPEN {
                        true => Ok(rings),
                        false => Err(format!("only {:.0}% of its inside is open", 100.0 * open)),
                    }
                });
            let mut rings = match rings {
                Ok(rings) => rings,
                Err(why) if self.net.is_some() => {
                    finds.lose(
                        &rim.names(),
                        format!("{}: {why}; pick its ends on the edge", rim.name),
                    );
                    continue;
                }
                Err(why) => {
                    // The model may well be closed there. Its ends still say how high and how far
                    // out it is.
                    finds.said.push(format!(
                        "{}: {why}, so it is taken as closed here. If it is open, pick its ends on the edge",
                        rim.name
                    ));
                    for (k, end) in rim.ends.iter().enumerate() {
                        let on = |&side| self.onto(self.frame.on_side(ends[k], side));
                        let mut spots: Vec<Spot> = sides.iter().map(on).collect();
                        if both {
                            spots.push(self.image(&spots[0]));
                        }
                        finds.picks.push((end.clone(), self.onto(ends[k])));
                        finds.points.push((end.clone(), spots));
                    }
                    continue;
                }
            };
            if both {
                rings.push(rings[0].flipped(&self.frame, |spot| self.image(spot)));
            }
            for (k, end) in rim.ends.iter().enumerate() {
                finds.picks.push((end.clone(), self.onto(ends[k])));
                finds
                    .points
                    .push((end.clone(), rings.iter().map(|ring| ring.ends[k]).collect()));
            }
            finds.rings.push((rim.name.clone(), rings));
        }
        self.curves(rules, picks, sides, &mut finds);

        let on_line = rules.points.iter().filter(|point| point.on_line);
        let on_line: Vec<V3> = on_line
            .filter_map(|point| picks.get(&point.name).copied())
            .collect();
        let line = Line::new(&self.frame, self.co, &self.triangles, &on_line);
        let mut ways: HashMap<(String, String), Vec<Station>> = HashMap::new();
        // How far along such a way the bulge before was.
        let mut passed: HashMap<(String, String), (usize, String)> = HashMap::new();
        for point in rules.order()? {
            let name = &point.name;
            let pick = picks.get(name).copied();
            let lacking = rules
                .needs(&point.rule)
                .into_iter()
                .any(|need| !finds.has(need));
            if lacking || point.rule.is_picked() && pick.is_none() {
                match pick {
                    Some(pick) => finds
                        .picks
                        .push((name.clone(), self.whole.hit(pick, ZERO).spot)),
                    None => finds.missing.push(name.clone()),
                }
                continue;
            }
            let pick = pick.unwrap_or(ZERO);
            let failed = |why: &str| format!("{name}: {why}");
            // One that nobody picked is no reason to stop, and what is found from it is left out
            // with it.
            let without = |why: &str| format!("{name}: {why}, so it is left out");
            let at = |finds: &Finds, name: &str| {
                finds
                    .point(name)
                    .map(|spots| self.flat(spots[0].of(self.co)))
            };
            let spots = match &point.rule {
                Rule::Here | Rule::Edge => {
                    finds
                        .picks
                        .push((name.clone(), self.whole.hit(pick, ZERO).spot));
                    sides
                        .iter()
                        .map(|&side| self.whole.hit(self.frame.on_side(pick, side), ZERO).spot)
                        .collect()
                }
                Rule::Far(way) if !point.on_line => {
                    finds.picks.push((name.clone(), self.onto(pick)));
                    let far = |&side: &Side| {
                        self.far(
                            self.frame.on_side(pick, side),
                            self.frame.way_on(self.frame.way(*way), side),
                        )
                    };
                    let Some(found) = sides.iter().map(far).collect::<Option<_>>() else {
                        finds.lose(&[name], failed("no point near this place"));
                        continue;
                    };
                    found
                }
                Rule::Far(way) => {
                    let (nearest, off) = line
                        .nearest(self.flat(pick))
                        .ok_or("the plane in the middle meets nothing")?;
                    if off > OFF {
                        finds.said.push(format!(
                            "{name}: the picked place is {off:.2} units off the surface"
                        ));
                    }
                    finds.picks.push((name.clone(), line.station(nearest).spot));
                    let found = line.far(line.station(nearest).at, NEAR, [way[0], way[1]]);
                    vec![line.station(found.unwrap_or(nearest)).spot]
                }
                Rule::Bump(a, b) | Rule::Hollow(a, b) => {
                    let ends = [a, b].map(|end| at(&finds, end));
                    let [Some(from), Some(to)] = ends else {
                        return Err(failed("it can only lie between points, not rims"));
                    };
                    if apart(from, to) < STEP {
                        let why = format!(
                            "{a} and {b} are at the same place, so {name} cannot lie between them"
                        );
                        finds.lose(&[a, b, name], format!("{why}; pick them again"));
                        continue;
                    }
                    let run = (a.clone(), b.clone());
                    if !ways.contains_key(&run) {
                        let ends = [from, to].map(|end| line.nearest(end).map(|nearest| nearest.0));
                        let way = ends[0]
                            .zip(ends[1])
                            .and_then(|(from, to)| line.way(from, to));
                        let why =
                            "the surface in the middle does not lead from one end to the other";
                        let Some(way) = way else {
                            match point.rule.is_picked() {
                                true => finds.lose(&[name], failed(why)),
                                false => finds.said.push(without(why)),
                            }
                            continue;
                        };
                        ways.insert(run.clone(), way);
                    }
                    let way = &ways[&run];
                    let out = self.outwards(way, ahead(from, to));
                    let high: Vec<f64> = way
                        .iter()
                        .map(|station| times(minus(station.at, from), out))
                        .collect();
                    if matches!(point.rule, Rule::Hollow(..)) {
                        let deepest = (0..way.len())
                            .min_by(|&i, &j| high[i].total_cmp(&high[j]))
                            .unwrap_or(0);
                        if -high[deepest] < SHALLOW {
                            finds.said.push(format!(
                                "{name}: there is hardly a hollow here, so the place is unclear"
                            ));
                        }
                        vec![way[deepest].spot]
                    } else {
                        let pick = self.flat(pick);
                        let to = |i: usize| apart(way[i].at, pick);
                        let snapped = (0..way.len())
                            .min_by(|&i, &j| to(i).total_cmp(&to(j)))
                            .unwrap_or(0);
                        if to(snapped) > OFF {
                            let off = to(snapped);
                            finds.said.push(format!(
                                "{name}: the picked place is {off:.2} units off the surface"
                            ));
                        }
                        finds.picks.push((name.clone(), way[snapped].spot));
                        let from = way[snapped].at;
                        let bulges = (WIDE..way.len().saturating_sub(WIDE)).filter(|&i| {
                            let around = high[i - WIDE..=i + WIDE]
                                .iter()
                                .copied()
                                .fold(f64::MIN, f64::max);
                            high[i] >= around - 1e-12 && apart(way[i].at, from) < NEAR
                        });
                        let found = bulges.min_by(|&i, &j| {
                            apart(way[i].at, from).total_cmp(&apart(way[j].at, from))
                        });
                        let Some(found) = found else {
                            finds.lose(
                                &[name],
                                failed("nothing bulges near this place; pick it again"),
                            );
                            continue;
                        };
                        if let Some((before, other)) =
                            passed.get(&run).filter(|(before, _)| found <= *before)
                        {
                            let what = match found == *before {
                                true => format!("{name} and {other} are at the same place"),
                                false => format!(
                                    "{name} comes before {other}, but the rules have it after"
                                ),
                            };
                            let instead = "pick them again, or leave one out with: modelique mesh mold mark --drop <name>";
                            finds.lose(&[name, other], format!("{what}; {instead}"));
                            continue;
                        }
                        passed.insert(run, (found, name.clone()));
                        vec![way[found].spot]
                    }
                }
                Rule::Cross(a, b) => {
                    let across = |k: usize| {
                        let place = |name: &str| {
                            finds
                                .places(name, self.co)
                                .map(|at| at[k.min(at.len() - 1)])
                        };
                        let (a, b) = (place(a)?, place(b)?);
                        let up = self.frame.up;
                        self.look(add(a, scale(up, dot(up, sub(b, a)))), self.frame.front)
                            .map(|found| found.1)
                    };
                    let Some(found) = (0..count).map(across).collect::<Option<_>>() else {
                        finds.said.push(without("there is no surface there"));
                        continue;
                    };
                    found
                }
                Rule::Ray(center, [side, up]) => {
                    let first = |name: &str| finds.point(name).map(|spots| spots[0].of(self.co));
                    let center = rules
                        .center(center)
                        .and_then(|center| self.center(center, first));
                    let Some(center) = center else {
                        finds
                            .said
                            .push(without("the shape has no middle at that height"));
                        continue;
                    };
                    let (side, up) = (side.to_radians(), up.to_radians());
                    let way =
                        self.frame
                            .way([side.cos() * up.cos(), up.sin(), side.sin() * up.cos()]);
                    let far = |&side: &Side| {
                        let way = self.frame.way_on(way, side);
                        Some(self.outside(center, way)?.spot)
                    };
                    let Some(mut found) = sides.iter().map(far).collect::<Option<Vec<Spot>>>()
                    else {
                        finds.said.push(without("there is no surface that way"));
                        continue;
                    };
                    // One that goes nowhere to the side is in the middle, and there once.
                    if dot(way, self.frame.out).abs() < 1e-9 {
                        found.truncate(1);
                        finds.points.push((name.clone(), found));
                        continue;
                    }
                    found
                }
                Rule::Outline(a, gap) => {
                    let from = finds
                        .point(a)
                        .ok_or_else(|| failed("an outline is found from a point"))?[0]
                        .of(self.co);
                    let from = if rules.middle {
                        self.frame.drop(from)
                    } else {
                        from
                    };
                    let end = |&side: &Side| self.outline(from, side, *gap);
                    let Some(found) = sides.iter().map(end).collect::<Option<_>>() else {
                        finds.said.push(without("there is no surface there"));
                        continue;
                    };
                    found
                }
            };
            let mut spots: Vec<Spot> = spots;
            if both && !point.on_line {
                spots.truncate(1);
                spots.push(self.image(&spots[0]));
            }
            finds.points.push((name.clone(), spots));
        }
        Ok(finds)
    }

    // Of the two ways square to a line, the one that the surface along it looks.
    fn outwards(&self, way: &[Station], out: Flat) -> Flat {
        let looks = way.iter().map(|station| {
            let normal = station.spot.normal(self.co);
            times(
                [dot(self.frame.front, normal), dot(self.frame.up, normal)],
                out,
            )
        });
        if looks.sum::<f64>() * self.outward < 0.0 {
            [-out[0], -out[1]]
        } else {
            out
        }
    }

    fn far(&self, pick: V3, way: V3) -> Option<Spot> {
        let reach = NEAR * self.frame.unit;
        let near = self
            .skin
            .iter()
            .flat_map(|corners| (0..3).map(move |k| (corners, k)));
        let near = near.filter(|(corners, k)| distance(self.co[corners[*k]], pick) <= reach);
        let high = |(corners, k): &(&[usize; 3], usize)| dot(self.co[corners[*k]], way);
        let (corners, k) = near.max_by(|a, b| high(a).total_cmp(&high(b)))?;
        let mut parts = ZERO;
        parts[k] = 1.0;
        Some(Spot {
            corners: *corners,
            parts,
        })
    }

    // Outwards from the middle, as high as the given place, until the skin seen from the front
    // ends.
    fn outline(&self, from: V3, side: Side, gap: f64) -> Option<Spot> {
        let Frame {
            front, out, unit, ..
        } = self.frame;
        let out = self.frame.way_on(out, side);
        let there = |far: f64| self.look(add(from, scale(out, far * STRIDE * unit)), front);
        let look = |step: usize| there(step as f64);
        let deep = |p: V3| dot(p, front);
        let mut step = 0;
        let mut at = look(0);
        loop {
            let next = look(step + 1);
            if let (Some(here), Some(there)) = (at, next)
                && deep(here.0) - deep(there.0) < DROP * unit
            {
                let lower = |a: usize, b: usize| Some((deep(look(a)?.0) - deep(look(b)?.0)) / unit);
                if step as f64 * STRIDE > INNER
                    && lower(step - BEND, step).is_some_and(|by| by > VALLEY[0])
                    && lower(step, step + BEND).is_some_and(|by| by < VALLEY[1])
                {
                    return Some(here.1);
                }
                (step, at) = (step + 1, next);
                continue;
            }
            // The skin ends here, unless it goes on behind a gap.
            let back = (step + 1..step + 1 + (gap / STRIDE) as usize).find_map(|other| {
                let there = look(other)?;
                let level = at.is_none_or(|here| deep(there.0) > deep(here.0) - BEHIND * unit);
                level.then_some((other, there))
            });
            match back.filter(|_| step as f64 * STRIDE < INNER) {
                Some((other, there)) => (step, at) = (other, Some(there)),
                // Just before the end the surface goes back steeply, so how far back it is there
                // takes a closer look.
                None => {
                    let (mut on, mut off, mut last) = (step as f64, step as f64 + 1.0, at?);
                    for _ in 0..CLOSER {
                        let half = 0.5 * (on + off);
                        match there(half).filter(|next| deep(last.0) - deep(next.0) < DROP * unit) {
                            Some(next) => (on, last) = (half, next),
                            None => off = half,
                        }
                    }
                    return Some(last.1);
                }
            }
        }
    }
}
