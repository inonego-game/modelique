/* BLOCK_HEADER_BEGIN =======================================================================
File    : system.rs
Updated : 2026-12-31

# Description
Least squares over the ways of points: sums of points that shall come to something, set up and
solved.
========================================================================= BLOCK_HEADER_END */

use modelique_mesh::matrix::{ALL, M3, matmul, plus, times};
use modelique_mesh::vec3::*;
use modelique_mesh::working::Working;

use crate::factor::{Factor, Order};

// ============================================================
/// How the place of a point follows from an unknown way.
// ============================================================
#[derive(Clone, Copy)]
pub struct Seat {
    // ------------------------------------------------------------
    /// The row whose way the point goes.
    // ------------------------------------------------------------
    pub row: usize,

    // --------------------------------------------------------------------------------
    /// Which way it goes with x, y and z: the other way for the mirror image of a
    /// point.
    // --------------------------------------------------------------------------------
    pub turn: V3,

    // --------------------------------------------------------------------------------
    /// Whether the way is that of another point, whose mirror image this one is.
    // --------------------------------------------------------------------------------
    pub image: bool,
}

// ================================================================================
/// The unknowns are the ways of the free points from where they are, one row
/// each. A point and its mirror image share a row, so both halves come out
/// alike.
// ================================================================================
pub struct System {
    // ------------------------------------------------------------
    /// Where each point starts from.
    // ------------------------------------------------------------
    pub from: Vec<V3>,

    // ------------------------------------------------------------
    /// For the points that move.
    // ------------------------------------------------------------
    pub seat: Vec<Option<Seat>>,

    // ------------------------------------------------------------
    /// The point each row belongs to.
    // ------------------------------------------------------------
    pub points: Vec<usize>,

    // ------------------------------------------------------------
    /// Whether another point is the mirror image of this one.
    // ------------------------------------------------------------
    pub paired: Vec<bool>,

    // --------------------------------------------------------------------------------
    /// The directions in which each row can go: all, or those in the mirror
    /// plane.
    // --------------------------------------------------------------------------------
    pub open: Vec<M3>,
    // For each row: (column, block).
    pub(crate) blocks: Vec<Vec<(usize, M3)>>,

    // ------------------------------------------------------------
    /// What each row is pulled with.
    // ------------------------------------------------------------
    pub right: Vec<V3>,
    // What it costs where all points stay.
    level: f64,
}

impl System {
    // ------------------------------------------------------------
    /// For the free points of a mesh, from where they are.
    // ------------------------------------------------------------
    pub fn new(working: &Working, free: &[usize]) -> System {
        System::starting(working, &working.co, free)
    }

    // ------------------------------------------------------------
    /// The same with the points at other places.
    // ------------------------------------------------------------
    pub fn starting(working: &Working, co: &[V3], free: &[usize]) -> System {
        let mut from = co.to_vec();
        let mut seat = vec![None; from.len()];
        let mut is_free = vec![false; from.len()];
        free.iter().for_each(|&v| is_free[v] = true);
        let (mut points, mut paired, mut open) = (Vec::new(), Vec::new(), Vec::new());
        for &v in free {
            let row = points.len();
            let mut directions = ALL;
            let twin = working
                .mirror
                .as_ref()
                .and_then(|mirror| Some((mirror, working.twins[v]?)));
            if let Some((mirror, w)) = twin.filter(|&(_, w)| is_free[w]) {
                let axis = mirror.axis;
                if w == v {
                    from[v][axis] = mirror.origin;
                    directions[axis] = ZERO;
                } else if seat[v].is_some() {
                    continue;
                } else {
                    from[v] = scale(add(from[v], mirror.flip(from[w])), 0.5);
                    from[w] = mirror.flip(from[v]);
                    let mut turn = [1.0; 3];
                    turn[axis] = -1.0;
                    seat[w] = Some(Seat {
                        row,
                        turn,
                        image: true,
                    });
                }
            }
            seat[v] = Some(Seat {
                row,
                turn: [1.0; 3],
                image: false,
            });
            points.push(v);
            paired.push(twin.is_some_and(|(_, w)| w != v && is_free[w]));
            open.push(directions);
        }
        let n = points.len();
        System {
            from,
            seat,
            points,
            paired,
            open,
            blocks: vec![Vec::new(); n],
            right: vec![ZERO; n],
            level: 0.0,
        }
    }

    // --------------------------------------------------------------------------------
    /// The same sums where the rows have gone the ways `x`, and only those that
    /// `go` can go on from there.
    // --------------------------------------------------------------------------------
    pub fn onward(&self, x: &[V3], go: &[bool]) -> System {
        let kept: Vec<usize> = (0..x.len()).filter(|&i| go[i]).collect();
        let mut row = vec![None; x.len()];
        kept.iter()
            .enumerate()
            .for_each(|(new, &old)| row[old] = Some(new));
        let seat = |seat: &Option<Seat>| {
            seat.and_then(|seat| {
                Some(Seat {
                    row: row[seat.row]?,
                    ..seat
                })
            })
        };
        let block = |&(j, block): &(usize, M3)| Some((row[j]?, block));
        let done = self.apply(x);
        System {
            from: self.places(x),
            seat: self.seat.iter().map(seat).collect(),
            points: kept.iter().map(|&i| self.points[i]).collect(),
            paired: kept.iter().map(|&i| self.paired[i]).collect(),
            open: kept.iter().map(|&i| self.open[i]).collect(),
            blocks: kept
                .iter()
                .map(|&i| self.blocks[i].iter().filter_map(block).collect())
                .collect(),
            right: kept
                .iter()
                .map(|&i| times(&self.open[i], sub(self.right[i], done[i])))
                .collect(),
            level: self.cost(x),
        }
    }

    // --------------------------------------------------------------------------------
    /// What the sum of the points times their coefficients comes to when the free
    /// ones stay and each other one goes `by` its own way. Where all do that,
    /// nothing is bent.
    // --------------------------------------------------------------------------------
    pub fn still(&self, by: &[V3], points: &[usize], coefficients: &[f64]) -> V3 {
        points.iter().zip(coefficients).fold(ZERO, |sum, (&v, &c)| {
            let moved = if self.seat[v].is_some() { ZERO } else { by[v] };
            add(sum, scale(sub(self.from[v], moved), c))
        })
    }

    // --------------------------------------------------------------------------------
    /// The sum of the points times their coefficients shall be `rest`, as far as
    /// the matrix looks at it.
    // --------------------------------------------------------------------------------
    pub fn relate(&mut self, points: &[usize], coefficients: &[f64], matrix: &M3, rest: V3) {
        let given = points
            .iter()
            .zip(coefficients)
            .fold(rest, |rest, (&v, &c)| sub(rest, scale(self.from[v], c)));
        let pulled = times(matrix, given);
        self.level += 0.5 * dot(given, pulled);
        let inside = points.iter().zip(coefficients).filter_map(|(&v, &c)| {
            let seat = self.seat[v]?;
            Some((seat.row, scale(seat.turn, c)))
        });
        let inside: Vec<(usize, V3)> = inside.collect();
        for &(i, a) in &inside {
            // Nothing pulls a row to where it cannot go.
            self.right[i] = add(
                self.right[i],
                times(&self.open[i], [0, 1, 2].map(|k| a[k] * pulled[k])),
            );
            for &(j, b) in &inside {
                let block = [0, 1, 2].map(|k| [0, 1, 2].map(|l| a[k] * matrix[k][l] * b[l]));
                match self.blocks[i].iter_mut().find(|entry| entry.0 == j) {
                    Some(entry) => entry.1 = plus(&entry.1, &block),
                    None => self.blocks[i].push((j, block)),
                }
            }
        }
    }

    // ------------------------------------------------------------
    /// What the matrix makes of the ways of the rows.
    // ------------------------------------------------------------
    pub fn apply(&self, x: &[V3]) -> Vec<V3> {
        let row = |row: &Vec<(usize, M3)>| {
            row.iter()
                .fold(ZERO, |sum, (j, block)| add(sum, times(block, x[*j])))
        };
        self.blocks.iter().map(row).collect()
    }

    // --------------------------------------------------------------------------------
    /// How far the sums are from what they shall come to; less is better.
    // --------------------------------------------------------------------------------
    pub fn cost(&self, x: &[V3]) -> f64 {
        let pushed = self.apply(x);
        let rows = (0..x.len()).map(|i| dot(x[i], sub(scale(pushed[i], 0.5), self.right[i])));
        self.level + rows.sum::<f64>()
    }

    // ------------------------------------------------------------
    /// Where the points are when the rows went the ways x.
    // ------------------------------------------------------------
    pub fn places(&self, x: &[V3]) -> Vec<V3> {
        let place = |(&from, seat): (&V3, &Option<Seat>)| match seat {
            Some(seat) => add(from, [0, 1, 2].map(|k| seat.turn[k] * x[seat.row][k])),
            None => from,
        };
        self.from.iter().zip(&self.seat).map(place).collect()
    }

    // --------------------------------------------------------------------------------
    /// The order in which the rows are best taken out. It stays the same whatever
    /// is added to them.
    // --------------------------------------------------------------------------------
    pub fn order(&self) -> Order {
        let near = |row: &Vec<(usize, M3)>| row.iter().map(|entry| entry.0).collect();
        Order::new(&self.blocks.iter().map(near).collect::<Vec<_>>())
    }

    // --------------------------------------------------------------------------------
    /// The system with `more` added to each row's own block and rows that go only
    /// in their `open` directions, taken apart.
    // --------------------------------------------------------------------------------
    pub fn factored<'a>(
        &self,
        more: &[M3],
        open: &[M3],
        order: &'a Order,
    ) -> Result<Factor<'a>, String> {
        let row = |(i, row): (usize, &Vec<(usize, M3)>)| {
            let block = |&(j, block): &(usize, M3)| {
                if i != j {
                    return (j, matmul(&matmul(&open[i], &block), &open[j]));
                }
                let own = matmul(&matmul(&open[i], &plus(&block, &more[i])), &open[i]);
                // A direction in which the row cannot go has nothing to do with the rest. What
                // stands there is about as large as that, so that neither gets lost beside the
                // other.
                let size = (0..3).map(|k| own[k][k]).fold(0.0, f64::max);
                let size = if size > 0.0 { size } else { 1.0 };
                (
                    j,
                    [0, 1, 2].map(|k| add(own[k], scale(sub(ALL[k], open[i][k]), size))),
                )
            };
            row.iter().map(block).collect()
        };
        Factor::new(
            order,
            &self.blocks.iter().enumerate().map(row).collect::<Vec<_>>(),
        )
    }
}
