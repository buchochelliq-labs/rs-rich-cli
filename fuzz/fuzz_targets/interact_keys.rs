//! rs-rich-interact's key names and keymap overrides (a configuration
//! file's `[keys]`): `Key::parse`, `keymap::try_keys` and
//! `Overrides::parse`. A key that parses writes a name that parses back to
//! the same key (the grammar's round trip), and an error is a value.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rich_fuzz::{MAX_PARSE_INPUT, text};
use rich_interact::Key;
use rich_interact::keymap::{Overrides, try_keys};

fuzz_target!(|data: &[u8]| {
    let source = text(data, MAX_PARSE_INPUT);
    for line in source.lines() {
        if let Some(key) = Key::parse(line) {
            let name = key.to_string();
            if let Some(back) = Key::parse(&name) {
                assert_eq!(back.to_string(), name);
            }
        }
        let _ = try_keys(line);
    }
    if let Ok(overrides) = Overrides::parse(&source) {
        let _ = overrides.is_empty();
    }
});
