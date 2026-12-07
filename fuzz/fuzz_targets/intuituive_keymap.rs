//! intuiTUIve's keymap files (`App::keymap_file`'s reader).
#![no_main]

use libfuzzer_sys::fuzz_target;
use rich_fuzz::{MAX_PARSE_INPUT, text};

fuzz_target!(|data: &[u8]| {
    let _ = intuituive::__private::keymap_file(&text(data, MAX_PARSE_INPUT));
});
