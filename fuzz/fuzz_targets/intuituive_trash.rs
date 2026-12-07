//! intuiTUIve's `.trashinfo` reader (`files::trash`).
#![no_main]

use libfuzzer_sys::fuzz_target;
use rich_fuzz::{MAX_PARSE_INPUT, text};

fuzz_target!(|data: &[u8]| {
    let _ = intuituive::__private::trash_info(&text(data, MAX_PARSE_INPUT));
});
