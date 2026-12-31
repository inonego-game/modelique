/* BLOCK_HEADER_BEGIN =======================================================================
File    : count.rs
Updated : 2026-12-31

# Description
How many cells each piece of a line gets. Sides across from each other need as many, so all
parts whose points are picked are counted together, also those that are not made yet.

# Notes and constraints
Counts are whole numbers; what cannot be is told with the rows of the plan that ask for it.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeSet, HashMap};

use modelique_mesh::length::long;

use crate::line::{Lines, Pass, Piece, Sides, Stretch, ends};
use crate::plan::{Course, Part, Shape};
use crate::whole::{Tie, Want, solve};

// ======================================================================
/// A part whose points are all picked, with what goes around it.
// ======================================================================
pub struct Laid<'a> {
    // ------------------------------------------------------------
    /// The part of the plan.
    // ------------------------------------------------------------
    pub part: &'a Part,

    // ------------------------------------------------------------
    /// Its sides as pieces of lines.
    // ------------------------------------------------------------
    pub sides: Sides,

    // ------------------------------------------------------------
    /// Whether it has faces that stay.
    // ------------------------------------------------------------
    pub made: bool,
}

impl Laid<'_> {
    // ------------------------------------------------------------
    /// All pieces of its sides.
    // ------------------------------------------------------------
    pub fn pieces(&self) -> impl Iterator<Item = Piece> {
        self.sides.rounds().into_iter().flatten().map(|pass| pass.0)
    }
}

// ============================================================
/// Why some numbers are tied.
// ============================================================
enum Why {
    // ------------------------------------------------------------
    /// Two sides of this part are across from each other.
    // ------------------------------------------------------------
    Across(usize),

    // ------------------------------------------------------------
    /// Its rows were given.
    // ------------------------------------------------------------
    Rows(usize),

    // ------------------------------------------------------------
    /// The count of a line was given.
    // ------------------------------------------------------------
    Line(String),
}

// ======================================================================
/// The pieces whose cells are counted, and what binds them.
// ======================================================================
pub struct Counts {
    // ------------------------------------------------------------
    /// Which of `wants` each piece is.
    // ------------------------------------------------------------
    pieces: HashMap<Piece, usize>,
    wants: Vec<Want>,

    // ------------------------------------------------------------
    /// The same as if no region had to be finer.
    // ------------------------------------------------------------
    even: Vec<Want>,
    ties: Vec<Tie>,
    why: Vec<Why>,

    // --------------------------------------------------------------------------------
    /// Parts that have their faces. Their sides are as they are, also where a row
    /// that turns inside of one gave a side more cells than the one across from it
    /// has.
    // --------------------------------------------------------------------------------
    made: Vec<bool>,
}

// ============================================================
/// How many cells each piece gets.
// ============================================================
pub type Found = HashMap<Piece, usize>;

// --------------------------------------------------------------------------------
/// How many faces parts have that are so many cells across and have so many
/// rows.
// --------------------------------------------------------------------------------
pub fn faces(sizes: &[(usize, usize)]) -> usize {
    sizes.iter().fold(0, |sum, &(across, rows)| {
        sum.saturating_add(across.saturating_mul(rows))
    })
}

impl Counts {
    // ----------------------------------------------------------------------
    /// What is wanted of all pieces. Those of `made` have their number.
    // ----------------------------------------------------------------------
    pub fn new(
        lines: &mut Lines,
        parts: &[Laid],
        made: &HashMap<Piece, Vec<usize>>,
    ) -> Result<Counts, String> {
        let (wants, even, ties, why) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let done = parts.iter().map(|laid| laid.made).collect();
        let mut counts = Counts {
            pieces: HashMap::new(),
            wants,
            even,
            ties,
            why,
            made: done,
        };
        for (k, laid) in parts.iter().enumerate() {
            let finer = if let Shape::Region { finer, .. } = laid.part.shape {
                finer
            } else {
                1.0
            };
            for piece in laid.pieces() {
                counts.want(lines, &piece, finer, made)?;
            }
            let numbers = |side: &[Pass]| {
                side.iter()
                    .map(|pass| counts.pieces[&pass.0])
                    .collect::<Vec<usize>>()
            };
            let across = |one: &[Pass], other: &[Pass]| Tie {
                these: numbers(one),
                those: numbers(other),
                more: 0,
            };
            let mut ties = Vec::new();
            let mut rows_of = None;
            let (first, second) = match &laid.sides {
                Sides::Four([a, b, c, d]) => {
                    ties.push(across(b, d));
                    rows_of = Some(numbers(b));
                    (a.clone(), crate::line::back(c))
                }
                Sides::Round([a, c]) => (a.clone(), c.clone()),
            };
            ties.push(across(&first, &second));
            let mut why: Vec<Why> = ties.iter().map(|_| Why::Across(k)).collect();
            if let Shape::Band { other, rows, .. } = &laid.part.shape {
                if let Some((these, &more)) = rows_of.zip(rows.as_ref()) {
                    ties.push(Tie {
                        these,
                        those: Vec::new(),
                        more,
                    });
                    why.push(Why::Rows(k));
                }
                if other.is_none() {
                    // What a point was put on to lies right across from it.
                    let one = |(one, other)| {
                        across(std::slice::from_ref(one), std::slice::from_ref(other))
                    };
                    ties.extend(first.iter().zip(&second).map(one));
                    why.extend(first.iter().map(|_| Why::Across(k)));
                }
            }
            counts.ties.extend(ties);
            counts.why.extend(why);
        }
        let plan = lines.plan;
        for (line, count) in plan
            .lines
            .iter()
            .filter_map(|line| Some((line, line.count?)))
        {
            if !counts.pieces.keys().any(|piece| piece.line == line.name) {
                continue;
            }
            let pieces = lines.pieces(&line.name)?;
            for piece in &pieces {
                counts.want(lines, piece, 1.0, made)?;
            }
            let half = matches!(line.course, Course::Cut) && lines.halved(&line.name)?;
            if half {
                alike(&line.name, count)?;
            }
            let these = pieces.iter().map(|piece| counts.pieces[piece]).collect();
            counts.ties.push(Tie {
                these,
                those: Vec::new(),
                more: if half { count / 2 } else { count },
            });
            counts.why.push(Why::Line(line.name.clone()));
        }
        Ok(counts)
    }

    fn want(
        &mut self,
        lines: &mut Lines,
        piece: &Piece,
        finer: f64,
        made: &HashMap<Piece, Vec<usize>>,
    ) -> Result<(), String> {
        let k = *self.pieces.entry(piece.clone()).or_insert(self.wants.len());
        if k == self.wants.len() {
            self.wants.push(Want {
                best: 0.0,
                least: 1,
                most: None,
            });
            self.even.push(Want {
                best: 0.0,
                least: 1,
                most: None,
            });
        }
        let Stretch { places, points, .. } = lines.stretch(piece)?;
        if let Some(points) = made.get(piece).or(points.as_ref()) {
            let count = points.len() - 1;
            self.wants[k] = Want {
                best: count as f64,
                least: count,
                most: Some(count),
            };
            self.even[k] = self.wants[k];
            return Ok(());
        }
        let even = long(&places, false) / lines.cell;
        let best = even * finer;
        // What was asked to be finer has to be; everything else only comes near to its size. A ring of fewer than
        // three cells is none.
        let asked = if finer > 1.0 { best.ceil() as usize } else { 1 };
        let ring = match lines.lay(&piece.line)?.closed {
            true if piece.from == piece.to => 3,
            true => 2,
            false => 1,
        };
        let ring = if ring == 2 && lines.pieces(&piece.line)?.len() > 2 {
            1
        } else {
            ring
        };
        let want = &mut self.wants[k];
        *want = Want {
            best: want.best.max(best),
            least: want.least.max(asked).max(ring),
            ..*want
        };
        self.even[k] = Want {
            best: even,
            least: ring,
            most: None,
        };
        Ok(())
    }

    // --------------------------------------------------------------------------------
    /// As many cells for each piece as fit together, as near to what is wanted as
    /// can be.
    // --------------------------------------------------------------------------------
    pub fn found(&self) -> Result<Found, Vec<usize>> {
        self.solved(&self.wants, &[])
    }

    // --------------------------------------------------------------------------------
    /// How many faces the parts that are not made get at least, on one half.
    // --------------------------------------------------------------------------------
    pub fn least(&self, parts: &[Laid]) -> usize {
        let least = |side: &[Pass]| {
            side.iter().fold(0, |sum: usize, pass| {
                sum.saturating_add(self.wants[self.pieces[&pass.0]].least)
            })
        };
        let sizes = parts
            .iter()
            .filter(|laid| !laid.made)
            .map(|laid| match &laid.sides {
                Sides::Four([a, b, c, d]) => (least(a).max(least(c)), least(b).max(least(d))),
                Sides::Round([a, c]) => (least(a).max(least(c)), 1),
            });
        // Each cell of a side with a given number has a face of its own.
        let given = self.ties.iter().map(|tie| tie.more).max().unwrap_or(0);
        faces(&sizes.collect::<Vec<_>>()).max(given)
    }

    // ------------------------------------------------------------
    /// The same as if no region had to be finer.
    // ------------------------------------------------------------
    pub fn even(&self) -> Result<Found, Vec<usize>> {
        self.solved(&self.even, &[])
    }

    // ------------------------------------------------------------
    /// The same where the parts in `again` lose their faces.
    // ------------------------------------------------------------
    fn solved(&self, wants: &[Want], again: &[usize]) -> Result<Found, Vec<usize>> {
        let holds = |k: &usize| match self.why[*k] {
            Why::Across(part) | Why::Rows(part) => !self.made[part] || again.contains(&part),
            Why::Line(_) => true,
        };
        let holding: Vec<usize> = (0..self.ties.len()).filter(holds).collect();
        let ties: Vec<Tie> = holding.iter().map(|&k| self.ties[k].clone()).collect();
        let of_all = |wrong: Vec<usize>| {
            wrong
                .into_iter()
                .map(|k| holding[k])
                .collect::<Vec<usize>>()
        };
        let counts = solve(wants, &ties).map_err(of_all)?;
        Ok(self
            .pieces
            .iter()
            .map(|(piece, &k)| (piece.clone(), counts[k]))
            .collect())
    }

    // --------------------------------------------------------------------------------
    /// Whether numbers fit when these parts lose their faces, and so the numbers
    /// of these pieces are open again.
    // --------------------------------------------------------------------------------
    fn opened(&self, again: &[usize], open: &dyn Fn(&Piece) -> bool) -> bool {
        let mut wants = self.wants.clone();
        for (_, &k) in self.pieces.iter().filter(|(piece, _)| open(piece)) {
            wants[k] = Want {
                least: 1,
                most: None,
                ..wants[k]
            };
        }
        self.solved(&wants, again).is_ok()
    }

    // --------------------------------------------------------------------------------
    /// Why no numbers fit, and what lets them. `made` are the parts that have
    /// their faces, with how many these are, and `again` those that would lose
    /// them. Those that are `locked` have to be opened first.
    // --------------------------------------------------------------------------------
    pub fn stuck(
        &self,
        wrong: &[usize],
        parts: &[Laid],
        made: &[(usize, usize)],
        again: &[usize],
        locked: impl Fn(&str) -> bool,
    ) -> String {
        let users = |piece: &Piece| -> Vec<usize> {
            made.iter()
                .map(|made| made.0)
                .filter(|&k| parts[k].pieces().any(|own| own == *piece))
                .collect()
        };
        let mut said = Vec::new();
        let between: BTreeSet<usize> = wrong
            .iter()
            .filter_map(|&k| {
                if let Why::Across(part) = self.why[k] {
                    Some(part)
                } else {
                    None
                }
            })
            .collect();
        let name = |k: &usize| parts[*k].part.name.as_str();
        let names = between.iter().map(name).collect::<Vec<_>>().join(", ");
        // What has its number already, and how many cells that is, by whom it was given.
        let mut given: Vec<(String, usize)> = Vec::new();
        let mut give =
            |what: String, count: usize| match given.iter_mut().find(|given| given.0 == what) {
                Some(given) => given.1 += count,
                None => given.push((what, count)),
            };
        for &k in wrong {
            let tie = &self.ties[k];
            match &self.why[k] {
                Why::Line(line) => give(format!("count {} of the line {line}", tie.more), 0),
                Why::Rows(part) => give(format!("rows {} of {}", tie.more, name(part)), 0),
                Why::Across(_) => {}
            }
        }
        let mut pieces: Vec<(&Piece, &usize)> = self.pieces.iter().collect();
        pieces.sort_unstable_by_key(|piece| piece.1);
        for (piece, &k) in pieces {
            let tied = wrong
                .iter()
                .any(|&tie| self.ties[tie].these.contains(&k) || self.ties[tie].those.contains(&k));
            if let (true, Some(count)) = (tied, self.wants[k].most) {
                let by = users(piece);
                let by = if by.is_empty() {
                    "the mesh".into()
                } else {
                    by.iter().map(name).collect::<Vec<_>>().join(" and ")
                };
                give(format!("the side of {by}"), count);
            }
        }
        let listed = given.iter().map(|(what, count)| {
            if *count > 0 {
                format!("{what} ({count} cells)")
            } else {
                what.clone()
            }
        });
        let listed = listed.collect::<Vec<_>>().join(", ");
        said.push(match between.len() {
            0 => format!("these do not fit together: {listed}"),
            1 => {
                format!("{names} needs as many cells on each side as on the one across, which cannot be with {listed}")
            }
            _ => format!("{names} carry the cells of one side over to another, which cannot be with {listed}"),
        });
        // Fewer faces to make again come first.
        let mut sets: Vec<Vec<usize>> = made.iter().map(|made| vec![made.0]).collect();
        let size = |set: &Vec<usize>| {
            set.iter()
                .map(|k| {
                    made.iter()
                        .find(|made| made.0 == *k)
                        .map_or(0, |made| made.1)
                })
                .sum::<usize>()
        };
        let lets = |set: &Vec<usize>| {
            self.opened(set, &|piece| {
                let users = users(piece);
                !users.is_empty() && users.iter().all(|user| set.contains(user))
            })
        };
        sets.sort_by_key(size);
        let mut found: Vec<Vec<usize>> = sets.iter().filter(|set| lets(set)).cloned().collect();
        if found.is_empty() {
            let mut pairs: Vec<Vec<usize>> = (0..sets.len())
                .flat_map(|k| {
                    sets[k + 1..]
                        .iter()
                        .map(|other| vec![sets[k][0], other[0]])
                        .collect::<Vec<_>>()
                })
                .collect();
            pairs.sort_by_key(size);
            found.extend(pairs.into_iter().filter(|set| lets(set)).take(1));
        }
        if found.is_empty() && !made.is_empty() {
            let all: Vec<usize> = made.iter().map(|made| made.0).collect();
            found.extend(Some(all).filter(|set| lets(set)));
        }
        let shown = found.iter().take(SHOWN).map(|set| {
            let names: Vec<&str> = again.iter().chain(set.iter()).map(name).collect();
            let fill = format!("modelique mesh knit fill --again {}", names.join(","));
            let locked: Vec<&str> = names.into_iter().filter(|name| locked(name)).collect();
            match locked.is_empty() {
                true => format!("  {fill}"),
                false => format!(
                    "  modelique mesh unlock {}, and then {fill}",
                    locked.join(",")
                ),
            }
        });
        let shown: Vec<String> = shown.collect();
        match shown.len() {
            0 => said.push("change one of these in the plan".into()),
            1 => said.push("this lets it fit:".into()),
            _ => said.push("any of these lets it fit:".into()),
        }
        said.extend(shown);
        said.join("\n")
    }
}

// ----------------------------------------------------------------------
/// Refuses a count that a line around both halves cannot have.
// ----------------------------------------------------------------------
pub fn alike(line: &str, count: usize) -> Result<(), String> {
    if count % 2 == 1 {
        return Err(format!(
            "{line} goes around both halves, which are alike, so its count has to be even and not {count}"
        ));
    }
    Ok(())
}

// ------------------------------------------------------------
/// How many ways out are told at most.
// ------------------------------------------------------------
const SHOWN: usize = 4;

// ------------------------------------------------------------
/// How many cells a side has.
// ------------------------------------------------------------
pub fn along(side: &[Pass], found: &Found) -> usize {
    side.iter().map(|pass| found[&pass.0]).sum()
}

// ------------------------------------------------------------
/// The points of the plan around a part, each once.
// ------------------------------------------------------------
pub fn stops(sides: &Sides) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for pass in sides.rounds().iter().flatten() {
        for name in [ends(pass).0, ends(pass).1] {
            if !out.iter().any(|other| other == name) {
                out.push(name.into());
            }
        }
    }
    out
}
