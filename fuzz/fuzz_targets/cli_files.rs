//! The `rich` binary's files (#963 items 5, 7 and 8): `config.toml` through
//! the config reader, every profile selected in turn; `marketplace.state.json`
//! read and written back as a `rich plugin` command rewrites it, which must
//! read again to the same text; and text as every sanitized path shows it,
//! which must carry no control, bidirectional or invisible format character;
//! and a command line (one argument a line) through the shared tokenizer
//! (#964 item 10), which must be idempotent and leave everything after `--`
//! as it was (at its end), and a JSON string as the report envelope writes it, which must
//! read back to itself with no DEL or C1 byte. Through rs-rich-cli's
//! `__private` module.
#![no_main]

use libfuzzer_sys::fuzz_target;
use rich_cli::__private::testing::{
    parse_config, report_json, state_round_trip, tokenize, visible,
};
use rich_fuzz::{MAX_PARSE_INPUT, take_byte, text};

fuzz_target!(|data: &[u8]| {
    let (which, data) = take_byte(data);
    match which % 5 {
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
        3 => {
            let args: Vec<String> = text(data, MAX_PARSE_INPUT)
                .split('\n')
                .take(64)
                .map(str::to_string)
                .collect();
            if let Ok(once) = tokenize(args.clone()) {
                assert_eq!(tokenize(once.clone()).as_ref(), Ok(&once));
                let tail = |words: &[String]| -> Vec<String> {
                    words
                        .iter()
                        .skip_while(|word| *word != "--")
                        .cloned()
                        .collect()
                };
                // A value spelled `--opt=--` adds a `--` earlier; what
                // followed the first one is still the end, as it was. A
                // `--` after a word that starts with `-` may be that
                // option's value (`--head --`), which ends nothing: the
                // parsers take the next word as the value whatever it
                // is, so what follows is still read as options.
                let ends = args
                    .iter()
                    .position(|word| word == "--")
                    .is_some_and(|at| at == 0 || !args[at - 1].starts_with('-'));
                if ends {
                    assert!(tail(&once).ends_with(&tail(&args)));
                }
            }
        }
        4 => {
            let text = text(data, MAX_PARSE_INPUT);
            let written = report_json(&serde_json::Value::String(text.clone()));
            assert!(
                !written
                    .chars()
                    .any(|c| c == '\u{7f}' || ('\u{80}'..='\u{9f}').contains(&c)),
                "{written:?}"
            );
            let back: serde_json::Value = serde_json::from_str(&written).unwrap();
            assert_eq!(back, serde_json::Value::String(text));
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
