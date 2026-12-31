/* BLOCK_HEADER_BEGIN =======================================================================
File    : line.rs
Updated : 2026-12-31

# Description
Where the lines of the plan go: through picked places, around where a plane cuts, along edges of
the mesh, or so far beside another line.  Every line is laid once, as many small steps on the
ground (`Run`). The points on it are its stops, and what is between two of them is a `Piece`.
The sides of regions and bands are made up of pieces, so what shares a piece shares its points.

# Notes and constraints
Points are named as in the plan; `#` before a number stands for a point of the mesh, here
by its place in the arrays.
========================================================================= BLOCK_HEADER_END */

use std::collections::HashMap;
use std::rc::Rc;

use modelique_mesh::length::{even, long};
use modelique_mesh::line::{Stop, round};
use modelique_mesh::mesh::{Mesh, steps};
use modelique_mesh::vec3::*;
use modelique_mesh::working::Working;

use crate::ground::Ground;
use crate::plan::{Course, Part, Plan, Shape, across, end_of, number};
use crate::walk::Walk;

// --------------------------------------------------------------------------------
/// Cells: how long the steps of a line are at most, and how far around a place
/// its surroundings say where the surface looks.
// --------------------------------------------------------------------------------
const STEP: f64 = 1.0 / 6.0;
const AROUND: f64 = 0.25;

// --------------------------------------------------------------------------------
/// How large the form that a band follows is at least, of its width, and how
/// far it goes on at once, of that.
// --------------------------------------------------------------------------------
const FORM: f64 = 0.25;
const STRIDE: f64 = 0.25;

// --------------------------------------------------------------------------------
/// How far a cut has to reach to the one side of the middle to go around both
/// halves, of as far as to the other.
// --------------------------------------------------------------------------------
const BOTH: f64 = 0.1;

// --------------------------------------------------------------------------------
/// How many times as long as the shortest way between two points the next one
/// has to be for no doubt which is meant.
// --------------------------------------------------------------------------------
const CLEAR: f64 = 1.5;

// --------------------------------------------------------------------------------
/// What stands between a line and which end of it, where that has no name in
/// the plan. No name there has it.
// --------------------------------------------------------------------------------
const END: char = ' ';

// ------------------------------------------------------------
/// How many times the width of a bell its far end is away.
// ------------------------------------------------------------
const TAIL: f64 = 4.0;

// ============================================================
/// A line as it lies on the ground.
// ============================================================
pub struct Run {
    // ------------------------------------------------------------
    /// Its places on the ground.
    // ------------------------------------------------------------
    pub places: Vec<V3>,

    // ------------------------------------------------------------
    /// Where the surface looks at each.
    // ------------------------------------------------------------
    pub looks: Vec<V3>,

    // ------------------------------------------------------------
    /// Whether it goes round.
    // ------------------------------------------------------------
    pub closed: bool,

    // ------------------------------------------------------------
    /// The points on it: which place, and the name.
    // ------------------------------------------------------------
    pub stops: Vec<(usize, String)>,

    // ------------------------------------------------------------
    /// For a line of the mesh the points that the places are.
    // ------------------------------------------------------------
    pub points: Option<Vec<usize>>,
}

// ================================================================================
/// The part of a line from one stop to the next. On a closed line with one
/// stop it goes all around.
// ================================================================================
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Piece {
    // ------------------------------------------------------------
    /// The line that it is a piece of.
    // ------------------------------------------------------------
    pub line: String,

    // ------------------------------------------------------------
    /// The point where it begins.
    // ------------------------------------------------------------
    pub from: String,

    // ------------------------------------------------------------
    /// The point where it ends.
    // ------------------------------------------------------------
    pub to: String,
}

// ============================================================
/// The places of a piece.
// ============================================================
pub struct Stretch {
    // ------------------------------------------------------------
    /// Its places, from one end to the other.
    // ------------------------------------------------------------
    pub places: Vec<V3>,

    // ------------------------------------------------------------
    /// Where the surface looks at each.
    // ------------------------------------------------------------
    pub looks: Vec<V3>,

    // ------------------------------------------------------------
    /// Its points, if it is a line of the mesh.
    // ------------------------------------------------------------
    pub points: Option<Vec<usize>>,
}

// ================================================================================
/// A piece that is gone along, and whether it is from its beginning to its
/// end.
// ================================================================================
pub type Pass = (Piece, bool);

// ------------------------------------------------------------
/// Where a pass begins and ends.
// ------------------------------------------------------------
pub fn ends((piece, ahead): &Pass) -> (&str, &str) {
    if *ahead {
        (&piece.from, &piece.to)
    } else {
        (&piece.to, &piece.from)
    }
}

// ------------------------------------------------------------
/// Which way a line goes on at one of its places.
// ------------------------------------------------------------
fn way_at(line: &[V3], closed: bool, k: usize) -> V3 {
    let count = line.len();
    match closed {
        true => sub(line[(k + 1) % count], line[(k + count - 1) % count]),
        false => sub(line[(k + 1).min(count - 1)], line[k.saturating_sub(1)]),
    }
}

// ------------------------------------------------------------
/// The same way back.
// ------------------------------------------------------------
pub fn back(side: &[Pass]) -> Vec<Pass> {
    side.iter()
        .rev()
        .map(|(piece, ahead)| (piece.clone(), !ahead))
        .collect()
}

// ============================================================
/// What goes around a part.
// ============================================================
pub enum Sides {
    // ------------------------------------------------------------
    /// Four sides, one after the other.
    // ------------------------------------------------------------
    Four([Vec<Pass>; 4]),

    // ------------------------------------------------------------
    /// Two closed lines.
    // ------------------------------------------------------------
    Round([Vec<Pass>; 2]),
}

impl Sides {
    // --------------------------------------------------------------------------------
    /// Everything around it in turn: one round of all four sides, or each of the
    /// two lines.
    // --------------------------------------------------------------------------------
    pub fn rounds(&self) -> Vec<Vec<Pass>> {
        match self {
            Sides::Four(sides) => vec![sides.concat()],
            Sides::Round(lines) => lines.to_vec(),
        }
    }
}

// ============================================================
/// A place that was picked.
// ============================================================
#[derive(Clone, Copy)]
pub struct Pick {
    // ------------------------------------------------------------
    /// Where the point is.
    // ------------------------------------------------------------
    pub at: V3,

    // ------------------------------------------------------------
    /// Where the face looks that was hit.
    // ------------------------------------------------------------
    pub normal: V3,

    // ------------------------------------------------------------
    /// Which way one looked at it.
    // ------------------------------------------------------------
    pub way: V3,
}

// ============================================================
/// A point of the plan on the ground.
// ============================================================
#[derive(Clone, Copy)]
struct Stand {
    at: V3,
    looks: V3,
    middle: bool,
}

// ======================================================================
/// The lines of a plan, laid on the ground as they are asked for.
// ======================================================================
pub struct Lines<'a> {
    // ------------------------------------------------------------
    /// The working mesh.
    // ------------------------------------------------------------
    pub working: &'a Working,

    // ------------------------------------------------------------
    /// The plan.
    // ------------------------------------------------------------
    pub plan: &'a Plan,

    // ------------------------------------------------------------
    /// What the lines are laid on.
    // ------------------------------------------------------------
    pub ground: &'a Ground<'a>,

    // ------------------------------------------------------------
    /// The places that were picked.
    // ------------------------------------------------------------
    pub picks: &'a HashMap<String, Vec<Pick>>,

    // ------------------------------------------------------------
    /// How wide a cell is.
    // ------------------------------------------------------------
    pub cell: f64,
    runs: HashMap<String, Rc<Run>>,

    // ----------------------------------------------------------------------
    /// For each band that goes out from one line the way it took.
    // ----------------------------------------------------------------------
    walks: HashMap<String, Rc<Walk>>,

    // ----------------------------------------------------------------------
    /// Those that are being laid, to notice a line that rests on itself.
    // ----------------------------------------------------------------------
    laying: Vec<String>,

    // ------------------------------------------------------------
    /// What there is to tell.
    // ------------------------------------------------------------
    pub said: Vec<String>,
}

impl<'a> Lines<'a> {
    // ------------------------------------------------------------
    /// Nothing is laid yet.
    // ------------------------------------------------------------
    pub fn new(
        working: &'a Working,
        plan: &'a Plan,
        ground: &'a Ground<'a>,
        picks: &'a HashMap<String, Vec<Pick>>,
        cell: f64,
    ) -> Lines<'a> {
        Lines {
            working,
            plan,
            ground,
            picks,
            cell,
            runs: HashMap::new(),
            walks: HashMap::new(),
            laying: Vec::new(),
            said: Vec::new(),
        }
    }

    fn around(&self) -> f64 {
        AROUND * self.cell
    }

    // ------------------------------------------------------------
    /// Say something once.
    // ------------------------------------------------------------
    fn say(&mut self, said: String) {
        if !self.said.contains(&said) {
            self.said.push(said);
        }
    }

    // ------------------------------------------------------------ points

    // ------------------------------------------------------------
    /// Where a point of the plan is.
    // ------------------------------------------------------------
    pub fn place(&mut self, name: &str) -> Result<V3, String> {
        Ok(self.point(name)?.at)
    }

    fn point(&mut self, name: &str) -> Result<Stand, String> {
        if let Some(v) = number(name) {
            let count = self.working.co.len();
            let at = *self
                .working
                .co
                .get(v)
                .ok_or_else(|| format!("{name}: the mesh has only {count} points"))?;
            if self.ground.aside(at) < 0.0 && !self.ground.in_middle(at) {
                let twin = self.working.twins[v].map_or(String::new(), |twin| {
                    format!("; write #{}, its image", self.working.number(twin))
                });
                return Err(format!(
                    "{name} is not on the half that faces are made on{twin}"
                ));
            }
            return Ok(Stand {
                at,
                looks: self.ground.facing_at(self.working, v),
                middle: self.ground.in_middle(at),
            });
        }
        let line = match (name.rsplit_once('.'), name.rsplit_once(END)) {
            (Some((_, band)), _) => Some(end_of(band)),
            (_, Some((line, _))) => Some(line.into()),
            _ => self.plan.on(name).map(String::from),
        };
        if let Some(line) = line {
            let run = self.lay(&line)?;
            let stop = run.stops.iter().find(|stop| stop.1 == name);
            let &(k, _) = stop.ok_or_else(|| format!("there is no point {name} on {line}"))?;
            let (at, middle) = (run.places[k], self.ground.in_middle(run.places[k]));
            return Ok(Stand {
                at,
                looks: run.looks[k],
                middle,
            });
        }
        let pick = self.picked(name)?[0];
        let middle = self.plan.middle(name);
        let looks = self.looks(&pick);
        // What is picked on the other half stands for its image.
        let (at, looks) = match !middle && self.ground.aside(pick.at) < 0.0 {
            true => self.ground.onto(
                self.ground.flip(pick.at),
                self.ground.flip_way(looks),
                self.around(),
            ),
            false => (pick.at, looks),
        };
        let (at, looks) = if middle {
            self.ground.flat(at, looks, self.around())
        } else {
            (at, looks)
        };
        Ok(Stand { at, looks, middle })
    }

    fn picked(&self, name: &str) -> Result<&'a [Pick], String> {
        let picks = self
            .picks
            .get(name)
            .ok_or_else(|| format!("{name} is not marked yet"))?;
        Ok(picks)
    }

    // ------------------------------------------------------------
    /// Where the surface looks around a pick.
    // ------------------------------------------------------------
    fn looks(&self, pick: &Pick) -> V3 {
        self.ground.onto(pick.at, pick.normal, self.around()).1
    }

    // ------------------------------------------------------------ lines

    // ------------------------------------------------------------
    /// A line of the plan, or the other side of a band.
    // ------------------------------------------------------------
    pub fn lay(&mut self, name: &str) -> Result<Rc<Run>, String> {
        if let Some(run) = self.runs.get(name) {
            return Ok(run.clone());
        }
        if self.laying.iter().any(|other| other == name) {
            return Err(format!(
                "{} rest on each other; say with toward which way the band goes",
                self.laying.join(", ")
            ));
        }
        self.laying.push(name.into());
        let run = self.laid(name);
        self.laying.pop();
        let run = Rc::new(run?);
        self.runs.insert(name.into(), run.clone());
        Ok(run)
    }

    fn laid(&mut self, name: &str) -> Result<Run, String> {
        let plan = self.plan;
        let (mut run, named) = match (plan.band_of(name), plan.line(name).map(|line| &line.course))
        {
            (Some(band), _) => (self.beside(band)?, true),
            (_, Some(Course::Cut)) => (self.cut(name)?, false),
            (
                _,
                Some(Course::Through {
                    points,
                    sharp,
                    closed,
                }),
            ) => (self.through(points, sharp, *closed)?, true),
            (_, Some(Course::Mesh { points, closed })) => (self.along(points, *closed)?, true),
            _ => return Err(format!("there is no line {name}")),
        };
        let last = run.places.len() - 1;
        for point in plan
            .points_on(name)
            .into_iter()
            .filter(|point| self.picks.contains_key(*point))
        {
            let (at, middle) = (self.picked(point)?[0].at, plan.middle(point));
            let at = if !middle && self.ground.aside(at) < 0.0 {
                self.ground.flip(at)
            } else {
                at
            };
            let far = |k: &usize| distance(run.places[*k], at);
            let own = |k: &usize| {
                !middle || ([0, last].contains(k) && self.ground.in_middle(run.places[*k]))
            };
            let near = (0..=last)
                .filter(own)
                .min_by(|a, b| far(a).total_cmp(&far(b)));
            let k = near.ok_or_else(|| format!("{name} has no end in the middle for {point}"))?;
            if let Some((_, other)) = run.stops.iter().find(|stop| stop.0 == k) {
                return Err(format!(
                    "{point} and {other} are at the same place on {name}"
                ));
            }
            run.stops.push((k, point.into()));
        }
        // Ends without a point of the plan are stops too, and a closed line has at least one.
        if !named {
            let ends = match (run.closed, run.stops.is_empty()) {
                (true, false) => vec![],
                (true, true) => vec![(0, "first")],
                (false, _) => vec![(0, "first"), (last, "last")],
            };
            for (k, end) in ends {
                if run.stops.iter().all(|stop| stop.0 != k) {
                    run.stops.push((k, format!("{name}{END}{end}")));
                }
            }
        }
        run.stops.sort_by_key(|stop| stop.0);
        Ok(run)
    }

    // --------------------------------------------------------------------------------
    /// Through points one after the other. Where it comes to the middle it goes on
    /// on the other half as its own image.
    // --------------------------------------------------------------------------------
    fn through(
        &mut self,
        points: &[String],
        sharp: &[String],
        closed: bool,
    ) -> Result<Run, String> {
        let mut names = points.to_vec();
        let mut stands = names
            .iter()
            .map(|name| self.point(name))
            .collect::<Result<Vec<Stand>, String>>()?;
        let start = stands.iter().position(|stand| stand.middle);
        let (ground, around, step) = (self.ground, self.around(), STEP * self.cell);
        let stop = |stand: &Stand, name: &String| Stop {
            at: stand.at,
            looks: stand.looks,
            corner: sharp.contains(name),
        };
        let onto = |at: V3, looks: V3| ground.onto(at, looks, around);
        let flat = |at: V3, looks: V3| ground.flat(at, looks, around);
        let image = |stop: &Stop| Stop {
            at: ground.flip(stop.at),
            looks: ground.flip_way(stop.looks),
            ..*stop
        };
        let done = |line: Vec<Stop>, closed: bool, stops: Vec<(usize, String)>| {
            let (places, looks) = line.iter().map(|stop| (stop.at, stop.looks)).unzip();
            Run {
                places,
                looks,
                closed,
                stops,
                points: None,
            }
        };
        let Some(start) = start else {
            let stops: Vec<Stop> = stands
                .iter()
                .zip(&names)
                .map(|(stand, name)| stop(stand, name))
                .collect();
            let (line, kept) = round(&stops, closed, step, onto);
            return Ok(done(line, closed, kept.into_iter().zip(names).collect()));
        };
        if closed {
            // From the middle around and back to it.
            stands.rotate_left(start);
            names.rotate_left(start);
            stands.push(stands[0]);
            names.push(names[0].clone());
        }
        let stops: Vec<Stop> = stands
            .iter()
            .zip(&names)
            .map(|(stand, name)| stop(stand, name))
            .collect();
        let last = stops.len() - 1;
        let within = |k: usize| stands[k].middle && stands[k + 1].middle;
        let (mut line, mut kept) = (vec![stops[0]], vec![0]);
        let mut from = 0;
        while from < last {
            // As far as it stays in the middle, or until it comes to it again.
            let flat_here = within(from);
            let mut to = from + 1;
            while to < last
                && if flat_here {
                    within(to)
                } else {
                    !stands[to].middle
                }
            {
                to += 1;
            }
            let own = &stops[from..=to];
            let (part, at) = if flat_here {
                round(own, false, step, flat)
            } else {
                let images: Vec<Stop> = own[1..].iter().rev().map(image).collect();
                match (stands[from].middle, stands[to].middle) {
                    (true, true) => round(&[own, &images[1..]].concat(), true, step, onto),
                    (true, false) => {
                        let (line, at) = round(&[&images, own].concat(), false, step, onto);
                        (
                            line[at[images.len()]..].to_vec(),
                            at[images.len()..]
                                .iter()
                                .map(|k| k - at[images.len()])
                                .collect(),
                        )
                    }
                    (false, true) => {
                        let images: Vec<Stop> =
                            own[..own.len() - 1].iter().rev().map(image).collect();
                        round(&[own, &images].concat(), false, step, onto)
                    }
                    (false, false) => round(own, false, step, onto),
                }
            };
            let begin = line.len() - 1;
            line.extend(&part[1..=at[own.len() - 1]]);
            kept.extend(at[1..own.len()].iter().map(|k| begin + k));
            from = to;
        }
        if closed {
            line.pop();
            kept.pop();
            names.pop();
        }
        Ok(done(line, closed, kept.into_iter().zip(names).collect()))
    }

    // --------------------------------------------------------------------------------
    /// Around, where the plane through two picks and along the line of sight cuts
    /// the source.
    // --------------------------------------------------------------------------------
    fn cut(&mut self, name: &str) -> Result<Run, String> {
        let &[a, b] = self.picked(name)? else {
            return Err(format!("{name} is cut between two places"));
        };
        let ground = self.ground;
        let normal = cross(sub(b.at, a.at), add(a.way, b.way));
        if norm(normal) < 1e-9 * ground.wide {
            return Err(format!(
                "{name}: its two places are at the same pixel, or one behind the other"
            ));
        }
        let (mut on, mut normal) = (scale(add(a.at, b.at), 0.5), unit(normal));
        // The line around that both were picked on, and not one of a part beside or within it.
        let nearest = |on: V3, normal: V3| {
            let far = |(run, _): &(Vec<V3>, bool)| {
                let to = |at: V3| {
                    run.iter()
                        .map(|&place| distance(place, at))
                        .fold(f64::MAX, f64::min)
                };
                to(a.at).max(to(b.at))
            };
            let runs = ground
                .cut(on, normal)
                .into_iter()
                .filter(|(run, _)| run.len() > 2);
            runs.min_by(|one, other| far(one).total_cmp(&far(other)))
        };
        let nothing = || format!("{name}: there is nothing to cut between its two places");
        let (mut run, mut closed) = nearest(on, normal).ok_or_else(nothing)?;
        let reach = |run: &[V3], side: f64| {
            run.iter()
                .map(|&at| ground.aside(at) * side)
                .fold(f64::MIN, f64::max)
        };
        let sides = [reach(&run, 1.0), reach(&run, -1.0)];
        let both =
            ground.mirror.is_some() && sides[0].min(sides[1]) > BOTH * sides[0].max(sides[1]);
        if both {
            // Straight across the middle, so that both halves come out alike.
            normal = ground.along_middle(normal);
            if norm(normal) < 0.5 {
                return Err(format!(
                    "{name} runs along the middle; draw it as a line from point to point"
                ));
            }
            (on, normal) = (ground.middled(on), unit(normal));
            (run, closed) = nearest(on, normal).ok_or_else(nothing)?;
        }
        if !closed {
            self.say(format!(
                "{name}: the source is open there, so the line does not close"
            ));
        }
        let mut places = if both { ground.half(&run, closed) } else { run };
        let around = closed && !both;
        if places.len() < 3 {
            return Err(nothing());
        }
        if around {
            // Lines cut from the same side begin beside each other.
            let far = |k: &usize| distance(places[*k], a.at);
            let start = (0..places.len())
                .min_by(|x, y| far(x).total_cmp(&far(y)))
                .unwrap_or(0);
            places.rotate_left(start);
            places.push(places[0]);
        }
        let count = (long(&places, false) / (STEP * self.cell)).ceil().max(8.0) as usize + 1;
        let mut places = even(&places, count);
        if around {
            places.pop();
        }
        let toward = self.looks(&a);
        let other = !both && ground.aside(places[0]) < 0.0;
        // Each place looks out as the picks do. One looks along the plane, square to the line, and to the same side of
        // it all the way.
        let count = places.len();
        let mut run = Run {
            places,
            looks: Vec::new(),
            closed: around,
            stops: Vec::new(),
            points: None,
        };
        let line = self.evened(&run.places, &run, self.cell, true);
        let way = |k: usize| way_at(&line, around, k);
        let places = &run.places;
        let first = (0..count)
            .min_by(|&x, &y| distance(places[x], a.at).total_cmp(&distance(places[y], a.at)))
            .unwrap_or(0);
        let side = dot(cross(way(first), normal), toward).signum();
        let looks: Vec<V3> = (0..count)
            .map(|k| {
                ground
                    .onto(
                        places[k],
                        unit(scale(cross(way(k), normal), side)),
                        self.around(),
                    )
                    .1
            })
            .collect();
        run.looks = looks;
        if other {
            for (at, looks) in run.places.iter_mut().zip(&mut run.looks) {
                (*at, *looks) =
                    ground.onto(ground.flip(*at), ground.flip_way(*looks), self.around());
            }
        }
        Ok(run)
    }

    // ----------------------------------------------------------------------
    /// Along edges of the mesh, straight from each point to the next.
    // ----------------------------------------------------------------------
    fn along(&mut self, points: &[String], closed: bool) -> Result<Run, String> {
        points
            .iter()
            .try_for_each(|name| self.point(name).map(drop))?;
        let line = on_mesh(self.working, points, closed)?;
        let at = |name: &String| line.iter().position(|&v| number(name) == Some(v));
        let stops = points
            .iter()
            .filter_map(|name| Some((at(name)?, name.clone())))
            .collect();
        self.of_mesh(line, closed, stops)
    }

    // ------------------------------------------------------------
    /// A run of points of the mesh as a line.
    // ------------------------------------------------------------
    fn of_mesh(
        &mut self,
        points: Vec<usize>,
        closed: bool,
        stops: Vec<(usize, String)>,
    ) -> Result<Run, String> {
        let stands = points
            .iter()
            .map(|v| self.point(&format!("#{v}")))
            .collect::<Result<Vec<Stand>, String>>()?;
        let (places, looks) = stands.iter().map(|stand| (stand.at, stand.looks)).unzip();
        Ok(Run {
            places,
            looks,
            closed,
            stops,
            points: Some(points),
        })
    }

    // ------------------------------------------------------------ beside a line

    // --------------------------------------------------------------------------------
    /// A line evened out along itself over about `over`. Past the middle it goes
    /// on as its own image; past any other end, places go on straight and ways
    /// stay as they are.
    // --------------------------------------------------------------------------------
    fn evened(&self, values: &[V3], run: &Run, over: f64, places: bool) -> Vec<V3> {
        let (count, ground) = (values.len() as isize, self.ground);
        let apart = long(&run.places, run.closed) / (count - 1) as f64;
        let bell = over / apart.max(1e-300);
        let reach = ((TAIL * bell) as isize).min(count - 1);
        let ends = [0, run.places.len() - 1].map(|k| ground.in_middle(run.places[k]));
        let value = |k: isize| {
            if run.closed {
                return values[k.rem_euclid(count) as usize];
            }
            let (end, inner, image) = match k {
                k if k < 0 => (0, -k, ends[0]),
                k if k >= count => (count - 1, 2 * (count - 1) - k, ends[1]),
                _ => return values[k as usize],
            };
            let inner = values[inner.max(0) as usize];
            match (image, places) {
                (true, true) => ground.flip(inner),
                (true, false) => ground.flip_way(inner),
                (false, true) => sub(scale(values[end as usize], 2.0), inner),
                (false, false) => inner,
            }
        };
        let weights: Vec<f64> = (-reach..=reach)
            .map(|k| (-0.5 * (k as f64 / bell).powi(2)).exp())
            .collect();
        let whole: f64 = weights.iter().sum();
        let one = |k: isize| {
            let sum = weights
                .iter()
                .zip(-reach..)
                .fold(ZERO, |sum, (&weight, off)| {
                    add(sum, scale(value(k + off), weight))
                });
            scale(sum, 1.0 / whole)
        };
        (0..count).map(one).collect()
    }

    // --------------------------------------------------------------------------------
    /// For each place of a line the way along the surface to its left, evened out,
    /// so that a band follows the large form and not the folds.
    // --------------------------------------------------------------------------------
    fn aside(&self, run: &Run, over: f64) -> (Vec<V3>, Vec<V3>) {
        let count = run.places.len();
        let line = self.evened(&run.places, run, over, true);
        let looks: Vec<V3> = self
            .evened(&run.looks, run, over, false)
            .into_iter()
            .map(unit)
            .collect();
        let left: Vec<V3> = (0..count)
            .map(|k| unit(cross(looks[k], unit(way_at(&line, run.closed, k)))))
            .collect();
        (
            self.evened(&left, run, over, false)
                .into_iter()
                .map(unit)
                .collect(),
            looks,
        )
    }

    // ------------------------------------------------------------
    /// The other side of a band that has one line.
    // ------------------------------------------------------------
    fn beside(&mut self, band: &Part) -> Result<Run, String> {
        let Shape::Band {
            line, rows, width, ..
        } = &band.shape
        else {
            unreachable!("a region has no other side")
        };
        let run = self.lay(line)?;
        let width = width.unwrap_or(rows.unwrap_or(1) as f64 * self.cell);
        let side = self.side(band, line, &run)?;
        // How large the form is that it follows: a groove or a fold that is small beside its width does not turn it,
        // but one as large as it does.
        let form = self.cell.clamp(width * FORM, width);
        let strides = (width / (STRIDE * form)).ceil().max(4.0);
        let mut now = Run {
            places: run.places.clone(),
            looks: run.looks.clone(),
            stops: Vec::new(),
            points: None,
            ..*run
        };
        let last = now.places.len() - 1;
        let row = |run: &Run| {
            run.places
                .iter()
                .copied()
                .zip(run.looks.iter().copied())
                .collect()
        };
        let mut walk = Walk {
            rows: vec![row(&now)],
            closed: now.closed,
        };
        for _ in 0..strides as usize {
            let (left, looks) = self.aside(&now, form);
            for k in 0..=last {
                let to = add(now.places[k], scale(left[k], side * width / strides));
                let middle =
                    !now.closed && (k == 0 || k == last) && self.ground.in_middle(now.places[k]);
                let (at, looks) = match middle {
                    true => self.ground.flat(to, looks[k], AROUND * form),
                    false => self.ground.onto(to, looks[k], AROUND * form),
                };
                (now.places[k], now.looks[k]) = (at, looks);
            }
            walk.rows.push(row(&now));
        }
        self.walks.insert(band.name.clone(), Rc::new(walk));
        now.stops = run
            .stops
            .iter()
            .map(|(k, name)| (*k, across(name, &band.name)))
            .collect();
        Ok(now)
    }

    // --------------------------------------------------------------------------------
    /// The way that a band took from its line. None when it lies between two
    /// lines, or is no band.
    // --------------------------------------------------------------------------------
    pub fn walk(&mut self, part: &Part) -> Result<Option<Rc<Walk>>, String> {
        if matches!(part.shape, Shape::Band { other: None, .. }) {
            self.lay(&end_of(&part.name))?;
        }
        Ok(self.walks.get(&part.name).cloned())
    }

    // --------------------------------------------------------------------------------
    /// To which side of its line a band goes: 1 for the left. That is where no
    /// other part is, or toward a point.
    // --------------------------------------------------------------------------------
    fn side(&mut self, band: &Part, line: &str, run: &Run) -> Result<f64, String> {
        let left = self.aside(run, self.cell).0;
        let to = |at: V3| {
            let far = |k: &usize| distance(run.places[*k], at);
            let near = (0..run.places.len())
                .min_by(|a, b| far(a).total_cmp(&far(b)))
                .unwrap_or(0);
            dot(left[near], sub(at, run.places[near])).signum()
        };
        let toward = |part: &Part| match &part.shape {
            Shape::Band { toward, .. } => toward.clone(),
            Shape::Region { .. } => None,
        };
        if let Some(name) = toward(band) {
            return Ok(to(self.place(&name)?));
        }
        let mut found = Vec::new();
        let plan = self.plan;
        for part in plan.parts.iter().filter(|part| part.name != band.name) {
            if !plan
                .needs(part)
                .iter()
                .all(|name| self.picks.contains_key(*name))
                || self.rests(part, &band.name)
            {
                continue;
            }
            let beside =
                matches!(&part.shape, Shape::Band { line: own, other: None, .. } if own == line);
            if beside {
                if let Some(name) = toward(part) {
                    found.push(to(self.place(&name)?));
                }
                continue;
            }
            let rounds = self.sides(part)?.rounds();
            if !rounds.iter().flatten().any(|(piece, _)| piece.line == line) {
                continue;
            }
            // The middle of what is around it apart from this line.
            let others: Vec<Piece> = rounds
                .into_iter()
                .flatten()
                .map(|pass| pass.0)
                .filter(|piece| piece.line != line)
                .collect();
            let mut places = Vec::new();
            for piece in &others {
                places.extend(self.stretch(piece)?.places);
            }
            if !places.is_empty() {
                found.push(to(scale(
                    places.iter().copied().fold(ZERO, add),
                    1.0 / places.len() as f64,
                )));
            }
        }
        match (found.contains(&1.0), found.contains(&-1.0)) {
            (true, false) => Ok(-1.0),
            (false, true) => Ok(1.0),
            (true, true) => Err(format!(
                "{}: there are parts on both sides of {line}, so there is no room for it",
                band.name
            )),
            (false, false) => Err(format!(
                "{}: there is room on both sides of {line}; say with toward <point> where it goes",
                band.name
            )),
        }
    }

    // ------------------------------------------------------------
    /// Whether a part cannot be laid before a band is.
    // ------------------------------------------------------------
    fn rests(&self, part: &Part, band: &str) -> bool {
        let plan = self.plan;
        let of_band = |name: &str| name.split('.').skip(1).any(|word| word == band);
        let line = |name: &String| {
            if name.rsplit_once('.').is_some_and(|(own, _)| own == band) {
                return true;
            }
            match plan.band_of(name) {
                Some(part) => self.rests(part, band),
                None => match plan.line(name).map(|line| &line.course) {
                    Some(Course::Through { points, .. }) => points.iter().any(|name| of_band(name)),
                    _ => false,
                },
            }
        };
        match &part.shape {
            Shape::Region { points, .. } => points
                .iter()
                .any(|name| of_band(name) || plan.on(name).is_some_and(|on| line(&on.to_string()))),
            Shape::Band {
                line: own, other, ..
            } => line(own) || other.as_ref().is_some_and(line),
        }
    }

    // ----------------------------------------------------------------------
    /// Whether a line is one half of a line around both halves.
    // ----------------------------------------------------------------------
    pub fn halved(&mut self, line: &str) -> Result<bool, String> {
        let run = self.lay(line)?;
        let ends = [run.places[0], run.places[run.places.len() - 1]];
        Ok(!run.closed && ends.iter().all(|&at| self.ground.in_middle(at)))
    }

    // --------------------------------------------------------------------------------
    /// A place put onto the ground, or with `flat` into the middle of it.
    // --------------------------------------------------------------------------------
    pub fn settled(&self, at: V3, looks: V3, flat: bool) -> (V3, V3) {
        match flat {
            true => self.ground.flat(at, looks, self.around()),
            false => self.ground.onto(at, looks, self.around()),
        }
    }

    // ------------------------------------------------------------ pieces and sides

    // ------------------------------------------------------------
    /// The pieces of a line in order.
    // ------------------------------------------------------------
    pub fn pieces(&mut self, line: &str) -> Result<Vec<Piece>, String> {
        let run = self.lay(line)?;
        let names: Vec<&String> = run.stops.iter().map(|stop| &stop.1).collect();
        let piece = |(from, to): (&String, &String)| Piece {
            line: line.into(),
            from: from.clone(),
            to: to.clone(),
        };
        Ok(steps(&names, run.closed).into_iter().map(piece).collect())
    }

    // ------------------------------------------------------------
    /// Where a piece goes.
    // ------------------------------------------------------------
    pub fn stretch(&mut self, piece: &Piece) -> Result<Stretch, String> {
        let run = self.lay(&piece.line)?;
        let at = |name: &String| {
            run.stops
                .iter()
                .find(|stop| stop.1 == *name)
                .map(|stop| stop.0)
        };
        let (from, to) = at(&piece.from)
            .zip(at(&piece.to))
            .ok_or_else(|| format!("{} has other points now", piece.line))?;
        let count = run.places.len();
        let to = if run.closed && to <= from {
            to + count
        } else {
            to
        };
        let own: Vec<usize> = (from..=to).map(|k| k % count).collect();
        let points = run
            .points
            .as_ref()
            .map(|points| own.iter().map(|&k| points[k]).collect());
        let of = |all: &[V3]| own.iter().map(|&k| all[k]).collect();
        Ok(Stretch {
            places: of(&run.places),
            looks: of(&run.looks),
            points,
        })
    }

    fn length(&mut self, way: &[Pass]) -> Result<f64, String> {
        way.iter()
            .map(|(piece, _)| self.stretch(piece).map(|own| long(&own.places, false)))
            .sum()
    }

    // --------------------------------------------------------------------------------
    /// From one point of the plan to another: along a line that has both, or else
    /// straight. Points in `others` are not passed.
    // --------------------------------------------------------------------------------
    fn between(
        &mut self,
        part: &str,
        a: &str,
        b: &str,
        others: &[String],
    ) -> Result<Vec<Pass>, String> {
        let plan = self.plan;
        let (mut found, mut passed) = (Vec::new(), None);
        for name in plan.all_lines() {
            if self.laying.contains(&name) || !self.may_have(&name, a) || !self.may_have(&name, b) {
                continue;
            }
            let run = self.lay(&name)?;
            let stops: Vec<&String> = run.stops.iter().map(|stop| &stop.1).collect();
            let at = |point: &str| stops.iter().position(|stop| *stop == point);
            let Some((i, j)) = at(a).zip(at(b)) else {
                continue;
            };
            let pieces = self.pieces(&name)?;
            let count = pieces.len();
            let ahead = |i: usize, j: usize| -> Vec<Pass> {
                let steps = if run.closed {
                    (j + count - i) % count
                } else {
                    j - i
                };
                (0..steps)
                    .map(|k| (pieces[(i + k) % count].clone(), true))
                    .collect()
            };
            let mut ways = Vec::new();
            if run.closed || i < j {
                ways.push(ahead(i, j));
            }
            if run.closed || i > j {
                ways.push(back(&ahead(j, i)));
            }
            for way in ways {
                let inner = way[1..].iter().map(|pass| ends(pass).0);
                match inner
                    .into_iter()
                    .find(|name| others.iter().any(|other| other == name))
                {
                    Some(name) => passed = Some((name.to_string(), pieces[0].line.clone())),
                    None => found.push(way),
                }
            }
        }
        if found.len() > 1 {
            let mut long = found
                .iter()
                .map(|way| self.length(way))
                .collect::<Result<Vec<f64>, String>>()?;
            let least = (0..found.len())
                .min_by(|&x, &y| long[x].total_cmp(&long[y]))
                .unwrap_or(0);
            let way = found.swap_remove(least);
            long.sort_by(f64::total_cmp);
            // A closed line has two ways between any two points, and mostly it is plain which one is meant.
            if long[1] < CLEAR * long[0] {
                self.say(format!(
                    "{part}: two ways go from {a} to {b} and are about as long; the one along {} was taken. \
                     Name a point between them to choose",
                    way[0].0.line
                ));
            }
            return Ok(way);
        }
        match (found.pop(), passed) {
            (Some(way), _) => Ok(way),
            (None, Some((name, line))) => Err(format!(
                "{part}: from {a} to {b} the line {line} comes past {name}, which is another point of it; \
                 name them in turn"
            )),
            (None, None) => self.straight(part, a, b, others),
        }
    }

    // --------------------------------------------------------------------------------
    /// Whether a point is on a line, as far as the plan says. A line is only laid
    /// when both ends may be on it.
    // --------------------------------------------------------------------------------
    fn may_have(&self, line: &str, point: &str) -> bool {
        if let Some(band) = self.plan.band_of(line) {
            return point
                .rsplit_once('.')
                .is_some_and(|(_, own)| own == band.name)
                || self.plan.on(point) == Some(line);
        }
        let named = match self.plan.line(line).map(|line| &line.course) {
            Some(Course::Through { points, .. } | Course::Mesh { points, .. }) => {
                points.iter().any(|other| other == point)
            }
            _ => false,
        };
        named || self.plan.on(point) == Some(line)
    }

    // --------------------------------------------------------------------------------
    /// A line that no row of the plan names. Whoever asks for the same two points
    /// gets the same one.
    // --------------------------------------------------------------------------------
    fn straight(
        &mut self,
        part: &str,
        a: &str,
        b: &str,
        others: &[String],
    ) -> Result<Vec<Pass>, String> {
        let (from, to) = if self.rank(a) < self.rank(b) {
            (a, b)
        } else {
            (b, a)
        };
        let name = format!("{from} to {to}");
        if !self.runs.contains_key(&name) {
            let run = match number(from).zip(number(to)) {
                Some((v, w)) => self.border(part, v, w, others)?,
                None => self.over(from, to)?,
            };
            let run =
                run.map_or_else(|| self.through(&[from.into(), to.into()], &[], false), Ok)?;
            self.runs.insert(name.clone(), Rc::new(run));
        }
        Ok(vec![(
            Piece {
                line: name,
                from: from.into(),
                to: to.into(),
            },
            a == from,
        )])
    }

    // --------------------------------------------------------------------------------
    /// Which of two stops comes first: by the rows of the plan, so that it does
    /// not matter what anything is called.
    // --------------------------------------------------------------------------------
    fn rank(&self, stop: &str) -> Vec<usize> {
        let plan = self.plan;
        let (own, bands) = match stop.split_once(END) {
            Some((line, end)) => {
                let (end, bands) = end.split_once('.').unwrap_or((end, ""));
                let line = plan.all_lines().iter().position(|name| name == line);
                ([2, line.unwrap_or(0), usize::from(end == "last")], bands)
            }
            None => {
                let (point, bands) = stop.split_once('.').unwrap_or((stop, ""));
                let of_plan = || {
                    [
                        0,
                        plan.picked().position(|name| name == point).unwrap_or(0),
                        0,
                    ]
                };
                (number(point).map_or_else(of_plan, |v| [1, v, 0]), bands)
            }
        };
        let bands = bands
            .split('.')
            .filter_map(|band| plan.parts.iter().position(|part| part.name == band));
        own.into_iter().chain(bands).collect()
    }

    // --------------------------------------------------------------------------------
    /// From a point of a line to the one across from it, the way that the band
    /// took.
    // --------------------------------------------------------------------------------
    fn over(&mut self, a: &str, b: &str) -> Result<Option<Run>, String> {
        let plan = self.plan;
        let from = |a: &str, b: &str| plan.parts.iter().find(|part| across(a, &part.name) == b);
        let (band, from, to) = match (from(a, b), from(b, a)) {
            (Some(band), _) => (band, a, b),
            (_, Some(band)) => (band, b, a),
            _ => return Ok(None),
        };
        let Some(walk) = self.walk(band)? else {
            return Ok(None);
        };
        let end = self.lay(&end_of(&band.name))?;
        let Some(stop) = end.stops.iter().find(|stop| stop.1 == to) else {
            return Ok(None);
        };
        let (mut places, mut looks) = walk.over(stop.0);
        let last = places.len() - 1;
        if from != a {
            places.reverse();
            looks.reverse();
        }
        let stops = vec![(0, a.into()), (last, b.into())];
        Ok(Some(Run {
            places,
            looks,
            closed: false,
            stops,
            points: None,
        }))
    }

    // --------------------------------------------------------------------------------
    /// The open border of the mesh between two of its points, if there is one.
    // --------------------------------------------------------------------------------
    fn border(
        &mut self,
        part: &str,
        a: usize,
        b: usize,
        others: &[String],
    ) -> Result<Option<Run>, String> {
        self.point(&format!("#{a}"))?;
        self.point(&format!("#{b}"))?;
        let open = |way: &Vec<usize>| {
            way.windows(2)
                .all(|edge| self.working.mesh.faces_at(edge[0], edge[1]).len() == 1)
        };
        // The other way around the hole has the other corners on it.
        let around: Vec<usize> = others.iter().filter_map(|name| number(name)).collect();
        let clean = |way: &Vec<usize>| !way[1..way.len() - 1].iter().any(|v| around.contains(v));
        let ways = ways(&self.working.mesh, a, b)
            .into_iter()
            .filter(open)
            .filter(clean)
            .collect();
        let way = shorter(self.working, ways).map_err(|ways| {
            format!("{part}: the border goes two ways from #{a} to #{b}; {ways}")
        })?;
        let Some(way) = way else { return Ok(None) };
        let stops = vec![(0, format!("#{a}")), (way.len() - 1, format!("#{b}"))];
        self.of_mesh(way, false, stops).map(Some)
    }

    // ------------------------------------------------------------
    /// What goes around a part.
    // ------------------------------------------------------------
    pub fn sides(&mut self, part: &Part) -> Result<Sides, String> {
        let name = &part.name;
        match &part.shape {
            Shape::Region {
                points, corners, ..
            } => {
                let count = points.len();
                let mut sides: [Vec<Pass>; 4] = Default::default();
                for (side, &from) in sides.iter_mut().zip(corners) {
                    for k in from.. {
                        let (a, b) = (&points[k % count], &points[(k + 1) % count]);
                        side.extend(self.between(name, a, b, points)?);
                        if corners.contains(&((k + 1) % count)) {
                            break;
                        }
                    }
                }
                Ok(Sides::Four(sides))
            }
            Shape::Band { line, other, .. } => {
                let other = other.clone().unwrap_or_else(|| end_of(name));
                let pass = |piece: Piece| (piece, true);
                let first: Vec<Pass> = self.pieces(line)?.into_iter().map(pass).collect();
                let second: Vec<Pass> = self.pieces(&other)?.into_iter().map(pass).collect();
                let (one, two) = (self.lay(line)?, self.lay(&other)?);
                if one.closed != two.closed {
                    let (closed, open) = if one.closed {
                        (line, &other)
                    } else {
                        (&other, line)
                    };
                    return Err(format!(
                        "{name}: {closed} is closed and {open} is not, so nothing fits between them"
                    ));
                }
                if one.closed {
                    return Ok(Sides::Round([first, second]));
                }
                // The ends that are nearer to each other belong together.
                let end = |run: &Run| [run.places[0], run.places[run.places.len() - 1]];
                let ([a, b], [c, d]) = (end(&one), end(&two));
                let turned = distance(a, d) + distance(b, c) < distance(a, c) + distance(b, d);
                let second = if turned { back(&second) } else { second };
                let corners = [&first, &second].map(|side| {
                    (
                        ends(&side[0]).0.to_string(),
                        ends(&side[side.len() - 1]).1.to_string(),
                    )
                });
                let [(a, b), (c, d)] = corners;
                if a == c || b == d {
                    return Err(format!(
                        "{name}: its two lines meet at {}",
                        if a == c { a } else { b }
                    ));
                }
                let around = [&a, &b, &c, &d].map(String::clone);
                let ahead = self.between(name, &b, &d, &around)?;
                let home = self.between(name, &c, &a, &around)?;
                Ok(Sides::Four([first, ahead, back(&second), home]))
            }
        }
    }
}

// --------------------------------------------------------------------------------
/// Every way from one point of the mesh to another that goes straight on, or
/// along an open border.
// --------------------------------------------------------------------------------
fn ways(mesh: &Mesh, a: usize, b: usize) -> Vec<Vec<usize>> {
    let way = |&w: &usize| {
        let mut line = match mesh.faces_at(a, w).len() {
            1 => mesh.line(a, w)?.0,
            _ => mesh.walk(a, w).0,
        };
        let end = line.iter().skip(1).position(|&v| v == b)?;
        line.truncate(end + 2);
        Some(line)
    };
    mesh.neighbors[a].iter().filter_map(way).collect()
}

// --------------------------------------------------------------------------------
/// The way that is clearly the shorter one, as on a ring there is always one
/// more, the other way around. Where none is, what to do about it, with all of
/// them.
// --------------------------------------------------------------------------------
fn shorter(working: &Working, mut ways: Vec<Vec<usize>>) -> Result<Option<Vec<usize>>, String> {
    let far = |way: &Vec<usize>| {
        long(
            &way.iter().map(|&v| working.co[v]).collect::<Vec<V3>>(),
            false,
        )
    };
    ways.sort_by(|one, other| far(one).total_cmp(&far(other)));
    if let [short, next, ..] = &ways[..]
        && far(next) <= CLEAR * far(short)
    {
        let shown = |way: &Vec<usize>| {
            let first: Vec<String> = way.iter().take(6).map(usize::to_string).collect();
            let rest = if way.len() > 6 {
                format!("-... to {}", way[way.len() - 1])
            } else {
                String::new()
            };
            format!("  {}{rest}", first.join("-"))
        };
        let shown: Vec<String> = ways.iter().map(shown).collect();
        return Err(format!("name a point between them\n{}", shown.join("\n")));
    }
    Ok(ways.into_iter().next())
}

// --------------------------------------------------------------------------------
/// The points along edges of the mesh, straight from each of these to the
/// next, the shorter way where there are two.
// --------------------------------------------------------------------------------
pub fn on_mesh(working: &Working, points: &[String], closed: bool) -> Result<Vec<usize>, String> {
    let mesh = &working.mesh;
    let numbers: Vec<usize> = points.iter().filter_map(|name| number(name)).collect();
    if let Some(v) = numbers.iter().find(|&&v| v >= mesh.count) {
        return Err(format!("#{v}: the mesh has only {} points", mesh.count));
    }
    let mut line = Vec::new();
    for (a, b) in steps(&numbers, closed) {
        let clear = |way: &Vec<usize>| !way[1..way.len() - 1].iter().any(|v| numbers.contains(v));
        let ways = ways(mesh, a, b).into_iter().filter(clear).collect();
        let way = shorter(working, ways).map_err(|ways| {
            format!("more than one line goes straight from #{a} to #{b}; {ways}")
        })?;
        let way = way.ok_or_else(|| {
            format!("no line of the mesh goes straight from #{a} to #{b}; name the points where it turns")
        })?;
        line.extend(&way[..way.len() - 1]);
    }
    if !closed {
        line.extend(numbers.last());
    }
    Ok(line)
}
