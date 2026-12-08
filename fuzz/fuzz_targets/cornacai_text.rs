//! What an agent sends Cornacai, made safe to show (#962 items 19, 20, 29
//! and 31): its text cleaned and revealed, a diff line revealed, a printed
//! line, a command's PTY output read as plain text, and its Markdown's
//! links rewritten. None panics (no byte index off a character), and each
//! keeps its promise: no control character is left where it would reach
//! the terminal, and nothing hidden is left where the user decides.
#![no_main]

use cornacai::__private::testing::{
    clean, printable, reveal, reveal_line, safe_links, terminal_text,
};
use libfuzzer_sys::fuzz_target;
use rich_fuzz::{MAX_PARSE_INPUT, take_byte, text};

/// Characters a revealed text never holds: controls but the line break
/// and the tab, bidirectional controls, zero-width and other invisible
/// format characters.
fn hidden(c: char) -> bool {
    (c.is_control() && c != '\n' && c != '\t')
        || matches!(c, '\u{61c}' | '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

fuzz_target!(|data: &[u8]| {
    let (which, rest) = take_byte(data);
    let input = text(rest, MAX_PARSE_INPUT);
    match which % 4 {
        0 => {
            let cleaned = clean(&input);
            assert!(
                !cleaned
                    .chars()
                    .any(|c| c.is_control() && c != '\n' && c != '\t')
            );
            assert!(!reveal(&input).chars().any(hidden));
        }
        1 => {
            for line in input.lines() {
                if let Some(shown) = reveal_line(line) {
                    assert!(!shown.chars().any(|c| hidden(c) || c == '\n'));
                }
            }
            let line = printable(&input);
            assert!(!line.chars().any(|c| hidden(c) || c == '\n'));
        }
        2 => {
            let limit = usize::from(which) * 64 + 1;
            let shown = terminal_text(rest, limit);
            assert!(shown.len() <= limit + 4);
            assert!(!shown.contains('\u{1b}'));
        }
        _ => {
            let _ = safe_links(&input);
        }
    }
});
