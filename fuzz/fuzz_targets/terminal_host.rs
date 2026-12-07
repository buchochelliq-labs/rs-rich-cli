//! Noctiluca's terminal host client (`host`, #820; rs-rich-interact's
//! until its 0.1.0 review): a terminal's
//! one-line JSON reply to a request, as `SocketHost` reads it, and the
//! panes in a `listPanes` reply.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rich_fuzz::{MAX_PARSE_INPUT, text};

fuzz_target!(|data: &[u8]| {
    let line = text(data, MAX_PARSE_INPUT);
    if let Ok(result) = noctiluca::__private::host::parse_reply(&line) {
        let _ = noctiluca::__private::host::panes_of(&result);
    }
});
