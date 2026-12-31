/* BLOCK_HEADER_BEGIN =======================================================================
File    : groups.rs
Updated : 2026-12-31

# Description
The lower half of a system, taken apart by groups of columns that have to do with the same rows.
The numbers of a group lie close together, so that many are worked on at once.

# Notes and constraints
What comes out does not depend on how many threads there are. Where the processor has AVX2 and
FMA, it is asked and they are used.
========================================================================= BLOCK_HEADER_END */

use std::sync::OnceLock;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::thread;

use modelique_mesh::matrix::M3;

use crate::factor::Column;

// How many columns a group has at most.
const WIDE: usize = 16;
// So many rows of numbers lie side by side.
const TALL: usize = 8;
// So many columns are taken from at once.
const AT_ONCE: usize = 4;

type Slab = [f64; TALL];

// The rows and columns of numbers of a group: its own columns, for its own rows and those below
// them.
struct Group {
    // For each `TALL` rows one slab for every column.
    slabs: Vec<Slab>,
    wide: usize,
}

impl Group {
    fn at(&self, row: usize, column: usize) -> f64 {
        self.slabs[row / TALL * self.wide + column][row % TALL]
    }
}

// a * b + c, rounded once where the processor can do so, which is also quicker there.
#[inline(always)]
fn plus<const ONCE: bool>(a: f64, b: f64, c: f64) -> f64 {
    if ONCE { a.mul_add(b, c) } else { a * b + c }
}

// The sums over all columns of one slab, each times what stands across from it.
#[inline(always)]
fn kernel<const ONCE: bool>(own: &[Slab], across: &[[f64; AT_ONCE]]) -> [Slab; AT_ONCE] {
    let mut sums = [[0.0; TALL]; AT_ONCE];
    for (own, across) in own.iter().zip(across) {
        for (sums, across) in sums.iter_mut().zip(across) {
            for k in 0..TALL {
                sums[k] = plus::<ONCE>(own[k], *across, sums[k]);
            }
        }
    }
    sums
}

// What a group has to do with the columns `first` to `last`, which are rows of it: hands on the
// product of its rows from there, slab by slab, and those rows, as (slab, column, products).
#[inline(always)]
fn products<const ONCE: bool>(
    from: &Group,
    (first, last, rows): (usize, usize, usize),
    pack: &mut Vec<[f64; AT_ONCE]>,
    mut put: impl FnMut(usize, usize, &[Slab; AT_ONCE]),
) {
    let wide = from.wide;
    for column in (first..last).step_by(AT_ONCE) {
        let across = |c: usize| {
            std::array::from_fn(|k| {
                if column + k < last {
                    from.at(column + k, c)
                } else {
                    0.0
                }
            })
        };
        pack.clear();
        pack.extend((0..wide).map(across));
        for slab in column / TALL..rows.div_ceil(TALL) {
            put(
                slab,
                column,
                &kernel::<ONCE>(&from.slabs[slab * wide..][..wide], pack),
            );
        }
    }
}

// Takes out the columns of a group once all before it are. Whether more than `lost` was left of
// each.
#[inline(always)]
fn finish<const ONCE: bool>(group: &mut Group, rows: usize, lost: &[f64]) -> bool {
    let n = group.wide;
    let mut own = vec![0.0; n * n];
    (0..n).for_each(|i| (0..=i).for_each(|j| own[i * n + j] = group.at(i, j)));
    for j in 0..n {
        let (done, rest) = own.split_at_mut(j * n + n);
        let row = &mut done[j * n..];
        let left = row[j] - row[..j].iter().map(|x| x * x).sum::<f64>();
        if left.is_nan() || left <= lost[j] {
            return false;
        }
        row[j] = left.sqrt();
        let by = 1.0 / row[j];
        for other in rest.chunks_exact_mut(n) {
            let met: f64 = other[..j].iter().zip(&row[..j]).map(|(a, b)| a * b).sum();
            other[j] = (other[j] - met) * by;
        }
    }
    for slab in 0..rows.div_ceil(TALL) {
        let slab = &mut group.slabs[slab * n..][..n];
        for j in 0..n {
            let (before, rest) = slab.split_at_mut(j);
            let mut left = rest[0];
            for (before, by) in before.iter().zip(&own[j * n..]) {
                for k in 0..TALL {
                    left[k] = plus::<ONCE>(-before[k], *by, left[k]);
                }
            }
            let by = 1.0 / own[j * n + j];
            rest[0] = left.map(|left| left * by);
        }
    }
    for i in 0..n {
        (0..n).for_each(|j| {
            group.slabs[i / TALL * n + j][i % TALL] = if j <= i { own[i * n + j] } else { 0.0 }
        });
    }
    true
}

// The two above, as this processor does them best.
#[cfg(target_arch = "x86_64")]
mod quick {
    use super::*;

    pub(crate) fn can() -> bool {
        is_x86_feature_detected!("avx2") && is_x86_feature_detected!("fma")
    }

    #[target_feature(enable = "avx2,fma")]
    pub(crate) fn products(
        from: &Group,
        rows: (usize, usize, usize),
        pack: &mut Vec<[f64; AT_ONCE]>,
        put: impl FnMut(usize, usize, &[Slab; AT_ONCE]),
    ) {
        super::products::<true>(from, rows, pack, put)
    }

    #[target_feature(enable = "avx2,fma")]
    pub(crate) fn finish(group: &mut Group, rows: usize, lost: &[f64]) -> bool {
        super::finish::<true>(group, rows, lost)
    }
}

// Part of a group's rows that are columns of a later one: which group, and from which of its rows
// to which.
struct Reach {
    from: usize,
    first: usize,
    last: usize,
}

// What a thread owes to those that wait for a group. Where it fails before it has one, they learn
// that there is none.
struct Owed<'a>(&'a OnceLock<Option<Group>>);

impl Drop for Owed<'_> {
    fn drop(&mut self) {
        let _ = self.0.set(None);
    }
}

// All columns, from what each has before anything is taken out. `below` are the later rows that
// each has to do with. None where not more than the part `lost` is left of a row's own.
pub(crate) fn columns(
    below: &[Vec<u32>],
    given: &[Vec<(usize, M3)>],
    hands: usize,
    lost: f64,
) -> Option<Vec<Column>> {
    let count = below.len();
    // A column goes on with the one before it where that has to do with it, and with nothing else
    // that it has not.
    let mut starts = vec![0];
    for at in 1..count {
        let before = &below[at - 1];
        let same = before.first() == Some(&(at as u32)) && before.len() == below[at].len() + 1;
        if !same || at - starts[starts.len() - 1] == WIDE {
            starts.push(at);
        }
    }
    let groups = if count == 0 { 0 } else { starts.len() };
    starts.push(count);
    let mut group_of = vec![0; count];
    (0..groups).for_each(|g| group_of[starts[g]..starts[g + 1]].fill(g));
    let under = |g: usize| -> &[u32] { &below[starts[g + 1] - 1] };
    let mut before: Vec<Vec<Reach>> = (0..groups).map(|_| Vec::new()).collect();
    for from in 0..groups {
        let rows = under(from);
        let mut first = 0;
        while first < rows.len() {
            let to = group_of[rows[first] as usize];
            let last =
                first + rows[first..].partition_point(|&row| (row as usize) < starts[to + 1]);
            before[to].push(Reach { from, first, last });
            first = last;
        }
    }

    #[cfg(target_arch = "x86_64")]
    let quick = quick::can();
    let take_out =
        |g: usize, done: &[OnceLock<Option<Group>>], place: &mut [usize], pack: &mut Vec<_>| {
            let (start, own_count, under_own) = (starts[g], starts[g + 1] - starts[g], under(g));
            (0..own_count).for_each(|k| place[start + k] = k);
            under_own
                .iter()
                .enumerate()
                .for_each(|(k, &row)| place[row as usize] = own_count + k);
            let (wide, rows) = (3 * own_count, 3 * (own_count + under_own.len()));
            let mut own = Group {
                slabs: vec![[0.0; TALL]; rows.div_ceil(TALL) * wide],
                wide,
            };
            let mut least = vec![0.0; wide];
            for k in 0..own_count {
                for &(to, block) in &given[start + k] {
                    for (a, b) in (0..9).map(|i| (i / 3, i % 3)) {
                        let row = 3 * place[to] + a;
                        own.slabs[row / TALL * wide + 3 * k + b][row % TALL] = block[a][b];
                    }
                    if to == start + k {
                        let whole = (0..3).map(|k| block[k][k]).fold(0.0, f64::max);
                        least[3 * k..][..3].fill(lost * whole);
                    }
                }
            }
            for reach in &before[g] {
                let from = done[reach.from].wait().as_ref()?;
                let below = under(reach.from);
                let (first, last) = (from.wide + 3 * reach.first, from.wide + 3 * reach.last);
                let all = from.wide + 3 * below.len();
                let to = |row: usize| {
                    3 * place[below[(row - from.wide) / 3] as usize] + (row - from.wide) % 3
                };
                let slabs = &mut own.slabs;
                let put = |slab: usize, column: usize, sum: &[Slab; AT_ONCE]| {
                    let columns: [Option<usize>; AT_ONCE] =
                        std::array::from_fn(|k| (column + k < last).then(|| to(column + k)));
                    for k in 0..TALL {
                        let row = slab * TALL + k;
                        if row < first || row >= all {
                            continue;
                        }
                        let row = to(row);
                        for (sum, column) in sum.iter().zip(columns) {
                            if let Some(column) = column {
                                slabs[row / TALL * wide + column][row % TALL] -= sum[k];
                            }
                        }
                    }
                };
                #[cfg(target_arch = "x86_64")]
                if quick {
                    // SAFETY: `quick` is true only where the processor said that it has AVX2 and FMA.
                    unsafe { quick::products(from, (first, last, all), pack, put) };
                    continue;
                }
                products::<{ cfg!(target_arch = "aarch64") }>(from, (first, last, all), pack, put);
            }
            #[cfg(target_arch = "x86_64")]
            if quick {
                // SAFETY: `quick` is true only where the processor said that it has AVX2 and FMA.
                return unsafe { quick::finish(&mut own, rows, &least) }.then_some(own);
            }
            finish::<{ cfg!(target_arch = "aarch64") }>(&mut own, rows, &least).then_some(own)
        };

    // Each thread takes the next group and waits for those before it that it needs. Another thread
    // has each of these already, and the first one of all waits for nothing.
    let done: Vec<OnceLock<Option<Group>>> = (0..groups).map(|_| OnceLock::new()).collect();
    let next = AtomicUsize::new(0);
    let hand = || {
        let (mut place, mut pack) = (vec![0; count], Vec::new());
        while let Some(g) = Some(next.fetch_add(1, Relaxed)).filter(|&g| g < groups) {
            let owed = Owed(&done[g]);
            let _ = owed.0.set(take_out(g, &done, &mut place, &mut pack));
        }
    };
    thread::scope(|scope| {
        (1..hands).for_each(|_| drop(scope.spawn(hand)));
        hand();
    });
    let done: Vec<Group> = done
        .into_iter()
        .map(|group| group.into_inner().flatten())
        .collect::<Option<_>>()?;
    let column = |at: usize| {
        let group = &done[group_of[at]];
        let k = at - starts[group_of[at]];
        let block = |row: usize| -> M3 {
            [0, 1, 2].map(|a| [0, 1, 2].map(|b| group.at(3 * row + a, 3 * k + b)))
        };
        Column::new(
            block(k),
            (1..=below[at].len()).map(|row| block(k + row)).collect(),
        )
    };
    Some((0..count).map(column).collect())
}
