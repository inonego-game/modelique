/* BLOCK_HEADER_BEGIN =======================================================================
File    : sheet.rs
Updated : 2026-12-31

# Description
One part as rows of places: spread evenly between its sides and put onto the ground.

# Notes and constraints
A sheet is a grid of places over one part before its faces are made.
========================================================================= BLOCK_HEADER_END */

use modelique_mesh::vec3::*;

use crate::ground::Ground;

// ============================================================
/// A place and where the surface looks there.
// ============================================================
pub type At = (V3, V3);

// --------------------------------------------------------------------------------
/// How much the way that the rows themselves look counts beside that of the
/// sides. It decides where these look all ways, as around the tip of a finger.
// --------------------------------------------------------------------------------
const OWN: f64 = 0.5;

// --------------------------------------------------------------------------------
/// Evening out ends when no place goes further than this, in cells, or after
/// so many times.
// --------------------------------------------------------------------------------
const STILL: f64 = 0.02;
const TURNS: usize = 80;

// ================================================================================
/// Rows of places, each `wide` long. The first and the last row are given, and
/// where it does not close also the two ends of each row.
// ================================================================================
#[derive(Clone)]
pub struct Sheet {
    // ------------------------------------------------------------
    /// Cells across.
    // ------------------------------------------------------------
    pub wide: usize,

    // ------------------------------------------------------------
    /// Cells down.
    // ------------------------------------------------------------
    pub rows: usize,

    // ------------------------------------------------------------
    /// Whether the last place of a row is beside the first.
    // ------------------------------------------------------------
    pub closed: bool,

    // ------------------------------------------------------------
    /// Where the places of the grid are, row by row.
    // ------------------------------------------------------------
    pub places: Vec<V3>,
    looks: Vec<V3>,
}

impl Sheet {
    // --------------------------------------------------------------------------------
    /// Between four sides that go on from each other: the last place of each is
    /// the first of the next one.
    // --------------------------------------------------------------------------------
    pub fn four(sides: [&[At]; 4]) -> Sheet {
        let [a, b, c, d] = sides;
        let (wide, rows) = (a.len(), b.len());
        let mix = |i: usize, j: usize, of: fn(&At) -> V3| {
            let (u, v) = (j as f64 / (wide - 1) as f64, i as f64 / (rows - 1) as f64);
            let (low, high) = (of(&a[j]), of(&c[wide - 1 - j]));
            let (left, right) = (of(&d[rows - 1 - i]), of(&b[i]));
            let corners = [
                (of(&a[0]), (1.0 - u) * (1.0 - v)),
                (of(&b[0]), u * (1.0 - v)),
                (of(&c[0]), u * v),
                (of(&d[0]), (1.0 - u) * v),
            ];
            let sides = [(low, 1.0 - v), (high, v), (left, 1.0 - u), (right, u)];
            let sum = sides
                .iter()
                .fold(ZERO, |sum, &(at, share)| add(sum, scale(at, share)));
            corners
                .iter()
                .fold(sum, |sum, &(at, share)| sub(sum, scale(at, share)))
        };
        let all = |of: fn(&At) -> V3| {
            (0..rows * wide)
                .map(|k| mix(k / wide, k % wide, of))
                .collect()
        };
        let mut sheet = Sheet {
            wide,
            rows,
            closed: false,
            places: all(|at| at.0),
            looks: all(|at| at.1),
        };
        // The sides themselves to the last digit.
        for j in 0..wide {
            sheet.put(0, j, a[j]);
            sheet.put(rows - 1, j, c[wide - 1 - j]);
        }
        for i in 0..rows {
            sheet.put(i, 0, d[rows - 1 - i]);
            sheet.put(i, wide - 1, b[i]);
        }
        sheet
    }

    // --------------------------------------------------------------------------------
    /// Between two closed lines, from each place of the first one to that of the
    /// same number.
    // --------------------------------------------------------------------------------
    pub fn round(first: &[At], last: &[At], rows: usize) -> Sheet {
        let wide = first.len();
        let all = |of: fn(&At) -> V3| {
            let one = |k: usize| {
                let share = (k / wide) as f64 / (rows - 1) as f64;
                add(
                    scale(of(&first[k % wide]), 1.0 - share),
                    scale(of(&last[k % wide]), share),
                )
            };
            (0..rows * wide).map(one).collect()
        };
        let mut sheet = Sheet {
            wide,
            rows,
            closed: true,
            places: all(|at| at.0),
            looks: all(|at| at.1),
        };
        for j in 0..wide {
            sheet.put(0, j, first[j]);
            sheet.put(rows - 1, j, last[j]);
        }
        sheet
    }

    // ------------------------------------------------------------
    /// Between its own sides.
    // ------------------------------------------------------------
    fn blended(&self) -> Sheet {
        let (wide, rows) = (self.wide, self.rows);
        let at = |i: usize, j: usize| (self.places[i * wide + j], self.looks[i * wide + j]);
        let row = |i: usize| (0..wide).map(|j| at(i, j)).collect::<Vec<At>>();
        if self.closed {
            return Sheet::round(&row(0), &row(rows - 1), rows);
        }
        let back = |side: Vec<At>| side.into_iter().rev().collect::<Vec<At>>();
        let side = |j: usize| (0..rows).map(|i| at(i, j)).collect::<Vec<At>>();
        Sheet::four([
            &row(0),
            &side(wide - 1),
            &back(row(rows - 1)),
            &back(side(0)),
        ])
    }

    // --------------------------------------------------------------------------------
    /// The same sides, and between them the form that `guide` has for each row and
    /// place in it.
    // --------------------------------------------------------------------------------
    pub fn guided(self, guide: impl Fn(usize, usize) -> At) -> Sheet {
        let mut led = self.clone();
        for k in 0..self.places.len() {
            led.put(
                k / self.wide,
                k % self.wide,
                guide(k / self.wide, k % self.wide),
            );
        }
        // The guide may end elsewhere than the sides are; that is evened out between them.
        let plain = led.blended();
        let mut out = self;
        for k in out.inner() {
            out.places[k] = add(led.places[k], sub(out.places[k], plain.places[k]));
            out.looks[k] = led.looks[k];
        }
        out
    }

    fn put(&mut self, i: usize, j: usize, (at, looks): At) {
        (
            self.places[i * self.wide + j],
            self.looks[i * self.wide + j],
        ) = (at, looks);
    }

    // ------------------------------------------------------------
    /// The numbers of its places that are not given.
    // ------------------------------------------------------------
    pub fn inner(&self) -> Vec<usize> {
        let of_row = |i: usize| {
            let ends = if self.closed {
                0..self.wide
            } else {
                1..self.wide - 1
            };
            ends.map(move |j| i * self.wide + j)
        };
        (1..self.rows - 1).flat_map(of_row).collect()
    }

    // ------------------------------------------------------------
    /// Its faces by the numbers of places, all wound alike.
    // ------------------------------------------------------------
    pub fn faces(&self) -> Vec<[usize; 4]> {
        let across = if self.closed {
            self.wide
        } else {
            self.wide - 1
        };
        let face = |k: usize| {
            let (i, j) = (k / across, k % across);
            let next = (j + 1) % self.wide;
            [(i, j), (i, next), (i + 1, next), (i + 1, j)].map(|(i, j)| i * self.wide + j)
        };
        (0..(self.rows - 1) * across).map(face).collect()
    }

    // --------------------------------------------------------------------------------
    /// The places before and after one along its row, and those in the rows below
    /// and above.
    // --------------------------------------------------------------------------------
    fn beside(&self, k: usize) -> [usize; 4] {
        let (i, j, wide) = (k / self.wide, k % self.wide, self.wide);
        let (before, after) = match self.closed {
            true => ((j + wide - 1) % wide, (j + 1) % wide),
            false => (j.saturating_sub(1), (j + 1).min(wide - 1)),
        };
        [
            i * wide + before,
            i * wide + after,
            i.saturating_sub(1) * wide + j,
            (i + 1).min(self.rows - 1) * wide + j,
        ]
    }

    // ------------------------------------------------------------
    /// Where its faces look at a place, as they are wound.
    // ------------------------------------------------------------
    fn own(&self, k: usize) -> V3 {
        let [before, after, below, above] = self.beside(k).map(|k| self.places[k]);
        cross(sub(after, before), sub(above, below))
    }

    // --------------------------------------------------------------------------------
    /// How much more its faces look the way that the ground does than the other
    /// way.
    // --------------------------------------------------------------------------------
    pub fn agrees(&self) -> f64 {
        (0..self.places.len())
            .map(|k| dot(self.own(k), self.looks[k]))
            .sum()
    }

    // --------------------------------------------------------------------------------
    /// Put the inner places onto the ground, on the side where the faces look as
    /// they are wound, or with `turned` the other way around.
    // --------------------------------------------------------------------------------
    pub fn settle(&mut self, ground: &Ground, turned: bool, cell: f64) {
        let inner = self.inner();
        let side = if turned { -OWN } else { OWN };
        let looks: Vec<V3> = inner
            .iter()
            .map(|&k| unit(add(self.looks[k], scale(unit(self.own(k)), side))))
            .collect();
        let down = |at: V3, looks: V3| ground.under(at, looks, cell).unwrap_or(at);
        for (&k, &looks) in inner.iter().zip(&looks) {
            self.places[k] = down(self.places[k], looks);
        }
        // Where the ground bulges this leaves some places close together. Bit by bit they are drawn between those
        // around them, and stay on the ground.
        for _ in 0..TURNS {
            let between = |k: usize| {
                scale(
                    self.beside(k)
                        .iter()
                        .fold(ZERO, |sum, &k| add(sum, self.places[k])),
                    0.25,
                )
            };
            let next: Vec<V3> = inner
                .iter()
                .zip(&looks)
                .map(|(&k, &looks)| down(between(k), looks))
                .collect();
            let far = inner
                .iter()
                .zip(&next)
                .map(|(&k, &to)| distance(self.places[k], to))
                .fold(0.0, f64::max);
            inner
                .iter()
                .zip(next)
                .for_each(|(&k, to)| self.places[k] = to);
            if far < STILL * cell {
                break;
            }
        }
    }

    // ------------------------------------------------------------
    /// How large it is.
    // ------------------------------------------------------------
    pub fn area(&self) -> f64 {
        let area = |[a, b, c, d]: [usize; 4]| {
            let at = |k: usize| self.places[k];
            let half = |a: usize, b: usize, c: usize| {
                norm(cross(sub(at(b), at(a)), sub(at(c), at(a)))) / 2.0
            };
            half(a, b, c) + half(a, c, d)
        };
        self.faces().into_iter().map(area).sum()
    }
}
