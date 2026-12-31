/* BLOCK_HEADER_BEGIN =======================================================================
File    : balance.rs
Updated : 2026-12-31

# Description
The forces with which limits push a system off its solution, just as hard as it takes to keep
them.

# Notes and constraints
May use 1 GB for what it keeps about limits that push; more is an error.
========================================================================= BLOCK_HEADER_END */

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

use modelique_mesh::matrix::{M3, times};
use modelique_mesh::shared;
use modelique_mesh::vec3::*;

use crate::factor::{Factor, Half, SIDE};
use crate::limits::Name;

// How often limits that are missed join those that push, and the forces are balanced anew, at most.
// While others still join, a balance need not be exact, so each round only goes on from the last
// one. Where this is not enough, the next turn goes on from the same forces.
const ROUNDS: usize = 3;
// How often a round goes through the forces one by one at most before it changes them all together.
const SWEEPS: usize = 3;
// How many steps they take together.
const STEPS: usize = 20;
// The part of a force that still counts.
const TELLS: f64 = 1e-6;
// Of what the forces were off before they are changed together, what may stay.
const ENOUGH: f64 = 1e-6;
// Cells: how exactly the limits are kept.
const EXACT: f64 = 1e-4;
// What a force does to another limit counts from this part of what it does to its own.
const FAINT: f64 = 1e-9;
// Bytes: how much may be kept about how the limits that push move each other: 1 GB.
const MOST: usize = 1 << 30;

// A limit over the rows of a system: the sum of the rows, each along its direction, must be at
// least `least`.
struct Bound {
    name: Name,
    // Where its rows are among all, and how many they are.
    start: usize,
    count: usize,
    least: f64,
    // The most force it may use.
    most: f64,
    cell: f64,
    // Its force, from one try to the next.
    force: f64,
    // What is known about it once it has pushed: the number of that.
    known: Option<u32>,
}

// Another limit that pushes, by its number, and how far a force moves it.
type Other = (u32, f32);

// What is found out about a limit when it first pushes. It holds as long as the system stays the
// same.
struct Push {
    // Which limit it is.
    of: usize,
    // Its force of one unit, for how far that moves the others.
    half: Half,
    // How far one unit of its force moves the limit itself; 0 for one that cannot be moved.
    gives: f64,
    // What it does to all others known, itself too, which is the same the other way round. Not kept
    // where they are many.
    others: Vec<Other>,
}

// The limits of one system.
#[derive(Default)]
pub(crate) struct Balance {
    rows: Vec<(usize, V3)>,
    bounds: Vec<Bound>,
    pushes: Vec<Push>,
    // Whether more are known than the rows have ways to go. What each does to every other then says
    // less than where it moves the rows, and takes more room and time.
    many: bool,
}

impl Balance {
    // Adds a limit. One without rows never pushes.
    pub(crate) fn add(
        &mut self,
        name: Name,
        rows: impl Iterator<Item = (usize, V3)>,
        least: f64,
        most: f64,
        cell: f64,
    ) {
        let start = self.rows.len();
        self.rows.extend(rows);
        let count = self.rows.len() - start;
        self.bounds.push(Bound {
            name,
            start,
            count,
            least,
            most,
            cell,
            force: 0.0,
            known: None,
        });
    }

    pub(crate) fn change(&mut self, i: usize, least: f64, most: f64) {
        (self.bounds[i].least, self.bounds[i].most) = (least, most);
    }

    // Lets the limits from number `first` on begin with the forces that they had under the same
    // names.
    pub(crate) fn recall(&mut self, first: usize, forces: &BTreeMap<Name, f64>) {
        let forces: HashMap<&Name, f64> =
            forces.iter().map(|(name, &force)| (name, force)).collect();
        for bound in &mut self.bounds[first..] {
            bound.force = forces
                .get(&bound.name)
                .map_or(0.0, |force| force.min(bound.most));
        }
    }

    pub(crate) fn forces(&self) -> BTreeMap<Name, f64> {
        self.bounds
            .iter()
            .filter(|bound| bound.force > 0.0)
            .map(|bound| (bound.name, bound.force))
            .collect()
    }

    fn rows(&self, i: usize) -> &[(usize, V3)] {
        &self.rows[self.bounds[i].start..][..self.bounds[i].count]
    }

    fn along(&self, i: usize, x: &[V3]) -> f64 {
        self.rows(i)
            .iter()
            .map(|&(row, way)| dot(x[row], way))
            .sum()
    }

    fn short(&self, i: usize, x: &[V3]) -> f64 {
        self.bounds[i].least - self.along(i, x)
    }

    // Where forces move the rows, each with the number of what is known about its limit.
    fn moved(
        &self,
        factor: &Factor,
        open: &[M3],
        forces: impl Iterator<Item = (u32, f64)>,
    ) -> Vec<V3> {
        let mut right = vec![ZERO; open.len()];
        for (push, force) in forces.filter(|(_, force)| *force != 0.0) {
            for &(row, way) in self.rows(self.pushes[push as usize].of) {
                right[row] = add(right[row], scale(times(&open[row], way), force));
            }
        }
        factor.solve(&right)
    }

    // Finds out about these limits what it takes to balance them.
    fn know(
        &mut self,
        these: &[usize],
        factor: &Factor,
        open: &[M3],
        hold: f64,
    ) -> Result<(), String> {
        let new: Vec<usize> = these
            .iter()
            .copied()
            .filter(|&i| self.bounds[i].known.is_none())
            .collect();
        if new.is_empty() {
            return Ok(());
        }
        let first = self.pushes.len();
        let count = first + new.len();
        let room = |push: &Push| push.half.room() + push.others.len() * size_of::<Other>();
        let kept = AtomicUsize::new(self.pushes.iter().map(room).sum());
        let full = || match kept.load(Relaxed) > MOST {
            true => Err(format!(
                "{count} corners and near parts are in each other's way here; to solve that takes more than {} GB",
                MOST >> 30
            )),
            false => Ok(()),
        };
        let halves = shared(&new, 8, |&i, out| {
            if full().is_err() {
                return;
            }
            let half = factor.half(
                self.rows(i)
                    .iter()
                    .map(|&(row, way)| (row, times(&open[row], way))),
            );
            kept.fetch_add(half.room(), Relaxed);
            out.push(half);
        });
        full()?;
        for (of, half) in new.into_iter().zip(halves) {
            self.bounds[of].known = Some(self.pushes.len() as u32);
            self.pushes.push(Push {
                of,
                half,
                gives: 0.0,
                others: Vec::new(),
            });
        }
        if !self.many && count > 3 * open.len() {
            self.many = true;
            self.pushes
                .iter_mut()
                .for_each(|push| push.others = Vec::new());
        }

        // What a force does fades with the distance, so each limit has to do only with those around
        // it.
        let fresh: Vec<usize> = (first..count).collect();
        let packs: Vec<&[usize]> = fresh.chunks(SIDE).collect();
        let met = shared(&packs, 1, |pack, out| {
            if full().is_err() {
                return;
            }
            let mut own = vec![[[0.0; SIDE]; 3]; open.len()];
            pack.iter()
                .enumerate()
                .for_each(|(k, &i)| self.pushes[i].half.put(&mut own, k));
            let gives: Vec<f64> = pack
                .iter()
                .enumerate()
                .map(|(k, &i)| self.pushes[i].half.products(&own)[k])
                .collect();
            let mut others: Vec<Vec<Other>> = vec![Vec::new(); pack.len()];
            if !self.many {
                for (other, push) in self.pushes[..=pack[pack.len() - 1]].iter().enumerate() {
                    let far = push.half.products(&own);
                    for (k, _) in pack.iter().enumerate().filter(|(_, i)| other <= **i) {
                        if far[k].abs() > FAINT * gives[k] {
                            others[k].push((other as u32, far[k] as f32));
                        }
                    }
                }
            }
            for ((&i, gives), others) in pack.iter().zip(gives).zip(others) {
                let moves = gives > 1e-12 * self.bounds[self.pushes[i].of].cell.powi(2) / hold;
                kept.fetch_add(2 * others.len() * size_of::<Other>(), Relaxed);
                out.push(if moves {
                    (gives, others)
                } else {
                    (0.0, Vec::new())
                });
            }
        });
        full()?;
        for (i, (gives, others)) in fresh.into_iter().zip(met) {
            for &(other, far) in others.iter().filter(|other| other.0 as usize != i) {
                self.pushes[other as usize].others.push((i as u32, far));
            }
            (self.pushes[i].gives, self.pushes[i].others) = (gives, others);
        }
        Ok(())
    }

    // The solution `on` of the system, moved until it keeps the limits. A row can only go in its
    // `open` directions, and `hold` is how firmly the system holds a point one cell off.
    pub(crate) fn balanced(
        &mut self,
        on: &[V3],
        factor: &Factor,
        open: &[M3],
        hold: f64,
    ) -> Result<Vec<V3>, String> {
        let mut x = on.to_vec();
        // The limits that push are few. Those that pushed last time come first; then whichever is
        // missed joins them, until none is.
        let warm: Vec<usize> = (0..self.bounds.len())
            .filter(|&i| self.bounds[i].force > 0.0)
            .collect();
        self.know(&warm, factor, open, hold)?;
        let mut joined = vec![false; self.bounds.len()];
        warm.iter().for_each(|&i| joined[i] = true);
        let mut pushing: Vec<u32> = warm.iter().filter_map(|&i| self.bounds[i].known).collect();
        let mut force = vec![0.0; self.pushes.len()];
        for &push in &pushing {
            let Push { of, gives, .. } = self.pushes[push as usize];
            force[push as usize] = if gives > 0.0 {
                self.bounds[of].force
            } else {
                0.0
            };
        }
        go(
            &mut x,
            self.moved(
                factor,
                open,
                pushing.iter().map(|&push| (push, force[push as usize])),
            ),
        );
        let mut settled = pushing.is_empty();
        let all: Vec<usize> = (0..self.bounds.len()).collect();
        for _ in 0..ROUNDS {
            let missed = shared(&all, 4000, |&i, out| {
                if !joined[i] && self.short(i, &x) > EXACT * self.bounds[i].cell {
                    out.push(i);
                }
            });
            if missed.is_empty() && settled {
                break;
            }
            self.know(&missed, factor, open, hold)?;
            missed.iter().for_each(|&i| joined[i] = true);
            pushing.extend(missed.iter().filter_map(|&i| self.bounds[i].known));
            force.resize(self.pushes.len(), 0.0);
            let before = force.clone();
            settled = self.settle(&pushing, &mut force, &x, factor, open);
            let changes = pushing
                .iter()
                .map(|&push| (push, force[push as usize] - before[push as usize]));
            go(&mut x, self.moved(factor, open, changes));
            // Those that do not have to push now rest; one that is missed later joins again.
            pushing.retain(|&push| {
                let Push { of, gives, .. } = self.pushes[push as usize];
                joined[of] = force[push as usize] > 0.0 || gives == 0.0;
                joined[of]
            });
        }
        self.bounds.iter_mut().for_each(|bound| bound.force = 0.0);
        pushing.iter().for_each(|&push| {
            self.bounds[self.pushes[push as usize].of].force = force[push as usize]
        });
        Ok(x)
    }

    // Balances the forces, so that each limit gets what it needs and none more than that. Whether
    // they are balanced; if not, they are nearer to it than before.
    fn settle(
        &self,
        pushing: &[u32],
        force: &mut [f64],
        x: &[V3],
        factor: &Factor,
        open: &[M3],
    ) -> bool {
        let mut short = vec![0.0; self.pushes.len()];
        pushing
            .iter()
            .for_each(|&push| short[push as usize] = self.short(self.pushes[push as usize].of, x));
        let settled = (0..SWEEPS).any(|_| self.sweep(pushing, force, &mut short, open.len()) < 0.1);
        if !settled {
            self.together(pushing, force, &mut short, factor, open);
        }
        settled
    }

    // Goes through the forces, giving each what its limit still needs or can spare. How far that
    // moved a limit at most, as a part of how exactly they are kept. Where many are known, what the
    // forces have done so far is told by the rows, `count` of them.
    fn sweep(&self, pushing: &[u32], force: &mut [f64], short: &mut [f64], count: usize) -> f64 {
        let mut off = 0.0f64;
        let mut done = self.many.then(|| vec![ZERO; count]);
        for i in pushing
            .iter()
            .map(|&push| push as usize)
            .filter(|&i| self.pushes[i].gives > 0.0)
        {
            let Push {
                of,
                half,
                gives,
                others,
            } = &self.pushes[i];
            let bound = &self.bounds[*of];
            let short_now = short[i] - done.as_ref().map_or(0.0, |done| half.product(done));
            let next = (force[i] + short_now / gives).clamp(0.0, bound.most);
            let by = next - force[i];
            if by != 0.0 {
                force[i] = next;
                // A large force cannot be told more exactly than the numbers hold.
                off = off.max(by.abs() / (EXACT * bound.cell / gives).max(TELLS * next));
                match &mut done {
                    Some(done) => half.add_to(done, by),
                    None => others
                        .iter()
                        .for_each(|&(other, far)| short[other as usize] -= far as f64 * by),
                }
            }
        }
        if let Some(done) = done {
            pushing
                .iter()
                .for_each(|&i| short[i as usize] -= self.pushes[i as usize].half.product(&done));
        }
        off
    }

    // Changes all forces that are between nothing and their most at once, towards where their
    // limits are just kept (conjugate gradients). One that comes to nothing or to its most on the
    // way stays there, and the others go on. One by one they get there slowly where many limits
    // have to do with the same points.
    fn together(
        &self,
        pushing: &[u32],
        force: &mut [f64],
        short: &mut [f64],
        factor: &Factor,
        open: &[M3],
    ) {
        let most = |i: usize| self.bounds[self.pushes[i].of].most;
        let gives = |i: usize| self.pushes[i].gives;
        let pushing: Vec<usize> = pushing.iter().map(|&push| push as usize).collect();
        let between = |i: usize, force: &[f64]| force[i] > 0.0 && force[i] < most(i);
        let mut free: Vec<usize> = pushing
            .iter()
            .copied()
            .filter(|&i| gives(i) > 0.0 && between(i, force))
            .collect();
        // What forces do to all that push comes from what each does to the others, or by solving
        // anew for all of them at once, which is less where many limits have to do with few points.
        let met: usize = free.iter().map(|&i| self.pushes[i].others.len()).sum();
        let anew = self.many || factor.steps() < met;

        let mut way = vec![0.0; force.len()];
        let mut done = vec![0.0; force.len()];
        free.iter().for_each(|&i| way[i] = short[i] / gives(i));
        let mut size: f64 = free.iter().map(|&i| short[i] * way[i]).sum();
        let enough = size * ENOUGH;
        for _ in 0..STEPS {
            if size <= enough {
                break;
            }
            if anew {
                let x = self.moved(factor, open, free.iter().map(|&i| (i as u32, way[i])));
                pushing
                    .iter()
                    .for_each(|&i| done[i] = self.along(self.pushes[i].of, &x));
            } else {
                done.fill(0.0);
                for &i in &free {
                    self.pushes[i]
                        .others
                        .iter()
                        .for_each(|&(other, far)| done[other as usize] += far as f64 * way[i]);
                }
            }
            let bends: f64 = free.iter().map(|&i| way[i] * done[i]).sum();
            if bends <= 0.0 {
                break;
            }
            let room = |&i: &usize| match way[i] {
                way if way < 0.0 => force[i] / -way,
                way if way > 0.0 => (most(i) - force[i]) / way,
                _ => f64::MAX,
            };
            let first = free.iter().map(room).fold(f64::MAX, f64::min);
            let far = (size / bends).min(first);
            free.iter()
                .for_each(|&i| force[i] = (force[i] + far * way[i]).clamp(0.0, most(i)));
            pushing.iter().for_each(|&i| short[i] -= far * done[i]);
            let stopped = far == first;
            if stopped {
                free.retain(|&i| {
                    // The numbers may leave a trace between a force and where it came to.
                    if force[i] <= -1e-12 * far * way[i] {
                        force[i] = 0.0;
                    } else if force[i] >= (1.0 - 1e-12) * most(i) {
                        force[i] = most(i);
                    }
                    let stays = between(i, force);
                    if !stays {
                        way[i] = 0.0;
                    }
                    stays
                });
            }
            let next: f64 = free.iter().map(|&i| short[i] * short[i] / gives(i)).sum();
            let on = if stopped { 0.0 } else { next / size };
            size = next;
            free.iter()
                .for_each(|&i| way[i] = short[i] / gives(i) + on * way[i]);
        }
    }
}

fn go(x: &mut [V3], by: Vec<V3>) {
    x.iter_mut().zip(by).for_each(|(x, by)| *x = add(*x, by));
}
