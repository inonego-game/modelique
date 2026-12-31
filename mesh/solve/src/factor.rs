/* BLOCK_HEADER_BEGIN =======================================================================
File    : factor.rs
Updated : 2026-12-31

# Description
Taking a system apart so that it can be solved for many right sides (a sparse Cholesky factor in
blocks of three).

What a row has to do with fades into zeros the further two rows are from each other, and the
order in which rows are taken out says how many of these fill up. So the rows are cut in two
along the fewest that lie between, each half again, and what lies between comes last: a half
then never has to do with the other one.

# Notes and constraints
A factor takes 2 GB at most. What comes out does not depend on how many threads there are.
========================================================================= BLOCK_HEADER_END */

use modelique_mesh::HANDS;
use modelique_mesh::matrix::{M3, times};
use modelique_mesh::vec3::*;

use crate::groups::columns;

// GB: the most room a system taken apart may take.
const ROOM: f64 = 2.0;
// Pieces with up to so many rows are not cut any more.
const SMALL: usize = 24;
// How small a part of a piece may be that is cut off.
const LEAST: f64 = 0.35;

// So many halves are looked at beside each other.
pub(crate) const SIDE: usize = 8;

// What is left of a row's own block below this part of it is nothing but what the numbers are off
// by.
const LOST: f64 = 1e-15;
// So many products of blocks are worth another thread.
const WORTH: usize = 200_000;

// ================================================================================
/// In which order the rows are taken out, and what each has to do with then.
// ================================================================================
pub struct Order {
    // Where each row comes.
    place: Vec<usize>,
    // For each place the later ones that it has to do with once all before it are out, in their
    // order.
    below: Vec<Vec<u32>>,
}

// Pieces of a net of rows, cut up further and further.
struct Cuts<'a> {
    near: &'a [Vec<usize>],
    // The number of the piece each row is in now, and a new one for the next.
    piece: Vec<usize>,
    next: usize,
    // The rows in the order in which they are taken out, from the last to the first.
    order: Vec<usize>,
}

impl Cuts<'_> {
    // The rows of a piece that are joined with one, in rings around it, and where each ring begins.
    fn rings(&mut self, from: usize) -> (Vec<usize>, Vec<usize>) {
        let (old, new) = (self.piece[from], self.next);
        self.next += 1;
        self.piece[from] = new;
        let (mut found, mut starts) = (vec![from], vec![0]);
        while starts[starts.len() - 1] < found.len() {
            let ring = starts[starts.len() - 1]..found.len();
            starts.push(found.len());
            for at in ring {
                for &w in &self.near[found[at]] {
                    if self.piece[w] == old {
                        self.piece[w] = new;
                        found.push(w);
                    }
                }
            }
        }
        starts.pop();
        (found, starts)
    }

    fn cut(&mut self, all: Vec<usize>) {
        let mut waiting = vec![all];
        while let Some(rows) = waiting.pop() {
            let number = self.next;
            self.next += 1;
            rows.iter().for_each(|&v| self.piece[v] = number);
            for &v in &rows {
                if self.piece[v] != number {
                    continue;
                }
                let (found, _) = self.rings(v);
                let far = found[found.len() - 1];
                let (found, starts) = self.rings(far);
                // The ring with the fewest rows of those that leave enough on both sides.
                let count = found.len();
                let enough = |k: &usize| {
                    let (before, after) = (starts[*k], count - starts[*k + 1]);
                    before.min(after) as f64
                        >= LEAST * (count - (starts[*k + 1] - starts[*k])) as f64
                };
                let inner = (1..starts.len().saturating_sub(2)).filter(enough);
                let ring = inner.min_by_key(|&k| starts[k + 1] - starts[k]);
                let Some(ring) = ring.filter(|_| count > SMALL) else {
                    self.order.extend(found);
                    continue;
                };
                let (first, rest) = found.split_at(starts[ring]);
                let (between, last) = rest.split_at(starts[ring + 1] - starts[ring]);
                // Those of the ring that nothing further out is joined with stay with what is
                // inside.
                let number = self.next;
                self.next += 1;
                last.iter().for_each(|&v| self.piece[v] = number);
                let joined = |v: &usize| self.near[*v].iter().any(|&w| self.piece[w] == number);
                let (between, inside): (Vec<usize>, Vec<usize>) =
                    between.iter().partition(|v| joined(v));
                self.order.extend(between);
                waiting.push(first.iter().copied().chain(inside).collect());
                waiting.push(last.to_vec());
            }
        }
    }
}

impl Order {
    // For rows that each have to do with those named, and these with them.
    pub(crate) fn new(near: &[Vec<usize>]) -> Order {
        let count = near.len();
        let mut cuts = Cuts {
            near,
            piece: vec![0; count],
            next: 1,
            order: Vec::with_capacity(count),
        };
        cuts.cut((0..count).collect());
        let mut place = vec![0; count];
        cuts.order
            .iter()
            .rev()
            .enumerate()
            .for_each(|(at, &v)| place[v] = at);

        // What is left of a row's own when it is taken out goes on to the first of these.
        let mut below: Vec<Vec<u32>> = vec![Vec::new(); count];
        let mut handed: Vec<Vec<usize>> = vec![Vec::new(); count];
        let mut seen = vec![usize::MAX; count];
        for (at, &v) in cuts.order.iter().rev().enumerate() {
            seen[at] = at;
            let mut own: Vec<u32> = Vec::new();
            let mut add = |to: usize| {
                if to > at && seen[to] != at {
                    seen[to] = at;
                    own.push(to as u32);
                }
            };
            near[v].iter().for_each(|&w| add(place[w]));
            for from in std::mem::take(&mut handed[at]) {
                below[from].iter().for_each(|&to| add(to as usize));
            }
            own.sort_unstable();
            if let Some(&first) = own.first() {
                handed[first as usize].push(at);
            }
            below[at] = own;
        }
        Order { place, below }
    }
}

// A row once it is taken out.
pub(crate) struct Column {
    // The way back from the lower half of its own block.
    end: M3,
    // One block for each that `below` has there.
    blocks: Vec<M3>,
}

impl Column {
    // From the lower half of its own block and those below it.
    pub(crate) fn new(own: M3, blocks: Vec<M3>) -> Column {
        let [[a, ..], [b, d, _], [c, e, f]] = own;
        let end = [
            [1.0 / a, 0.0, 0.0],
            [-b / (a * d), 1.0 / d, 0.0],
            [(b * e - c * d) / (a * d * f), -e / (d * f), 1.0 / f],
        ];
        Column { end, blocks }
    }
}

// ======================================================================
/// The lower half of a system taken apart, column by column.
// ======================================================================
pub struct Factor<'a> {
    order: &'a Order,
    columns: Vec<Column>,
}

impl Factor<'_> {
    // From the blocks of each row, those of one pair the same whichever is asked for. None where it
    // has no halves.
    pub(crate) fn new<'a>(
        order: &'a Order,
        rows: &[Vec<(usize, M3)>],
    ) -> Result<Factor<'a>, String> {
        let count = rows.len();
        let sizes = || order.below.iter().map(Vec::len);
        let room = (sizes().sum::<usize>() * size_of::<M3>()) as f64 / (1u64 << 30) as f64;
        if room > ROOM {
            return Err(format!(
                "to solve {count} points at once takes {room:.1} GB, more than the {ROOM} that may be used"
            ));
        }
        // What each column has before anything is taken out.
        let mut given: Vec<Vec<(usize, M3)>> = vec![Vec::new(); count];
        for (v, row) in rows.iter().enumerate() {
            let at = order.place[v];
            let own = row
                .iter()
                .map(|(w, block)| (order.place[*w], *block))
                .filter(|(column, _)| *column <= at);
            own.for_each(|(column, block)| given[column].push((at, block)));
        }
        let hands = (sizes().map(|size| size * size / 2).sum::<usize>() / WORTH).clamp(1, HANDS);
        let columns = columns(&order.below, &given, hands, LOST);
        Ok(Factor {
            order,
            columns: columns.ok_or("the flow could not be solved")?,
        })
    }

    // ------------------------------------------------------------
    /// The ways of the rows for one right side.
    // ------------------------------------------------------------
    pub fn solve(&self, right: &[V3]) -> Vec<V3> {
        let order = self.order;
        let mut x = self.halfway(right.iter().copied().enumerate());
        for at in (0..x.len()).rev() {
            let mut own = x[at];
            for (&to, block) in self.column(at) {
                own = sub(own, crossed(block, x[to as usize]));
            }
            x[at] = crossed(&self.columns[at].end, own);
        }
        order.place.iter().map(|&at| x[at]).collect()
    }

    // About how many multiplications `solve` takes.
    pub(crate) fn steps(&self) -> usize {
        let blocks: usize = self
            .columns
            .iter()
            .map(|column| 1 + column.blocks.len())
            .sum();
        2 * 9 * blocks
    }

    // Half of the way to where a push on some rows moves all; see `Half`.
    pub(crate) fn half(&self, push: impl Iterator<Item = (usize, V3)>) -> Half {
        let all = self.halfway(push);
        let mut own: Vec<(u32, V3)> =
            Vec::with_capacity(all.iter().filter(|x| **x != ZERO).count());
        own.extend(
            all.into_iter()
                .enumerate()
                .filter(|(_, x)| *x != ZERO)
                .map(|(at, x)| (at as u32, x)),
        );
        Half(own)
    }

    fn halfway(&self, right: impl Iterator<Item = (usize, V3)>) -> Vec<V3> {
        let mut x = vec![ZERO; self.columns.len()];
        right.for_each(|(row, value)| {
            x[self.order.place[row]] = add(x[self.order.place[row]], value)
        });
        for at in 0..x.len() {
            if x[at] != ZERO {
                x[at] = times(&self.columns[at].end, x[at]);
                let own = x[at];
                for (&to, block) in self.column(at) {
                    x[to as usize] = sub(x[to as usize], times(block, own));
                }
            }
        }
        x
    }

    fn column(&self, at: usize) -> impl Iterator<Item = (&u32, &M3)> {
        self.order.below[at].iter().zip(&self.columns[at].blocks)
    }
}

// What a push on some rows comes to halfway through solving, which is nothing for most places. How
// far one push moves another along the directions of that is the product of the two, the same both
// ways.
pub(crate) struct Half(Vec<(u32, V3)>);

impl Half {
    // Puts it as number k of several beside each other, with one value of each for every place.
    pub(crate) fn put(&self, all: &mut [[[f64; SIDE]; 3]], k: usize) {
        self.0
            .iter()
            .for_each(|&(at, x)| (0..3).for_each(|a| all[at as usize][a][k] = x[a]));
    }

    // The products with several beside each other.
    pub(crate) fn products(&self, all: &[[[f64; SIDE]; 3]]) -> [f64; SIDE] {
        let mut sum = [0.0; SIDE];
        for &(at, x) in &self.0 {
            let [a, b, c] = &all[at as usize];
            for k in 0..SIDE {
                sum[k] += x[0] * a[k] + x[1] * b[k] + x[2] * c[k];
            }
        }
        sum
    }

    // Adds it, times a force, to one value for every place.
    pub(crate) fn add_to(&self, all: &mut [V3], force: f64) {
        self.0
            .iter()
            .for_each(|&(at, x)| all[at as usize] = add(all[at as usize], scale(x, force)));
    }

    // Bytes.
    pub(crate) fn room(&self) -> usize {
        size_of_val(self.0.as_slice())
    }

    pub(crate) fn product(&self, spread: &[V3]) -> f64 {
        self.0
            .iter()
            .map(|&(at, x)| dot(x, spread[at as usize]))
            .sum()
    }
}

// The matrix, turned around, times a vector.
fn crossed(m: &M3, v: V3) -> V3 {
    [0, 1, 2].map(|k| m[0][k] * v[0] + m[1][k] * v[1] + m[2][k] * v[2])
}
