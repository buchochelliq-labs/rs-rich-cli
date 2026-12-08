//! Cornacai's files (#962 items 14, 16 and 31): `config.toml` through the
//! configuration reader (its error and warnings formatted), and each line
//! of `sessions.jsonl` read and written back as a rewrite would, which must
//! read again to the same line. Through its `__private` module.
#![no_main]

use cornacai::__private::testing::{parse_config, session_line};
use libfuzzer_sys::fuzz_target;
use rich_fuzz::{MAX_PARSE_INPUT, take_byte, text};

fuzz_target!(|data: &[u8]| {
    let (which, data) = take_byte(data);
    let input = text(data, MAX_PARSE_INPUT);
    if which & 1 == 0 {
        match parse_config(&input) {
            Ok(warnings) => drop(warnings.join("\n")),
            Err(error) => drop(error),
        }
    } else {
        for line in input.lines() {
            if let Some(written) = session_line(line) {
                assert_eq!(session_line(&written).as_deref(), Some(written.as_str()));
            }
        }
    }
});
