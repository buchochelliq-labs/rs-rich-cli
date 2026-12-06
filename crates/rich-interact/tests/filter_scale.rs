//! The filtering benchmark gate (`# Limits` in the crate docs): a picker
//! over a million lines answers a keystroke within a budget. The first
//! keystroke searches every line; one that extends the query searches only
//! what matched before (incremental filtering) and finds the same matches
//! in the same order. A debug build runs a twentieth of the lines, so the test
//! stays quick where CI runs it.

use std::time::{Duration, Instant};

use rich_interact::fuzzy::rank;
use rich_interact::kit::FilterState;

/// Lines like the paths `rich filter` is given: about 30 characters.
fn lines(count: usize) -> Vec<String> {
    (0..count)
        .map(|i| format!("src/module_{:04}/file_{i:07}.rs", i % 4096))
        .collect()
}

/// The time each keystroke gets, in the build this runs in.
const BUDGET: Duration = Duration::from_secs(if cfg!(debug_assertions) { 10 } else { 5 });

#[test]
fn a_keystroke_over_a_million_lines_is_within_budget() {
    let count = if cfg!(debug_assertions) {
        50_000
    } else {
        1_000_000
    };
    let mut filter = FilterState::new(lines(count));
    let start = Instant::now();
    filter.push('m');
    let first = start.elapsed();
    let mut slowest = Duration::ZERO;
    for c in "odule_0012".chars() {
        let start = Instant::now();
        filter.push(c);
        slowest = slowest.max(start.elapsed());
    }
    eprintln!("{count} lines: first keystroke {first:?}, slowest of ten more {slowest:?}");
    assert!(first < BUDGET, "the first keystroke took {first:?}");
    assert!(slowest < BUDGET, "a keystroke took {slowest:?}");
    let best = filter
        .index(0)
        .map(|index| filter.candidates()[index].as_str());
    assert!(
        best.is_some_and(|line| line.contains("module_0012")),
        "{best:?}"
    );
}

/// Incremental filtering finds what a fresh search finds, in the same
/// order, for every prefix of a few queries (case, spaces, a second term).
#[test]
fn incremental_filtering_matches_a_fresh_search() {
    let candidates = lines(5_000);
    for query in ["mod 12 rs", "Module", "src/m_1", "f 0004", "zz"] {
        let mut filter = FilterState::new(candidates.clone());
        for c in query.chars() {
            filter.push(c);
            let fresh: Vec<usize> = rank(filter.query(), candidates.iter().map(String::as_str))
                .into_iter()
                .map(|(index, _)| index)
                .collect();
            let incremental: Vec<usize> =
                (0..filter.len()).filter_map(|i| filter.index(i)).collect();
            assert_eq!(incremental, fresh, "{:?}", filter.query());
        }
    }
}
