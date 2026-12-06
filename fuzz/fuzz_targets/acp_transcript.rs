//! rs-rich-acp's transcript parser (`replay::Transcript::parse`), then a
//! variable replaced in what parses, and the error shown.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rich_acp::replay::Transcript;
use rich_fuzz::{MAX_PARSE_INPUT, text};

fuzz_target!(|data: &[u8]| {
    match Transcript::parse(&text(data, MAX_PARSE_INPUT)) {
        Ok(transcript) => {
            let replaced = transcript.var("$WORKSPACE", "/w");
            let _ = replaced.len();
        }
        Err(error) => {
            let _ = error.to_string();
        }
    }
});
