/* BLOCK_HEADER_BEGIN =======================================================================
File    : aim.rs
Updated : 2026-12-31

# Description
The way of points to where they shall be, within limits that keep faces open and the parts of
the mesh apart.

What they shall come to is one system (`Aim`). The limits turn with the faces, so it is solved
turn by turn until nothing is gained any more (`Within::reach`). Where the way to the next
places would still break something, the points there go only a part of it while all others go
on.

What comes first where not all can be had: that nothing runs through anything or turns over,
then the lines that points slide along, then that no corner is pressed flat and no quad folded,
then the rest.

# Notes and constraints
The limits and what counts are written a second time in `card.wgsl`: what changes in one has to
change in the other. The sums are taken in one order, so that the same input gives the same bits.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, BTreeSet};

use modelique_mesh::faces::{Among, OVER, Parts, Through, flat, folded, itself};
use modelique_mesh::matrix::{M3, part, scaled, times};
use modelique_mesh::mesh::{Edge, steps};
use modelique_mesh::vec3::*;
use modelique_mesh::working::Working;

use crate::balance::Balance;
use crate::card::{Card, Round, Way};
use crate::factor::{Factor, Order};
use crate::limits::{GAP, LESS, Limit, NEAR, Name, PUSH, Tangle, corners, folds, gaps, met, turns};
use crate::problem::written;
use crate::system::System;

// ------------------------------------------------------------
/// For a row that cannot go anywhere.
// ------------------------------------------------------------
pub const STAY: M3 = [ZERO; 3];

// --------------------------------------------------------------------------------
/// How often the limits are looked at anew at most until all is as near as it
/// gets.
// --------------------------------------------------------------------------------
pub const TURNS: usize = 60;
// Cells: a turn that moves no point further than this is the last.
const STILL: f64 = 1e-2;
// The part of all that was gained so far that a turn has to gain for another one to follow.
const GAIN: f64 = 3e-4;
// Degrees: how much further than allowed a face may turn, for what the numbers are off by.
const SLACK: f64 = 1e-6;

// --------------------------------------------------------------------------------
/// How often the way of points that would break something is halved before
/// they stay where they are.
// --------------------------------------------------------------------------------
pub const PARTS: usize = 3;
// How many rows around what the card leaves broken go on with it.
const RINGS: usize = 2;
// How often the way to an aim is halved where all of it would make something worse.
const HALVES: i32 = 10;

// Places with none that is stuck, and nothing to say about the card.
fn whole(co: Vec<V3>, short: bool) -> Reached {
    Reached {
        co,
        stuck: Vec::new(),
        short,
        card: None,
        trouble: None,
    }
}

// The place on a line nearest to a point, and the way the line goes there.
fn on_line(line: &[V3], closed: bool, point: V3) -> (V3, V3) {
    let pieces = steps(line, closed).into_iter().map(|(a, b)| {
        let way = sub(b, a);
        (add(a, scale(way, share_to(point, a, b))), unit(way))
    });
    pieces
        .min_by(|a, b| distance(a.0, point).total_cmp(&distance(b.0, point)))
        .unwrap_or((point, ZERO))
}

// ============================================================
/// A line that points slide along.
// ============================================================
#[derive(Clone)]
pub struct Rail {
    // ------------------------------------------------------------
    /// The points along it.
    // ------------------------------------------------------------
    pub line: Vec<V3>,

    // ------------------------------------------------------------
    /// Whether it goes round.
    // ------------------------------------------------------------
    pub closed: bool,
}

// ================================================================================
/// For the row of each point that slides along a line: which line, and how
/// much it is held there.
// ================================================================================
pub type OnRails = Vec<Option<(usize, f64)>>;

// ================================================================================
/// What the points shall come to: all that stays the same from turn to turn.
// ================================================================================
pub struct Aim {
    // How much a cell off its place counts for a point, against which limits push.
    pub(crate) hold: f64,
    pub(crate) system: System,
    order: Order,
    pub(crate) rails: Vec<Rail>,
    pub(crate) on: OnRails,
}

impl Aim {
    // --------------------------------------------------------------------------------
    /// The system with how firmly it holds a point, and the lines that rows slide
    /// along.
    // --------------------------------------------------------------------------------
    pub fn new(system: System, hold: f64, rails: Vec<Rail>, on: OnRails) -> Aim {
        let order = system.order();
        Aim {
            hold,
            system,
            order,
            rails,
            on,
        }
    }

    // The same where the rows have gone the ways `x`, and only those that `go` can go on from
    // there.
    fn onward(&self, x: &[V3], go: &[bool]) -> Aim {
        let on = self
            .on
            .iter()
            .zip(go)
            .filter(|(_, go)| **go)
            .map(|(&on, _)| on)
            .collect();
        Aim::new(self.system.onward(x, go), self.hold, self.rails.clone(), on)
    }

    // How far the places are from what they shall be and from the limits that may give way,
    // together; less is better.
    fn cost(&self, x: &[V3], co: &[V3], limits: &[Limit]) -> f64 {
        let off_rail = |i: usize| {
            let (way, _, weight) = self.to_rail(i, x[i])?;
            Some(0.5 * weight * dot(way, way))
        };
        let off_rails: f64 = (0..x.len()).filter_map(off_rail).sum();
        self.system.cost(x) + off_rails + self.missed(co, limits)
    }

    // What it costs that the limits which may give way are not kept.
    fn missed(&self, co: &[V3], limits: &[Limit]) -> f64 {
        let force = |limit: &Limit| {
            limit
                .most
                .map_or(0.0, |cells| cells * self.hold / limit.cell)
        };
        limits
            .iter()
            .map(|limit| limit.short(co) * force(limit))
            .sum()
    }

    // The way from a row's point to its line, the way the line goes there, and how much the point
    // is held on it.
    fn to_rail(&self, i: usize, x: V3) -> Option<(V3, V3, f64)> {
        let (rail, weight) = self.on[i]?;
        let at = add(self.system.from[self.system.points[i]], x);
        let (place, along) = on_line(&self.rails[rail].line, self.rails[rail].closed, at);
        Some((sub(place, at), along, weight))
    }

    // The system as it is seen from the ways `now`, with the rows that `stay` left there.
    fn turn(&self, now: &[V3], stay: &[bool]) -> Result<Turn<'_>, String> {
        let system = &self.system;
        let open: Vec<M3> = system
            .open
            .iter()
            .zip(stay)
            .map(|(&open, &stay)| if stay { STAY } else { open })
            .collect();
        let left = system.right.iter().zip(system.apply(now));
        let mut right: Vec<V3> = left.map(|(&all, done)| sub(all, done)).collect();
        let mut more = vec![[ZERO; 3]; now.len()];
        for i in 0..now.len() {
            if let Some((way, along, weight)) = self.to_rail(i, now[i]) {
                more[i] = scaled(&part(along, true), weight);
                right[i] = add(right[i], times(&more[i], way));
            }
            right[i] = times(&open[i], right[i]);
        }
        let factor = system.factored(&more, &open, &self.order)?;
        let on = factor.solve(&right);
        Ok(Turn {
            aim: self,
            now: now.to_vec(),
            on,
            open,
            factor,
            given: Vec::new(),
            balance: Balance::default(),
        })
    }

    // The most force that a limit may push with.
    fn most(&self, limit: &Limit, least: f64, share: f64) -> f64 {
        // What is not kept where the way begins may not be to be had at all, so it does not push
        // for all it is worth.
        let most = limit.most.or((least > 1e-9 * limit.cell).then_some(PUSH));
        most.map_or(f64::MAX, |cells| share * cells * self.hold / limit.cell)
    }
}

// A limit as it was given: its least, how much more that is than what is left of it for the rows to
// go, and how many limits it stands for.
struct Given {
    least: f64,
    done: f64,
    share: f64,
}

// One step from the ways `now`, to be solved within limits.
struct Turn<'a> {
    aim: &'a Aim,
    now: Vec<V3>,
    // How each row would go on without limits, and the directions in which it can.
    on: Vec<V3>,
    open: Vec<M3>,
    factor: Factor<'a>,
    // The limits so far, over how the rows go on from `now` instead of the points.
    given: Vec<Given>,
    balance: Balance,
}

impl Turn<'_> {
    // Where the rows go within the limits: those of the last time, of which only the least may have
    // changed, and others after them. `forces` is what each limit pushed with last time, and is
    // what it pushes with afterwards.
    fn within(
        &mut self,
        limits: &[Limit],
        forces: &mut BTreeMap<Name, f64>,
    ) -> Result<Vec<V3>, String> {
        let first = self.given.len();
        for (i, (limit, given)) in limits.iter().zip(&mut self.given).enumerate() {
            if limit.least != given.least {
                given.least = limit.least;
                let least = limit.least - given.done;
                self.balance
                    .change(i, least, self.aim.most(limit, least, given.share));
            }
        }
        limits[first..].iter().for_each(|limit| self.add(limit));
        self.balance.recall(first, forces);
        let on = self
            .balance
            .balanced(&self.on, &self.factor, &self.open, self.aim.hold)?;
        *forces = self.balance.forces();
        Ok(self
            .now
            .iter()
            .zip(on)
            .map(|(&now, on)| add(now, on))
            .collect())
    }

    fn add(&mut self, limit: &Limit) {
        let system = &self.aim.system;
        let (mut done, mut here, mut across) = (0.0, false, false);
        let mut rows = Vec::with_capacity(limit.points.len());
        for &(v, way) in &limit.points {
            done += dot(system.from[v], way);
            let Some(seat) = system.seat[v] else { continue };
            across |= seat.image;
            here |= !seat.image && system.paired[seat.row];
            let way = [0, 1, 2].map(|k| seat.turn[k] * way[k]);
            done += dot(self.now[seat.row], way);
            rows.push((seat.row, way));
        }
        // One that is the mirror image of another has nothing to say, and one on this half alone
        // stands for its image too.
        if across && !here {
            rows.clear();
        }
        let share = if here && !across { 2.0 } else { 1.0 };
        let least = if rows.is_empty() {
            f64::NEG_INFINITY
        } else {
            limit.least - done
        };
        let most = self.aim.most(limit, least, share);
        self.given.push(Given {
            least: limit.least,
            done,
            share,
        });
        self.balance
            .add(limit.name, rows.into_iter(), least, most, limit.cell);
    }
}

// How far a mesh is on its way.
struct State {
    // The ways of the rows, and the places of all points that come of them.
    x: Vec<V3>,
    co: Vec<V3>,
    through: Through,
    // How much of it a piece of the mesh does to itself.
    own: usize,
    // The limits that may give way: corners and folds.
    soft: Vec<Limit>,
    cost: f64,
}

impl State {
    // Whether this is nearer to the aim than another: with less that runs through its own piece,
    // whatever that costs the rest, or for less.
    fn better(&self, than: &State) -> bool {
        self.own < than.own || self.own == than.own && self.cost < than.cost
    }
}

// ============================================================
/// Where the points came to.
// ============================================================
pub struct Reached {
    // ------------------------------------------------------------
    /// Where the points are.
    // ------------------------------------------------------------
    pub co: Vec<V3>,

    // --------------------------------------------------------------------------------
    /// The points that would have broken something had they gone on with the
    /// others.
    // --------------------------------------------------------------------------------
    pub stuck: Vec<usize>,

    // --------------------------------------------------------------------------------
    /// Whether it ended early, as another turn would have taken too much memory.
    // --------------------------------------------------------------------------------
    pub short: bool,

    // ----------------------------------------------------------------------
    /// What the graphics card is called that found the way, if one did.
    // ----------------------------------------------------------------------
    pub card: Option<String>,

    // --------------------------------------------------------------------------------
    /// Why the graphics card that was asked for did not find the way to the end.
    // --------------------------------------------------------------------------------
    pub trouble: Option<String>,
}

// ============================================================
/// What the points are kept within on their way.
// ============================================================
pub struct Within<'a> {
    // ------------------------------------------------------------
    /// The mesh they are points of.
    // ------------------------------------------------------------
    pub working: &'a Working,

    // ------------------------------------------------------------
    /// The cell at each point.
    // ------------------------------------------------------------
    pub size: &'a [f64],

    // ------------------------------------------------------------
    /// The points whose faces are looked at.
    // ------------------------------------------------------------
    pub moving: &'a [bool],

    // --------------------------------------------------------------------------------
    /// How the mesh was before: nothing has to be further from breaking than it
    /// was there.
    // --------------------------------------------------------------------------------
    pub opened: &'a [V3],

    // --------------------------------------------------------------------------------
    /// Whether corners that were pressed flat before and quads that were folded
    /// open on the way.
    // --------------------------------------------------------------------------------
    pub shapes: bool,

    // ------------------------------------------------------------
    /// How often the limits are looked at anew at most.
    // ------------------------------------------------------------
    pub turns: usize,

    // ------------------------------------------------------------
    /// Whether the graphics card finds the way, and which.
    // ------------------------------------------------------------
    pub card: &'a Card,
}

impl Within<'_> {
    // ------------------------------------------------------------
    /// Where the points come to from where the aim starts.
    ///
    /// They go turn by turn, and never into places where parts of the mesh run
    /// through each other, or faces turned over, that did not before.
    // ------------------------------------------------------------
    pub fn reach(&self, to: &Aim) -> Result<Reached, String> {
        let Within {
            working,
            size,
            moving,
            opened,
            ..
        } = *self;
        let mesh = &working.mesh;
        let parts = Parts::new(mesh, moving);
        let among = Among::all(mesh, moving);
        let most: Vec<f64> = among
            .iter()
            .map(|among| among.away(mesh, opened).max(OVER))
            .collect();
        // The faces turned further than they may be, and by how much.
        let over = |co: &[V3]| -> Vec<(usize, f64)> {
            let further = among
                .iter()
                .zip(&most)
                .map(|(among, most)| among.away(mesh, co) - most)
                .enumerate();
            further.filter(|&(_, further)| further > SLACK).collect()
        };
        // The images of points are held apart where the points themselves are.
        let image = |v: usize| to.system.seat[v].is_some_and(|seat| seat.image);
        let ours: Vec<bool> = (0..mesh.count).map(|v| moving[v] && !image(v)).collect();
        let half = Parts::new(mesh, &ours);

        let tangled = Tangle::new(&parts, &parts.through(opened)?);
        let state = |x: Vec<V3>, co: Vec<V3>, through: Through| {
            let mut soft = Vec::new();
            if self.shapes {
                soft.extend(corners(mesh, &co, opened, size, moving));
                soft.extend(folds(mesh, &co, opened, size, moving, &tangled));
            }
            let cost = to.cost(&x, &co, &soft);
            let own = itself(mesh, &through).len();
            State {
                x,
                co,
                through,
                own,
                soft,
                cost,
            }
        };
        let places = |x: &[V3]| working.mirrored(to.system.places(x));
        let x = vec![ZERO; to.system.points.len()];
        let co = to.system.places(&x);
        let through = parts.through(&co)?;
        let mut now = state(x, co, through);
        // What runs through each other may shift while it comes apart, but not spread, nor a piece
        // run through itself more. How much pieces run through others where they do anyway goes up
        // and down as they shift.
        let fine = |now: &State, tangle: &Tangle, through: &Through| {
            tangle.spans(mesh, through) && itself(mesh, through).len() <= now.own
        };
        // As far towards an aim as nothing gets worse.
        let step = |now: &State, aim: &[V3], tangle: &Tangle| -> Result<Option<State>, String> {
            let step = |halved: i32| -> Result<Option<State>, String> {
                let share = 0.5f64.powi(halved);
                let x: Vec<V3> = now
                    .x
                    .iter()
                    .zip(aim)
                    .map(|(&a, &b)| add(a, scale(sub(b, a), share)))
                    .collect();
                let co = places(&x);
                let through = parts.through(&co)?;
                if !fine(now, tangle, &through) || !over(&co).is_empty() {
                    return Ok(None);
                }
                Ok(Some(state(x, co, through)).filter(|next| next.better(now)))
            };
            (0..HALVES)
                .map(step)
                .find_map(Result::transpose)
                .transpose()
        };
        let mut forces = BTreeMap::new();
        // How often the way of each row was halved in a turn.
        let mut halved = vec![0; now.x.len()];
        // One turn. None where it leads nowhere, and an error where it takes too much memory.
        let mut go_on = |now: &mut State, near: f64| -> Result<Option<State>, String> {
            let tangle = Tangle::new(&parts, &now.through);
            let mut limits = std::mem::take(&mut now.soft);
            gaps(&mut limits, &half, &now.co, opened, size, &tangle, near)?;
            // How far each face may turn in this turn.
            let allowed =
                |(among, most): (&Among, &f64)| (most - LESS).max(among.away(mesh, &now.co));
            let mut allowed: Vec<f64> = among.iter().zip(&most).map(allowed).collect();
            let first_turn = limits.len();
            limits.extend(turns(mesh, &among, &allowed, &now.co, size));
            halved.fill(0);
            let mut turn = to.turn(&now.x, &vec![false; halved.len()])?;
            let mut aim = turn.within(&limits, &mut forces)?;
            // What would still meet on the way there joins the limits once, and faces that would
            // turn over are held firmer. Where that is not enough, the points there go only a part
            // of their way, and the others follow.
            let mut joined = false;
            loop {
                let co = places(&aim);
                let (ahead, over) = (parts.through(&co)?, over(&co));
                if fine(now, &tangle, &ahead) && over.is_empty() {
                    break;
                }
                let fresh: Vec<(Edge, usize)> = ahead.difference(&now.through).copied().collect();
                if !joined && !(fresh.is_empty() && over.is_empty()) {
                    joined = true;
                    met(&mut limits, mesh, &now.co, opened, size, &fresh)?;
                    over.iter()
                        .for_each(|&(k, further)| allowed[k] -= further + LESS);
                    let firmer = turns(mesh, &among, &allowed, &now.co, size);
                    firmer
                        .into_iter()
                        .enumerate()
                        .for_each(|(k, limit)| limits[first_turn + k] = limit);
                    aim = turn.within(&limits, &mut forces)?;
                    continue;
                }
                let row = |&v: &usize| to.system.seat[v].map(|seat| seat.row);
                let going = |f: usize| {
                    mesh.faces[f]
                        .iter()
                        .filter_map(row)
                        .any(|row| halved[row] < PARTS)
                };
                let mut wrong = Vec::new();
                for among in over.iter().map(|&(k, _)| &among[k]) {
                    // Those around it only where the face itself stays where it is already.
                    let faces = if going(among.face) {
                        &[among.face]
                    } else {
                        among.beside.as_slice()
                    };
                    wrong.extend(faces.iter().flat_map(|&f| &mesh.faces[f]));
                }
                for ((a, b), f) in &fresh {
                    wrong.extend(mesh.faces[*f].iter().chain([a, b]));
                }
                let rows = wrong
                    .into_iter()
                    .filter_map(row)
                    .filter(|&row| halved[row] < PARTS);
                let rows: BTreeSet<usize> = rows.collect();
                if rows.is_empty() {
                    break;
                }
                for (i, aim) in aim.iter_mut().enumerate() {
                    halved[i] += rows.contains(&i) as usize;
                    let share = match halved[i] {
                        0 | PARTS => 0.0,
                        _ if rows.contains(&i) => 0.5,
                        _ => 1.0,
                    };
                    *aim = add(now.x[i], scale(sub(*aim, now.x[i]), share));
                }
                turn = to.turn(
                    &aim,
                    &halved.iter().map(|&halved| halved > 0).collect::<Vec<_>>(),
                )?;
                aim = turn.within(&limits, &mut forces)?;
            }

            step(now, &aim, &tangle)
        };
        // The card does not count what cannot come apart, as nothing of it goes anywhere.
        let goes = |&v: &usize| to.system.seat[v].is_some();
        let still = |&&((a, b), f): &&(Edge, usize)| ![a, b].iter().chain(&mesh.faces[f]).any(goes);
        let fixed = itself(mesh, &now.through).iter().filter(still).count();
        let (mut turned, mut short) = (false, false);
        let start = now.cost;
        let mut near = NEAR;
        // A round of the card counts as a turn. Its numbers are small, so what it breaks is seen
        // here.
        let mut trouble = None;
        let mut card = match self.card {
            Card::Left => None,
            Card::Missing(why) => {
                trouble = Some(why.clone());
                None
            }
            Card::Ready(gpu) => written(self, to, &parts, (&among, &most), &tangled)
                .ok_or_else(|| {
                    "it takes no faces with more than four corners or neighbours".to_string()
                })
                .and_then(|problem| Way::new(gpu, problem))
                .map_err(|why| trouble = Some(why))
                .ok(),
        };
        let mut stays = vec![false; mesh.count];
        for _ in 0..self.turns {
            let missed = to.missed(&now.co, &now.soft);
            let round = card
                .as_mut()
                .map(|card| card.round(now.own - fixed))
                .transpose();
            let next = match round.unwrap_or_else(|why| {
                trouble = Some(why);
                None
            }) {
                Some(Round { ways, stuck }) => {
                    stays = stuck;
                    step(&now, &ways, &tangled)
                }
                // Without a card, or where it does not go on, the processor does from where the
                // points are.
                None => {
                    card = None;
                    go_on(&mut now, near)
                }
            };
            let next = match next {
                // What it came to so far is worth more than nothing.
                Err(_) if turned => {
                    short = true;
                    break;
                }
                next => next?,
            };
            let Some(next) = next else { break };
            if let Some(Err(why)) = card.as_mut().map(|card| card.go_from(&next.x)) {
                trouble = Some(why);
                card = None;
            }
            let cells = |i: usize| distance(next.x[i], now.x[i]) / size[to.system.points[i]];
            let moved = (0..now.x.len()).map(cells).fold(0.0, f64::max);
            // What came apart is worth another turn, whatever it cost.
            let gained = if next.own < now.own {
                f64::MAX
            } else {
                now.cost - next.cost
            };
            // Where it went past limits, as they turn on the way, the next one makes that good.
            let past = to.missed(&next.co, &next.soft) > missed;
            now = next;
            turned = true;
            // The next turn will hardly go further than this one did; what it meets beyond that
            // still joins.
            near = (2.0 * moved + 4.0 * GAP).min(NEAR);
            if moved < STILL || !past && gained < GAIN * (start - now.cost) {
                break;
            }
        }
        if let Some(card) = card {
            let name = card.name();
            // Others wait for it.
            drop(card);
            let rest = self.finished(to, now, stays);
            let short = short || rest.short;
            return Ok(Reached {
                card: Some(name),
                short,
                ..rest
            });
        }
        let stuck = |&v: &usize| to.system.seat[v].is_some_and(|seat| halved[seat.row] == PARTS);
        let stuck = (0..mesh.count).filter(stuck).collect();
        Ok(Reached {
            stuck,
            co: now.co,
            short,
            card: None,
            trouble,
        })
    }

    // Where the points come to from where the card left them, with those that stay there marked. It
    // goes everywhere at once, but only bit by bit to where the limits are kept. Around what is
    // broken yet the processor goes the rest of the way, with all around that as it is.
    fn finished(&self, to: &Aim, left: State, stays: Vec<bool>) -> Reached {
        let mesh = &self.working.mesh;
        let mut near = stays;
        if self.shapes {
            flat(mesh, &left.co, self.moving)
                .iter()
                .for_each(|corner| near[corner.at] = true);
            folded(mesh, &left.co, self.moving)
                .iter()
                .flat_map(|fold| fold.quad)
                .for_each(|v| near[v] = true);
        }
        let near = (0..RINGS).fold(near, |near, _| mesh.spread(&near));
        let mut go = vec![false; left.x.len()];
        let seats = to.system.seat.iter().zip(&near).filter(|(_, near)| **near);
        seats
            .filter_map(|(seat, _)| seat.as_ref())
            .for_each(|seat| go[seat.row] = true);
        if go.contains(&true) {
            let aim = to.onward(&left.x, &go);
            let moving: Vec<bool> = aim.system.seat.iter().map(Option::is_some).collect();
            // Where that takes too much memory, what the card came to is worth more than nothing.
            let rest = Within {
                moving: &moving,
                card: &Card::Left,
                ..*self
            }
            .reach(&aim);
            return rest.unwrap_or_else(|_| whole(left.co, true));
        }
        whole(left.co, false)
    }
}
