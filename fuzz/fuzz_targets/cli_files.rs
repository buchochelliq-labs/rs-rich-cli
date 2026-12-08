//! The `rich` binary's files (#963 items 5, 7 and 8): `config.toml` through
//! the config reader, every profile selected in turn; `marketplace.state.json`
//! read and written back as a `rich plugin` command rewrites it, which must
//! read again to the same text; and text as every sanitized path shows it,
//! which must carry no control, bidirectional or invisible format character.
//! Through rs-rich-cli's `__private` module.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rich_cli::__private::testing::{parse_config, state_round_trip, visible};
use rich_fuzz::{MAX_PARSE_INPUT, take_byte, text};

fuzz_target!(|data: &[u8]| {
    let (which, data) = take_byte(data);
    match which % 3 {
        0 => match parse_config(&text(data, MAX_PARSE_INPUT)) {
            Ok(warnings) => drop(warnings.join("\n")),
            Err(error) => drop(error),
        },
        1 => {
            let data = &data[..data.len().min(MAX_PARSE_INPUT)];
            if let Some(written) = state_round_trip(data) {
                assert_eq!(
                    state_round_trip(written.as_bytes()).as_deref(),
                    Some(written.as_str())
                );
            }
        }
        _ => {
            let shown = visible(&text(data, MAX_PARSE_INPUT));
            assert!(
                !shown
                    .chars()
                    .any(|c| (c.is_control() && c != '\n' && c != '\t')
                        || rich_ext::sanitize::is_bidi_control(c)
                        || matches!(c, '\u{200b}' | '\u{2060}'..='\u{2064}' | '\u{feff}')),
                "{shown:?}"
            );
        }
    }
});
