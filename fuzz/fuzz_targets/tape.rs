//! rs-rich-record's tape parser (`rich record`'s script format), then each
//! `Mask` applied to, and each `Wait` pattern matched against, the input's
//! own text: a pattern past the backtracking limit is an error, never a
//! panic.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rich_fuzz::{MAX_PARSE_INPUT, text};
use rich_record::tape::Step;

fuzz_target!(|data: &[u8]| {
    let source = text(data, MAX_PARSE_INPUT);
    let Ok(tape) = rich_record::tape::parse(&source) else {
        return;
    };
    for mask in &tape.masks {
        let _ = mask.apply(&source);
    }
    for (_, step) in &tape.steps {
        if let Step::Wait { pattern, .. } = step {
            let _ = pattern.is_match(&source);
        }
    }
});
