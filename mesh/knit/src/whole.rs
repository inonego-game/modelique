/* BLOCK_HEADER_BEGIN =======================================================================
File    : whole.rs
Updated : 2026-12-31

# Description
Whole numbers as near as can be to wanted ones, while some sums of them stay equal.  Without the
numbers being whole this is a linear program. It is solved by the dual simplex method, which can
begin at once: every number at its best, and the sums still wrong. What does not come out whole
is tried once rounded down and once up.

# Notes and constraints
A solver for small linear problems in whole numbers; nothing of meshes is in it.
========================================================================= BLOCK_HEADER_END */

// ============================================================
/// What is wanted of one number.
// ============================================================
#[derive(Clone, Copy, Debug)]
pub struct Want {
    // --------------------------------------------------------------------------------
    /// Being off counts as its square, by this or by 1 where it is less. So what
    /// has to be off is shared out evenly: numbers whose sum is given all become
    /// larger or smaller by the same share.
    // --------------------------------------------------------------------------------
    pub best: f64,

    // ------------------------------------------------------------
    /// The least that it may be.
    // ------------------------------------------------------------
    pub least: usize,

    // ------------------------------------------------------------
    /// The most that it may be.
    // ------------------------------------------------------------
    pub most: Option<usize>,
}

// ======================================================================
/// These numbers together shall be as many as those and `more`.
// ======================================================================
#[derive(Clone, Debug)]
pub struct Tie {
    // ------------------------------------------------------------
    /// The pieces on one side.
    // ------------------------------------------------------------
    pub these: Vec<usize>,

    // ------------------------------------------------------------
    /// Those on the other.
    // ------------------------------------------------------------
    pub those: Vec<usize>,

    // ------------------------------------------------------------
    /// How many more the first have.
    // ------------------------------------------------------------
    pub more: usize,
}

// ------------------------------------------------------------
/// Below this a number counts as 0.
// ------------------------------------------------------------
const NOTHING: f64 = 1e-9;

// ------------------------------------------------------------
/// How far from whole a number may be from rounding.
// ------------------------------------------------------------
const ROUND: f64 = 1e-6;

// ------------------------------------------------------------
/// How often numbers are split into two cases at most.
// ------------------------------------------------------------
const CASES: usize = 2000;

// --------------------------------------------------------------------------------
/// Whole numbers that are farther from where a way begins than this have one
/// cost for some of them together: for one in so many of those before them.
// --------------------------------------------------------------------------------
const OWN: f64 = 32.0;

// --------------------------------------------------------------------------------
/// How much apart two equally good numbers are set, so that always the same
/// one is taken.
// --------------------------------------------------------------------------------
const APART: f64 = 1e-6;

// ================================================================================
/// A part of the way of a number from its best: what each whole number on it
/// costs, and how long it is at most. Those farther away cost more, so the
/// nearer ones are used first.
// ================================================================================
struct Leg {
    of: usize,
    up: bool,
    cost: f64,
    long: f64,
}

impl Want {
    fn cost(&self, n: f64) -> f64 {
        (n - self.best).powi(2) / self.best.max(1.0)
    }

    // --------------------------------------------------------------------------------
    /// The parts of the way from a number up or down, as far as there is room:
    /// what each whole number costs on it, and how long it is. The one that comes
    /// to `far` goes on.
    // --------------------------------------------------------------------------------
    fn way(&self, start: f64, way: f64, room: f64, far: f64) -> Vec<(f64, f64)> {
        let (mut parts, mut gone) = (Vec::new(), 0.0);
        while gone < room {
            let own = (gone / OWN).floor().max(1.0).min(room - gone);
            let at = start + way * gone;
            let long = if gone + own < far { own } else { room - gone };
            parts.push(((self.cost(at + way * own) - self.cost(at)) / own, long));
            gone += long;
        }
        parts
    }
}

// ------------------------------------------------------------
/// The numbers, or which ties cannot hold together.
// ------------------------------------------------------------
pub fn solve(wants: &[Want], ties: &[Tie]) -> Result<Vec<usize>, Vec<usize>> {
    let bounds: Vec<(f64, f64)> = wants
        .iter()
        .map(|want| {
            (
                want.least as f64,
                want.most.map_or(f64::INFINITY, |most| most as f64),
            )
        })
        .collect();
    let mut cases = vec![bounds];
    let mut best: Option<(f64, Vec<f64>)> = None;
    let mut wrong = None;
    for _ in 0..CASES {
        let Some(bounds) = cases.pop() else { break };
        let (cost, found) = match nearest(wants, ties, &bounds) {
            Ok(found) => found,
            Err(ties) => {
                wrong.get_or_insert(ties);
                continue;
            }
        };
        if best.as_ref().is_some_and(|(least, _)| cost >= *least) {
            continue;
        }
        match (0..found.len()).find(|&k| (found[k] - found[k].round()).abs() > ROUND) {
            None => best = Some((cost, found)),
            Some(k) => {
                let (mut low, mut high) = (bounds.clone(), bounds);
                low[k].1 = found[k].floor();
                high[k].0 = found[k].ceil();
                // The nearer one first.
                let up = found[k].fract() > 0.5;
                cases.extend(if up { [low, high] } else { [high, low] });
            }
        }
    }
    match best {
        Some((_, found)) => Ok(found.into_iter().map(|n| n.round() as usize).collect()),
        None => Err(wrong.unwrap_or_else(|| (0..ties.len()).collect())),
    }
}

// ----------------------------------------------------------------------
/// The best numbers within bounds, whole or not, and what they cost.
// ----------------------------------------------------------------------
fn nearest(
    wants: &[Want],
    ties: &[Tie],
    bounds: &[(f64, f64)],
) -> Result<(f64, Vec<f64>), Vec<usize>> {
    let start: Vec<f64> = wants
        .iter()
        .zip(bounds)
        .map(|(want, (low, high))| want.best.round().max(*low).min(*high))
        .collect();
    // No number has to go farther than all those together that it is tied to.
    let all = |among: &[usize]| among.iter().map(|&k| start[k]).sum::<f64>();
    let far = ties
        .iter()
        .map(|tie| all(&tie.these) + all(&tie.those) + tie.more as f64)
        .fold(1.0, f64::max);
    let mut legs = Vec::new();
    for (of, (want, &(low, high))) in wants.iter().zip(bounds).enumerate() {
        for (up, room) in [(true, high - start[of]), (false, start[of] - low)] {
            let apart = APART * (1.0 + (of as f64 * 0.618_034).fract());
            let parts = want.way(start[of], if up { 1.0 } else { -1.0 }, room, far);
            legs.extend(parts.into_iter().map(|(cost, long)| Leg {
                of,
                up,
                cost: cost.max(0.0) + apart,
                long,
            }));
        }
    }
    let times = |tie: &Tie, of: usize| {
        let count = |among: &[usize]| among.iter().filter(|&&k| k == of).count() as f64;
        count(&tie.these) - count(&tie.those)
    };
    let row = |tie: &Tie| {
        legs.iter()
            .map(|leg| times(tie, leg.of) * if leg.up { 1.0 } else { -1.0 })
            .collect()
    };
    let rest = |tie: &Tie| tie.more as f64 + all(&tie.those) - all(&tie.these);
    let went = Table::new(
        &legs,
        ties.iter().map(row).collect(),
        ties.iter().map(rest).collect(),
    )
    .solved()?;
    let mut found = start.clone();
    let mut cost: f64 = wants
        .iter()
        .zip(&start)
        .map(|(want, &n)| want.cost(n))
        .sum();
    for (leg, went) in legs.iter().zip(went) {
        found[leg.of] += if leg.up { went } else { -went };
        cost += leg.cost * went;
    }
    Ok((cost, found))
}

// ================================================================================
/// The table of the simplex method. After the legs it has a column for each
/// tie, whose number may only be 0.
// ================================================================================
struct Table {
    rows: Vec<Vec<f64>>,
    cost: Vec<f64>,
    most: Vec<f64>,

    // ----------------------------------------------------------------------
    /// Which column each row stands for, and the number of that.
    // ----------------------------------------------------------------------
    of: Vec<usize>,
    now: Vec<f64>,

    // --------------------------------------------------------------------------------
    /// Whether a column that no row stands for is at its most, and not at 0.
    // --------------------------------------------------------------------------------
    full: Vec<bool>,
}

impl Table {
    fn new(legs: &[Leg], mut rows: Vec<Vec<f64>>, rest: Vec<f64>) -> Table {
        let (count, ties) = (legs.len(), rows.len());
        for (k, row) in rows.iter_mut().enumerate() {
            row.extend((0..ties).map(|own| if own == k { 1.0 } else { 0.0 }));
        }
        let with =
            |own: fn(&Leg) -> f64| legs.iter().map(own).chain((0..ties).map(|_| 0.0)).collect();
        Table {
            rows,
            cost: with(|leg| leg.cost),
            most: with(|leg| leg.long),
            of: (count..count + ties).collect(),
            now: rest,
            full: vec![false; count + ties],
        }
    }

    // ----------------------------------------------------------------------
    /// How far each leg is gone, or the ties that cannot hold together.
    // ----------------------------------------------------------------------
    fn solved(mut self) -> Result<Vec<f64>, Vec<usize>> {
        let count = self.cost.len();
        let legs = count - self.rows.len();
        loop {
            let past = |k: usize| (-self.now[k]).max(self.now[k] - self.most[self.of[k]]);
            let worst =
                (0..self.rows.len()).max_by(|&a, &b| past(a).total_cmp(&past(b)).then(b.cmp(&a)));
            let Some(out) = worst.filter(|&k| past(k) > NOTHING) else {
                break;
            };
            let low = self.now[out] < 0.0;
            let goal = if low { 0.0 } else { self.most[self.of[out]] };
            // The columns that can bring it back, those that cost the least first.
            let row = &self.rows[out];
            let raises = |column: usize| (row[column] < 0.0) != self.full[column];
            let can = |&column: &usize| {
                row[column].abs() >= NOTHING && raises(column) == low && !self.of.contains(&column)
            };
            let ratio = |column: usize| self.cost[column].abs() / row[column].abs();
            let mut can: Vec<(f64, usize)> = (0..legs)
                .filter(can)
                .map(|column| (ratio(column), column))
                .collect();
            can.sort_by(|a, b| {
                a.0.total_cmp(&b.0)
                    .then(row[b.1].abs().total_cmp(&row[a.1].abs()))
            });
            // One that is too little on its own goes all its way, and the next has only the rest to do.
            let mut left = past(out);
            let mut next = can.into_iter().map(|(_, column)| column);
            let column = loop {
                let Some(column) = next.next() else {
                    // What the row was made of says which ties are against each other.
                    let made_of = (legs..count).filter(|&k| self.rows[out][k].abs() > NOTHING);
                    return Err(made_of.map(|k| k - legs).collect());
                };
                left -= self.rows[out][column].abs() * self.most[column];
                if left <= NOTHING {
                    break column;
                }
                let step = if self.full[column] {
                    -self.most[column]
                } else {
                    self.most[column]
                };
                for (now, row) in self.now.iter_mut().zip(&self.rows) {
                    *now -= row[column] * step;
                }
                self.full[column] = !self.full[column];
            };
            self.swap(out, column, goal);
        }
        let mut went: Vec<f64> = (0..legs)
            .map(|k| if self.full[k] { self.most[k] } else { 0.0 })
            .collect();
        for (&column, &now) in self
            .of
            .iter()
            .zip(&self.now)
            .filter(|(column, _)| **column < legs)
        {
            went[column] = now;
        }
        Ok(went)
    }

    // --------------------------------------------------------------------------------
    /// Let a row stand for another column, while the one it stood for goes to
    /// `goal` and stays there.
    // --------------------------------------------------------------------------------
    fn swap(&mut self, out: usize, column: usize, goal: f64) {
        let own = self.rows[out][column];
        let step = (self.now[out] - goal) / own;
        for k in 0..self.rows.len() {
            self.now[k] -= self.rows[k][column] * step;
        }
        self.full[self.of[out]] = goal > 0.0;
        self.now[out] = step
            + if self.full[column] {
                self.most[column]
            } else {
                0.0
            };
        self.of[out] = column;
        self.rows[out].iter_mut().for_each(|x| *x /= own);
        let row = std::mem::take(&mut self.rows[out]);
        let take = |from: &mut [f64], times: f64| {
            from.iter_mut()
                .zip(&row)
                .for_each(|(x, own)| *x -= times * own)
        };
        for other in self
            .rows
            .iter_mut()
            .filter(|other| !other.is_empty() && other[column] != 0.0)
        {
            let times = other[column];
            take(other, times);
        }
        let times = self.cost[column];
        take(&mut self.cost, times);
        self.rows[out] = row;
    }
}
