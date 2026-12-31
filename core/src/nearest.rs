/* BLOCK_HEADER_BEGIN =======================================================================
File    : nearest.rs
Updated : 2026-12-30

# Description
Finds the right word that was meant where a wrong one was given.
========================================================================= BLOCK_HEADER_END */

// ----------------------------------------------------------------------
/// The right word closest to a wrong one, when one is close.
// ----------------------------------------------------------------------
pub(crate) fn nearest<'a>(word: &str, right: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let limit = (word.trim_start_matches('-').chars().count() / 3).max(1);
    let near = right
        .into_iter()
        .map(|one| (distance(word, one), one))
        .filter(|found| found.0 <= limit);
    near.min_by_key(|found| found.0).map(|found| found.1)
}

// --------------------------------------------------------------------------------
/// The changes from one word to the other: a letter more, less, other, or two
/// swapped.
// --------------------------------------------------------------------------------
fn distance(a: &str, b: &str) -> usize {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let mut rows = vec![vec![0; b.len() + 1]; a.len() + 1];
    for (i, row) in rows.iter_mut().enumerate() {
        row[0] = i;
    }
    rows[0] = (0..=b.len()).collect();

    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let other = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (rows[i - 1][j] + 1)
                .min(rows[i][j - 1] + 1)
                .min(rows[i - 1][j - 1] + other);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1);
            }
            rows[i][j] = best;
        }
    }
    rows[a.len()][b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggests_only_close_words() {
        let right = ["status", "undo", "--steps", "--state"];
        assert_eq!(nearest("stauts", right), Some("status"));
        assert_eq!(nearest("--step", right), Some("--steps"));
        assert_eq!(nearest("render", right), None);
    }
}
