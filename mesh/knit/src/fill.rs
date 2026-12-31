/* BLOCK_HEADER_BEGIN =======================================================================
File    : fill.rs
Updated : 2026-12-31

# Description
Fill the parts of the plan with faces. To follow how new faces come about, begin with
`Weave::faces`:  1. `line` lays the lines on the ground, and `made` finds those that the mesh
already has. 2. `count` finds how many cells each piece of them gets. 3. The pieces are divided
(`divide`), and `sheet` puts rows of points between them. 4. The faces are turned to look as
those beside them do, or as the ground does (`turned`). 5. What is made on one half is made on
the other too (`Woven::placed`).

# Notes and constraints
Faces are worked out on one half of a mirrored mesh and imaged to the other.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, HashMap, HashSet};

use modelique_core::carry::Shares;
use modelique_mesh::faces::images;
use modelique_mesh::length::{long, number as number_at, place_at, shares};
use modelique_mesh::mesh::{key, steps};
use modelique_mesh::rebuild::Rebuilt;
use modelique_mesh::shared;
use modelique_mesh::surface::{Surface, triangles};
use modelique_mesh::vec3::*;
use modelique_mesh::working::Working;

use crate::check;
use crate::count::{self, Counts, Found, Laid, along, stops};
use crate::ground::Ground;
use crate::line::{Lines, Pass, Pick, Piece, Sides, Stretch};
use crate::made::{self, Made};
use crate::plan::{Plan, Shape, number};
use crate::sheet::{At, Sheet};

// ----------------------------------------------------------------------
/// How many places a side gets to measure how wide a part is.
// ----------------------------------------------------------------------
const ROUGH: usize = 13;

// ================================================================================
/// All parts whose points are picked, with their lines laid and what is made
/// of them.
// ================================================================================
pub struct Weave<'a> {
    // ------------------------------------------------------------
    /// The lines of the plan as they are laid.
    // ------------------------------------------------------------
    pub lines: Lines<'a>,

    // ------------------------------------------------------------
    /// The parts that can be made, with those that are.
    // ------------------------------------------------------------
    pub parts: Vec<Laid<'a>>,

    // ------------------------------------------------------------
    /// What the made parts have already.
    // ------------------------------------------------------------
    pub made: Made,
}

// ============================================================
/// The new faces and points.
// ============================================================
pub struct Woven {
    // ------------------------------------------------------------
    /// Those of the mesh and after them the new ones.
    // ------------------------------------------------------------
    co: Vec<V3>,

    // ----------------------------------------------------------------------
    /// For each part that was filled, its number and its faces.
    // ----------------------------------------------------------------------
    pub faces: Vec<(usize, Vec<Vec<usize>>)>,

    // ------------------------------------------------------------
    /// The points of all pieces and points of the plan.
    // ------------------------------------------------------------
    pub made: Made,

    // --------------------------------------------------------------------------------
    /// For the parts that were filled, whether the faces are wound along each
    /// round of their sides.
    // --------------------------------------------------------------------------------
    pub along: Vec<Vec<bool>>,

    // ------------------------------------------------------------
    /// What there is to tell.
    // ------------------------------------------------------------
    pub said: Vec<String>,
}

// ============================================================
/// The whole mesh with the new faces in it.
// ============================================================
pub struct Placed {
    // ------------------------------------------------------------
    /// The mesh as it will be.
    // ------------------------------------------------------------
    pub mesh: Rebuilt,

    // ------------------------------------------------------------
    /// The numbers of the new faces of each part.
    // ------------------------------------------------------------
    pub faces: Vec<Vec<usize>>,

    // ------------------------------------------------------------
    /// For each point that `Woven` has its number in the mesh.
    // ------------------------------------------------------------
    pub numbers: Vec<Option<usize>>,
}

// --------------------------------------------------------------------------------
/// Lines that go around and back to where they began count the first place
/// once.
// --------------------------------------------------------------------------------
fn open_end<T: Clone>(run: &[T]) -> Vec<T> {
    run[..run.len() - 1].to_vec()
}

impl<'a> Weave<'a> {
    // ----------------------------------------------------------------------
    /// Lay what can be laid. Parts in `again` count as not made.
    // ----------------------------------------------------------------------
    pub fn new(
        working: &'a Working,
        plan: &'a Plan,
        ground: &'a Ground<'a>,
        picks: &'a HashMap<String, Vec<Pick>>,
        cell: f64,
        again: &[String],
    ) -> Result<Weave<'a>, String> {
        let mut lines = Lines::new(working, plan, ground, picks, cell);
        let (mut parts, mut made) = (Vec::new(), Made::default());
        for part in &plan.parts {
            let has = made::has(working, &part.name)?;
            let stays = has && !again.contains(&part.name);
            if let Some(name) = plan
                .needs(part)
                .iter()
                .find(|name| !picks.contains_key(**name))
            {
                // To make it again takes all of its points too.
                if has {
                    return Err(format!(
                        "{} is made, but by the plan of now it also needs {name}; mark that",
                        part.name
                    ));
                }
                continue;
            }
            let sides = lines.sides(part)?;
            if stays {
                made.take(&mut lines, &part.name, &sides)?;
            }
            parts.push(Laid {
                part,
                sides,
                made: stays,
            });
        }
        Ok(Weave { lines, parts, made })
    }

    // ------------------------------------------------------------
    /// The area that all parts cover together, on both halves.
    // ------------------------------------------------------------
    pub fn area(&mut self) -> Result<f64, String> {
        let mut sheets = Vec::new();
        for laid in &self.parts {
            let walk = self.lines.walk(laid.part)?;
            let mut side = |side: &[Pass]| -> Result<Vec<At>, String> {
                let mut run: Vec<At> = Vec::new();
                for (piece, ahead) in side {
                    let Stretch { places, looks, .. } = self.lines.stretch(piece)?;
                    let mut own: Vec<At> = places.into_iter().zip(looks).collect();
                    if !ahead {
                        own.reverse();
                    }
                    run.extend(own.into_iter().skip(usize::from(!run.is_empty())));
                }
                Ok(spread(&run, ROUGH))
            };
            let sheet = match &laid.sides {
                Sides::Four(sides) => {
                    let [a, b, c, d] = sides;
                    Sheet::four([&side(a)?, &side(b)?, &side(c)?, &side(d)?])
                }
                Sides::Round([a, c]) => {
                    let (a, c) = (open_end(&side(a)?), open_end(&side(c)?));
                    let c = beside(&a, &c, |at| at.0);
                    Sheet::round(&a, &c, ROUGH)
                }
            };
            sheets.push(if let Some(walk) = walk {
                walk.led(sheet)
            } else {
                sheet
            });
        }
        let ground = self.lines.ground;
        let cell = self.lines.cell;
        let area = |sheet: &Sheet, out: &mut Vec<f64>| {
            let mut own = sheet.clone();
            own.settle(ground, own.agrees() < 0.0, cell);
            out.push(own.area());
        };
        let whole: f64 = shared(&sheets, 1, area).iter().sum();
        Ok(whole * if ground.mirror.is_some() { 2.0 } else { 1.0 })
    }

    // ------------------------------------------------------------
    /// How long the longest piece is.
    // ------------------------------------------------------------
    pub fn longest(&mut self) -> Result<f64, String> {
        let pieces: HashSet<Piece> = self.parts.iter().flat_map(Laid::pieces).collect();
        let long = pieces
            .iter()
            .map(|piece| Ok(long(&self.lines.stretch(piece)?.places, false)));
        long.collect::<Result<Vec<f64>, String>>()
            .map(|long| long.into_iter().fold(0.0, f64::max))
    }

    // ----------------------------------------------------------------------
    /// What is wanted of all pieces, unless it takes too many faces.
    // ----------------------------------------------------------------------
    pub fn counts(&mut self) -> Result<Counts, String> {
        let counts = Counts::new(&mut self.lines, &self.parts, &self.made.pieces)?;
        self.few_enough(counts.least(&self.parts))?;
        Ok(counts)
    }

    // ------------------------------------------------------------
    /// Refuses so many new faces on one half.
    // ------------------------------------------------------------
    fn few_enough(&self, faces: usize) -> Result<(), String> {
        check::few_enough(faces.saturating_mul(if self.lines.ground.mirror.is_some() {
            2
        } else {
            1
        }))
    }

    // ----------------------------------------------------------------------
    /// How many faces each part has on one half: across, and rows.
    // ----------------------------------------------------------------------
    pub fn sizes(&mut self, found: &Found) -> Result<Vec<(usize, usize)>, String> {
        (0..self.parts.len())
            .map(|k| {
                let across = match &self.parts[k].sides {
                    Sides::Four([a, ..]) | Sides::Round([a, _]) => along(a, found),
                };
                let rows = match &self.parts[k].sides {
                    Sides::Four([_, b, ..]) => along(b, found),
                    Sides::Round(_) if self.parts[k].made => {
                        self.lines
                            .working
                            .region(&self.parts[k].part.name)?
                            .faces
                            .len()
                            / across.max(1)
                    }
                    Sides::Round(_) => self.rows(k)?,
                };
                Ok((across, rows))
            })
            .collect()
    }

    // ------------------------------------------------------------
    /// How many rows go between two closed lines.
    // ------------------------------------------------------------
    fn rows(&mut self, k: usize) -> Result<usize, String> {
        let Laid {
            part,
            sides: Sides::Round([a, c]),
            ..
        } = &self.parts[k]
        else {
            return Ok(0);
        };
        match part.shape {
            Shape::Band {
                rows: Some(rows), ..
            } => return Ok(rows),
            Shape::Band {
                width: Some(width), ..
            } => return Ok((width / self.lines.cell).round().max(1.0) as usize),
            _ => {}
        }
        let mut places = |side: &[Pass]| -> Result<Vec<V3>, String> {
            let mut out = Vec::new();
            for (piece, _) in side {
                out.extend(self.lines.stretch(piece)?.places);
            }
            Ok(out)
        };
        let (a, c) = (places(a)?, places(c)?);
        let far = |at: &V3| {
            c.iter()
                .map(|&other| distance(*at, other))
                .fold(f64::MAX, f64::min)
        };
        let gap = a.iter().map(far).sum::<f64>() / a.len() as f64;
        Ok((gap / self.lines.cell).round().max(1.0) as usize)
    }

    // ------------------------------------------------------------
    /// Fill every part that has no faces yet.
    // ------------------------------------------------------------
    pub fn faces(&mut self, found: &Found) -> Result<Woven, String> {
        let sizes = self.sizes(found)?;
        let todo: Vec<usize> = (0..self.parts.len())
            .filter(|&k| !self.parts[k].made)
            .collect();
        let new: Vec<(usize, usize)> = todo.iter().map(|&k| sizes[k]).collect();
        self.few_enough(count::faces(&new))?;
        let co = self.lines.working.co.clone();
        let mut pool = Pool {
            looks: vec![None; co.len()],
            co,
            made: self.made.clone(),
        };
        let mut cuts = Vec::new();
        for &k in &todo {
            cuts.push(pool.cut(&mut self.lines, &self.parts[k], sizes[k].1, found)?);
        }
        let Turned {
            over,
            behind,
            mut said,
        } = self.turned(&todo, &cuts);
        let (ground, cell) = (self.lines.ground, self.lines.cell);
        let settle = |k: &usize, out: &mut Vec<Vec<V3>>| {
            let mut sheet = cuts[*k].sheet.clone();
            sheet.settle(ground, behind[*k], cell);
            out.push(sheet.places);
        };
        let settled = shared(&(0..cuts.len()).collect::<Vec<_>>(), 1, settle);
        let (mut faces, mut along) = (Vec::new(), Vec::new());
        for (
            n,
            (
                Cut {
                    sheet,
                    points,
                    rounds,
                },
                places,
            ),
        ) in cuts.iter_mut().zip(settled).enumerate()
        {
            for k in sheet.inner() {
                points[k] = Some(pool.co.len());
                pool.co.push(places[k]);
            }
            let wound = |face: [usize; 4]| {
                let mut face: Vec<usize> = face.iter().filter_map(|&k| points[k]).collect();
                if over[n] {
                    face.reverse();
                }
                face
            };
            let own: Vec<Vec<usize>> = sheet.faces().into_iter().map(wound).collect();
            let sides: HashSet<(usize, usize)> =
                own.iter().flat_map(|face| steps(face, true)).collect();
            along.push(rounds.iter().map(|start| sides.contains(start)).collect());
            faces.push((todo[n], own));
        }
        said.splice(0..0, std::mem::take(&mut self.lines.said));
        Ok(Woven {
            co: pool.co,
            faces,
            made: pool.made,
            along,
            said,
        })
    }

    // --------------------------------------------------------------------------------
    /// How the faces of new parts are turned. Parts that share an edge look the
    /// same way, and so do the faces of the mesh beside them; where there are none
    /// it is the way that the ground looks.
    // --------------------------------------------------------------------------------
    fn turned(&self, todo: &[usize], cuts: &[Cut]) -> Turned {
        let working = self.lines.working;
        let leaves: HashSet<usize> = self.leaving().into_iter().collect();
        let old: HashSet<(usize, usize)> = (0..working.faces.len())
            .filter(|f| !leaves.contains(f))
            .flat_map(|f| steps(&working.faces[f], true))
            .collect();
        let sides = |cut: &Cut| -> Vec<(usize, usize)> {
            let own = |face: [usize; 4]| steps(&face.map(|k| cut.points[k]), true);
            cut.sheet
                .faces()
                .into_iter()
                .flat_map(own)
                .filter_map(|(a, b)| a.zip(b))
                .collect()
        };
        let sides: Vec<Vec<(usize, usize)>> = cuts.iter().map(sides).collect();
        let mut at: HashMap<(usize, usize), Vec<(usize, bool)>> = HashMap::new();
        for (n, own) in sides.iter().enumerate() {
            own.iter()
                .for_each(|&(a, b)| at.entry(key(a, b)).or_default().push((n, a < b)));
        }
        // Whether each is turned against the first one of those it is joined to.
        let mut turn: Vec<Option<bool>> = vec![None; cuts.len()];
        let none = vec![false; cuts.len()];
        let mut out = Turned {
            over: none.clone(),
            behind: none,
            said: Vec::new(),
        };
        for first in 0..cuts.len() {
            if turn[first].is_some() {
                continue;
            }
            turn[first] = Some(false);
            let (mut group, mut next) = (vec![first], 0);
            while next < group.len() {
                let n = group[next];
                next += 1;
                for &(a, b) in &sides[n] {
                    for &(other, ahead) in &at[&key(a, b)] {
                        if other != n && turn[other].is_none() {
                            turn[other] = turn[n].map(|turn| turn != (ahead == (a < b)));
                            group.push(other);
                        }
                    }
                }
            }
            let turned = |n: usize| turn[n] == Some(true);
            let agrees: f64 = group
                .iter()
                .map(|&n| cuts[n].sheet.agrees() * if turned(n) { -1.0 } else { 1.0 })
                .sum();
            // A face of the mesh that goes along the edge the same way looks the other way.
            let (mut with, mut against) = (0, 0);
            for &n in &group {
                for &(a, b) in &sides[n] {
                    let (a, b) = if turned(n) { (b, a) } else { (a, b) };
                    with += usize::from(old.contains(&(b, a)));
                    against += usize::from(old.contains(&(a, b)));
                }
            }
            let ground = agrees < 0.0;
            let over = if with + against > 0 {
                against > with
            } else {
                ground
            };
            if over != ground {
                let names: Vec<&str> = group
                    .iter()
                    .map(|&n| self.parts[todo[n]].part.name.as_str())
                    .collect();
                out.said.push(format!(
                    "{} look the other way than the source does there, as the faces do that they are joined to",
                    names.join(", ")
                ));
            }
            for &n in &group {
                out.behind[n] = turned(n) != ground;
                out.over[n] = turned(n) != over;
            }
        }
        out
    }

    // --------------------------------------------------------------------------------
    /// The faces, on both halves, of parts that were made and are not `done`.
    // --------------------------------------------------------------------------------
    pub fn leaving(&self) -> Vec<usize> {
        let working = self.lines.working;
        let gone = |name: &String| {
            let left = |laid: &Laid| laid.part.name == *name && !laid.made;
            self.parts.iter().any(left) && made::has(working, name) == Ok(true)
        };
        let regions = working.regions().into_iter().filter(|(name, _)| gone(name));
        let mut own: Vec<usize> = regions.flat_map(|(_, region)| region.faces).collect();
        if working.mirror.is_some() {
            let images = images(&working.faces, &working.twins);
            let other: Vec<usize> = own.iter().filter_map(|&f| images[f]).collect();
            own.extend(other);
        }
        own.sort_unstable();
        own.dedup();
        own
    }

    // --------------------------------------------------------------------------------
    /// The points of the plan around a part, with their points of the mesh.
    // --------------------------------------------------------------------------------
    pub fn seats(&self, part: usize, made: &Made) -> Vec<(String, usize)> {
        let seat = |name: String| made.seats.get(&name).map(|&v| (name.clone(), v));
        stops(&self.parts[part].sides)
            .into_iter()
            .filter_map(seat)
            .collect()
    }
}

// --------------------------------------------------------------------------------
/// So many places along a run of them, as far from each other along it.
// --------------------------------------------------------------------------------
fn spread(run: &[At], count: usize) -> Vec<At> {
    let places: Vec<V3> = run.iter().map(|at| at.0).collect();
    let looks: Vec<V3> = run.iter().map(|at| at.1).collect();
    let far = shares(&places, false);
    let one = |k: usize| {
        let at = number_at(&far, k as f64 / (count - 1) as f64);
        (place_at(&places, at), unit(place_at(&looks, at)))
    };
    (0..count).map(one).collect()
}

// --------------------------------------------------------------------------------
/// The second of two closed lines begun and gone along so that each place is
/// as near to that of the first one with the same number as can be.
// --------------------------------------------------------------------------------
fn beside<T: Clone>(first: &[T], second: &[T], at: impl Fn(&T) -> V3) -> Vec<T> {
    let count = first.len();
    let mut back = second.to_vec();
    back.reverse();
    let ways = [second.to_vec(), back];
    let far = |(way, start): &(usize, usize)| {
        let one = |k: usize| distance(at(&first[k]), at(&ways[*way][(k + start) % count]));
        (0..count).map(one).sum::<f64>()
    };
    let all = (0..2).flat_map(|way| (0..count).map(move |start| (way, start)));
    let (way, start) = all
        .min_by(|a, b| far(a).total_cmp(&far(b)))
        .unwrap_or((0, 0));
    let mut out = ways[way].clone();
    out.rotate_left(start);
    out
}

// ============================================================
/// One part before it is put onto the ground.
// ============================================================
struct Cut {
    sheet: Sheet,

    // ----------------------------------------------------------------------
    /// Which points its places are, as far as the sides have them.
    // ----------------------------------------------------------------------
    points: Vec<Option<usize>>,

    // ------------------------------------------------------------
    /// The first step of each round of its sides.
    // ------------------------------------------------------------
    rounds: Vec<(usize, usize)>,
}

// ============================================================
/// How new parts have to be turned, for each of them.
// ============================================================
struct Turned {
    // ------------------------------------------------------------
    /// Whether its faces are turned over.
    // ------------------------------------------------------------
    over: Vec<bool>,

    // --------------------------------------------------------------------------------
    /// Whether it lies on the side of the ground that they look away from before
    /// they are turned.
    // --------------------------------------------------------------------------------
    behind: Vec<bool>,
    said: Vec<String>,
}

// ============================================================
/// The points while they are made.
// ============================================================
struct Pool {
    co: Vec<V3>,

    // ----------------------------------------------------------------------
    /// Where the ground looks at each, as far as it was needed.
    // ----------------------------------------------------------------------
    looks: Vec<Option<V3>>,
    made: Made,
}

impl Pool {
    // --------------------------------------------------------------------------------
    /// The points around a part, and the places between them as they are before
    /// they are put onto the ground.
    // --------------------------------------------------------------------------------
    fn cut(
        &mut self,
        lines: &mut Lines,
        laid: &Laid,
        rows: usize,
        found: &Found,
    ) -> Result<Cut, String> {
        let mut side = |side: &[Pass]| -> Result<Vec<usize>, String> {
            let mut run: Vec<usize> = Vec::new();
            for (piece, ahead) in side {
                let mut own = self.divide(lines, piece, found[piece])?;
                if !ahead {
                    own.reverse();
                }
                run.extend(own.into_iter().skip(usize::from(!run.is_empty())));
            }
            Ok(run)
        };
        let (sides, corners) = match &laid.sides {
            Sides::Four([a, b, c, d]) => (vec![side(a)?, side(b)?, side(c)?, side(d)?], 4),
            Sides::Round([a, c]) => (vec![open_end(&side(a)?), open_end(&side(c)?)], 0),
        };
        let count = sides.iter().map(Vec::len).sum::<usize>() - corners;
        if sides.iter().flatten().collect::<HashSet<_>>().len() < count {
            return Err(format!(
                "{}: its sides touch each other; each needs points of its own",
                laid.part.name
            ));
        }
        let walk = lines.walk(laid.part)?;
        let led = |sheet: Sheet| {
            if let Some(walk) = &walk {
                walk.led(sheet)
            } else {
                sheet
            }
        };
        let mut at = |side: &[usize]| {
            side.iter()
                .map(|&v| (self.co[v], self.looks_of(lines, v)))
                .collect::<Vec<At>>()
        };
        // Where a round of the sides begins, and the first place after it.
        let start = |side: &[usize]| (side[0], side[1]);
        if let [a, b, c, d] = &sides[..] {
            let sheet = led(Sheet::four([&at(a), &at(b), &at(c), &at(d)]));
            let mut points = vec![None; sheet.places.len()];
            let (wide, last) = (sheet.wide, sheet.rows - 1);
            let mut put = |i: usize, j: usize, v: usize| points[i * wide + j] = Some(v);
            a.iter().enumerate().for_each(|(j, &v)| put(0, j, v));
            b.iter().enumerate().for_each(|(i, &v)| put(i, wide - 1, v));
            c.iter()
                .enumerate()
                .for_each(|(j, &v)| put(last, wide - 1 - j, v));
            d.iter().enumerate().for_each(|(i, &v)| put(last - i, 0, v));
            return Ok(Cut {
                sheet,
                points,
                rounds: vec![start(a)],
            });
        }
        let (first, last) = (&sides[0], beside(&sides[0], &sides[1], |&v| self.co[v]));
        let mut at = |side: &[usize]| {
            side.iter()
                .map(|&v| (self.co[v], self.looks_of(lines, v)))
                .collect::<Vec<At>>()
        };
        let sheet = led(Sheet::round(&at(first), &at(&last), rows + 1));
        let inner = vec![None; (rows - 1) * sheet.wide];
        let points = [
            first.iter().copied().map(Some).collect(),
            inner,
            last.into_iter().map(Some).collect(),
        ]
        .concat();
        Ok(Cut {
            sheet,
            points,
            rounds: vec![start(first), start(&sides[1])],
        })
    }

    fn point(&mut self, at: V3, looks: V3) -> usize {
        self.co.push(at);
        self.looks.push(Some(looks));
        self.co.len() - 1
    }

    // ----------------------------------------------------------------------
    /// The point that a point of the plan is, or a new one there.
    // ----------------------------------------------------------------------
    fn stop(&mut self, name: &String, (at, looks): At) -> usize {
        if let Some(v) = number(name).or(self.made.seats.get(name).copied()) {
            return v;
        }
        let v = self.point(at, looks);
        self.made.seats.insert(name.clone(), v);
        v
    }

    fn looks_of(&mut self, lines: &Lines, v: usize) -> V3 {
        *self.looks[v].get_or_insert_with(|| lines.ground.facing_at(lines.working, v))
    }

    // --------------------------------------------------------------------------------
    /// The points of a piece: those it has, or new ones as far from each other
    /// along it. Two pieces that meet have the point there in common.
    // --------------------------------------------------------------------------------
    fn divide(
        &mut self,
        lines: &mut Lines,
        piece: &Piece,
        count: usize,
    ) -> Result<Vec<usize>, String> {
        if let Some(points) = self.made.pieces.get(piece) {
            return Ok(points.clone());
        }
        let Stretch {
            places,
            looks,
            points,
        } = lines.stretch(piece)?;
        let points = match points {
            Some(points) => points,
            None => {
                let run: Vec<At> = places.iter().copied().zip(looks.iter().copied()).collect();
                let own = spread(&run, count + 1);
                let (first, last) = (
                    self.stop(&piece.from, own[0]),
                    self.stop(&piece.to, own[count]),
                );
                // Ends that stand elsewhere by now take the line along, each as far as it is near.
                let off = [
                    sub(self.co[first], own[0].0),
                    sub(self.co[last], own[count].0),
                ];
                let ground = lines.ground;
                let flat = places.iter().all(|&at| ground.in_middle(at));
                let mut points = vec![first];
                for (k, &(at, looks)) in own.iter().enumerate().take(count).skip(1) {
                    let share = k as f64 / count as f64;
                    let at = add(at, add(scale(off[0], 1.0 - share), scale(off[1], share)));
                    let (at, looks) = lines.settled(at, looks, flat);
                    points.push(self.point(at, looks));
                }
                points.push(last);
                points
            }
        };
        self.made.seats.insert(piece.from.clone(), points[0]);
        self.made
            .seats
            .insert(piece.to.clone(), points[points.len() - 1]);
        self.made.pieces.insert(piece.clone(), points.clone());
        Ok(points)
    }
}

// --------------------------------------------------------------------------------
/// A new point is taken to lie on an old face when it is no further from it
/// than this part of an old edge.
// --------------------------------------------------------------------------------
const NEAR_OLD: f64 = 0.5;

impl Woven {
    // --------------------------------------------------------------------------------
    /// The whole mesh with the new faces on both halves in place of those that
    /// leave.
    // --------------------------------------------------------------------------------
    pub fn placed(&self, working: &Working, leaving: &[usize]) -> Result<Placed, String> {
        let old = working.co.len();
        let new = self.co.len() - old;
        // The image of each point; the images of new points come after all of these.
        let mut images = BTreeMap::new();
        if let Some(mirror) = &working.mirror {
            for v in self
                .faces
                .iter()
                .flat_map(|part| &part.1)
                .flatten()
                .copied()
            {
                let image = match v {
                    v if v < old => working.twins[v]
                        .ok_or_else(|| format!("the point {v} has no twin on the other half"))?,
                    v if self.co[v][mirror.axis] == mirror.origin => v,
                    v => v + new,
                };
                images.insert(v, image);
            }
        }
        let mut faces: Vec<(Option<usize>, Vec<usize>)> = Vec::new();
        let leaves: HashSet<usize> = leaving.iter().copied().collect();
        faces.extend(
            working
                .faces
                .iter()
                .enumerate()
                .filter(|(f, _)| !leaves.contains(f))
                .map(|(f, face)| (Some(f), face.clone())),
        );
        let mut of = Vec::new();
        for (_, own) in &self.faces {
            of.push((faces.len()..faces.len() + own.len()).collect());
            faces.extend(own.iter().map(|face| (None, face.clone())));
        }
        if working.mirror.is_some() {
            let image = |face: &Vec<usize>| face.iter().rev().map(|v| images[v]).collect();
            faces.extend(
                self.faces
                    .iter()
                    .flat_map(|part| &part.1)
                    .map(|face| (None, image(face))),
            );
        }

        // Points that only had faces that leave go with them.
        let mut used = vec![false; old + 2 * new];
        faces
            .iter()
            .flat_map(|face| &face.1)
            .for_each(|&v| used[v] = true);
        (0..old)
            .filter(|&v| working.mesh.faces_of[v].is_empty())
            .for_each(|v| used[v] = true);
        let mut count = 0;
        let to: Vec<Option<usize>> = used
            .iter()
            .map(|&used| {
                count += usize::from(used);
                used.then(|| count - 1)
            })
            .collect();
        let flip = |v: usize| {
            working
                .mirror
                .as_ref()
                .map_or(ZERO, |mirror| mirror.flip(self.co[v - new]))
        };
        let all = |from: &[V3]| -> Vec<V3> {
            let at = |v: usize| {
                if v < old {
                    from[v]
                } else if v < old + new {
                    self.co[v]
                } else {
                    flip(v)
                }
            };
            (0..used.len()).filter(|&v| used[v]).map(at).collect()
        };
        let pairs = images
            .iter()
            .filter(|(v, _)| **v >= old)
            .filter_map(|(&v, &w)| to[v].zip(to[w]))
            .collect();
        let (from, faces): (Vec<Option<usize>>, Vec<Vec<usize>>) = faces
            .into_iter()
            .map(|(from, face)| (from, face.iter().filter_map(|&v| to[v]).collect()))
            .unzip();
        let co = all(&working.co);
        let from_points = came_from(working, leaving, &co, &to[..old]);
        let mesh = Rebuilt {
            co,
            shape: all(&working.shape),
            faces,
            faces_from: from,
            points_to: to[..old].to_vec(),
            pairs,
            from_points,
        };
        Ok(Placed {
            mesh,
            faces: of,
            numbers: to[..old + new].to_vec(),
        })
    }

    // --------------------------------------------------------------------------------
    /// The points of a line as far as it is made, and whether that is all of it.
    // --------------------------------------------------------------------------------
    pub fn line(&self, pieces: &[Piece]) -> (Vec<usize>, bool) {
        let mut run: Vec<usize> = Vec::new();
        let mut whole = true;
        for piece in pieces {
            match self.made.pieces.get(piece) {
                Some(points) if whole => {
                    run.extend(points.iter().skip(usize::from(!run.is_empty())))
                }
                Some(points) => run.extend(points),
                None => whole = false,
            }
        }
        (run, whole)
    }
}

// --------------------------------------------------------------------------------
/// What new points came from where faces are made again: the place on a face
/// that leaves, when they lie on one. So the weights and shape keys painted
/// there come along. Elsewhere there is nothing to come from.
// --------------------------------------------------------------------------------
fn came_from(
    working: &Working,
    leaving: &[usize],
    co: &[V3],
    points_to: &[Option<usize>],
) -> Vec<Shares> {
    if leaving.is_empty() {
        return Vec::new();
    }
    let triangles: Vec<[usize; 3]> = leaving
        .iter()
        .flat_map(|&f| triangles(&working.co, &working.faces[f]))
        .collect();
    let sides = leaving.iter().flat_map(|&f| steps(&working.faces[f], true));
    let near = median(
        &sides
            .map(|(a, b)| distance(working.co[a], working.co[b]))
            .collect::<Vec<_>>(),
    ) * NEAR_OLD;
    let surface = Surface::new(&working.co, triangles.into_iter(), near);
    let kept: HashSet<usize> = points_to.iter().flatten().copied().collect();
    let one = |(w, &at): (usize, &V3)| {
        if kept.contains(&w) {
            return Vec::new();
        }
        let hit = surface.hit(at, ZERO);
        if hit.distance > near {
            return Vec::new();
        }
        let parts = hit.spot.corners.into_iter().zip(hit.spot.parts);
        parts
            .filter(|&(_, share)| share > 0.0)
            .map(|(v, share)| (v as u32, share))
            .collect()
    };
    co.iter().enumerate().map(one).collect()
}
