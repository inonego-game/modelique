/* BLOCK_HEADER_BEGIN =======================================================================
File    : threads.rs
Updated : 2026-12-30

# Description
Work shared among a few threads of the standard library.

# Notes and constraints
What comes out does not depend on how many threads there are.
========================================================================= BLOCK_HEADER_END */

use std::panic::resume_unwind;
use std::thread::{self, ScopedJoinHandle};

// ------------------------------------------------------------
/// How many threads work at most.
// ------------------------------------------------------------
const MOST: usize = 8;

// ----------------------------------------------------------------------
/// All that the work puts out for the items, in their order.
///
/// Each thread takes at least `least` items, so little work stays on one.
/// What the work puts out for an item must depend on that item alone,
/// not on the items before it in the same thread.
// ----------------------------------------------------------------------
pub fn shared<T: Sync, R: Send>(
    items: &[T],
    least: usize,
    work: impl Fn(&T, &mut Vec<R>) + Sync,
) -> Vec<R> {
    let most = thread::available_parallelism()
        .map_or(1, usize::from)
        .min(MOST);
    split((items.len() / least.max(1)).clamp(1, most), items, work)
}

fn split<T: Sync, R: Send>(
    hands: usize,
    items: &[T],
    work: impl Fn(&T, &mut Vec<R>) + Sync,
) -> Vec<R> {
    let mut parts = items.chunks(items.len().div_ceil(hands).max(1));
    let all = |part: &[T]| {
        let mut out = Vec::with_capacity(part.len());
        part.iter().for_each(|item| work(item, &mut out));
        out
    };
    let (all, ours) = (&all, parts.next().unwrap_or_default());
    thread::scope(|scope| {
        let others: Vec<_> = parts.map(|part| scope.spawn(move || all(part))).collect();
        let mut out = all(ours);
        // What fails on another thread fails here too.
        let done = |other: ScopedJoinHandle<'_, Vec<R>>| {
            other
                .join()
                .unwrap_or_else(|failure| resume_unwind(failure))
        };
        let others: Vec<Vec<R>> = others.into_iter().map(done).collect();
        out.reserve_exact(others.iter().map(Vec::len).sum());
        others
            .into_iter()
            .for_each(|mut other| out.append(&mut other));
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_number_of_threads_gives_the_same() {
        let items: Vec<u32> = (0..1001).collect();
        let work =
            |&item: &u32, out: &mut Vec<u32>| out.extend((0..item % 3).map(|n| item * 10 + n));
        let one = split(1, &items, work);
        for hands in [2, 3, 7, 2000] {
            assert_eq!(split(hands, &items, work), one);
        }
        assert_eq!(shared(&items, 100, work), one);
        assert!(shared(&[], 100, work).is_empty());
    }
}
