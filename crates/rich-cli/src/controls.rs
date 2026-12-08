//! Terminal-control hygiene and input limits for the commands this binary
//! adds (`view`, text `diff`, `capture`, `hex`, `unicode`, `inspect`) and for
//! its error messages. Not upstream: upstream `rich-cli` has none of these
//! commands, so this is a binary-boundary convenience composing
//! rs-rich-ext's shared sanitizer (`rich_ext::sanitize`).

// The limits below keep what these commands read, and so what they render,
// bounded: an endless input (`/dev/zero`, `yes`) ends, and rendering stays
// within a few hundred megabytes. Documented in docs/cli.md ("Limits").

/// The most `rich view` reads of a text resource; more is cut off with a
/// notice.
pub(crate) const VIEW_LIMIT: u64 = 8 * 1024 * 1024;
/// The most lines `rich view` shows, and `rich capture` keeps, before
/// cutting off with a notice.
pub(crate) const LINE_LIMIT: usize = 20_000;
/// The most bytes `rich hex` shows without `--length`, `rich view` shows of
/// binary input, and `rich unicode` reads; more is cut off with a notice.
pub(crate) const BYTES_LIMIT: u64 = 64 * 1024;
/// The most `rich inspect` parses from one document; more is an error.
pub(crate) const INSPECT_LIMIT: u64 = 64 * 1024 * 1024;
/// The most `rich capture` keeps of a command's output before it stops the
/// command.
pub(crate) const CAPTURE_LIMIT: usize = 1024 * 1024;
/// The largest theme file read (`--theme-file`, `theme_file`).
pub(crate) const THEME_FILE_LIMIT: u64 = 1024 * 1024;

/// `bytes` as a size such as `64 MiB`.
pub(crate) fn size(bytes: u64) -> String {
    const MIB: u64 = 1024 * 1024;
    if bytes >= MIB && bytes.is_multiple_of(MIB) {
        format!("{} MiB", bytes / MIB)
    } else if bytes >= 1024 && bytes.is_multiple_of(1024) {
        format!("{} KiB", bytes / 1024)
    } else {
        format!("{bytes} bytes")
    }
}

/// Text made safe to show, for every path the CLI sanitizes (fetched URL
/// content, `view`, `log`, `schema`, text `diff`, `--sanitize`, names and
/// labels): rs-rich-ext's shared sanitizer, so C0 and C1 controls show as
/// pictures or escapes, and bidirectional controls as `\u{202E}` escapes.
/// The other format characters that print nothing (zero-width space, word
/// joiner, invisible operators, byte order mark, …) show as escapes too, as
/// [`rich_ext::surface::control_picture`] classifies them; the joiners
/// (U+200C, U+200D) and variation selectors, which emoji sequences and
/// several scripts need, stay as they are. LF and TAB are kept.
pub(crate) fn visible(input: &str) -> String {
    escape_format(rich_ext::sanitize::sanitize_terminal_and_bidi_controls(
        input,
    ))
}

/// [`visible`] for one line (a label, a listing's text): LF and TAB show as
/// `␊` and `␉` too, as `rich_ext::sanitize::sanitize_single_line` shows them.
pub(crate) fn visible_line(input: &str) -> String {
    escape_format(rich_ext::sanitize::sanitize_single_line(input))
}

/// Whether `c` is a format character that prints nothing and is shown as an
/// escape: what `control_picture` replaces, apart from the controls (already
/// pictured) and the soft hyphen (a hyphenation hint, harmless).
pub(crate) fn hidden_format(c: char) -> bool {
    !c.is_control() && c != '\u{ad}' && rich_ext::surface::control_picture(c).is_some()
}

fn escape_format(text: String) -> String {
    if !text.chars().any(hidden_format) {
        return text;
    }
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if hidden_format(c) {
            out.push_str(&format!("\\u{{{:04X}}}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// Neutralise terminal controls in ANSI-styled text while keeping what the
/// ANSI decoder turns into styles; see
/// [`rich_ext::sanitize::sanitize_ansi_for_decoder`], which runtime plugins'
/// ANSI output goes through too. Bidirectional and the other hidden format
/// characters show as escapes, as [`visible`] shows them.
pub(crate) fn neutralize_for_decoder(input: &str) -> String {
    let text = rich_ext::sanitize::sanitize_ansi_for_decoder(input);
    let text = if text.chars().any(rich_ext::sanitize::is_bidi_control) {
        text.chars()
            .map(|c| {
                if rich_ext::sanitize::is_bidi_control(c) {
                    format!("\\u{{{:04X}}}", c as u32)
                } else {
                    c.to_string()
                }
            })
            .collect()
    } else {
        text
    };
    escape_format(text)
}

/// `path` for an error message, with any terminal controls in it made
/// visible. A NUL only ever marks the escaped spelling of a path that is not
/// valid Unicode (no argument or path can contain one), so it is dropped and
/// the path shows as its `\xNN` spelling.
pub(crate) fn shown(text: &str) -> String {
    visible(&text.replace('\0', ""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn styles_survive_and_other_controls_do_not() {
        assert_eq!(
            neutralize_for_decoder("\u{1b}[31mred\u{1b}[0m"),
            "\u{1b}[31mred\u{1b}[0m"
        );
        assert_eq!(neutralize_for_decoder("a\u{1b}]0;T\u{7}b"), "ab");
        assert_eq!(
            neutralize_for_decoder("a\u{1b}]8;;http://x\u{1b}\\l\u{1b}]8;;\u{1b}\\"),
            "al"
        );
        assert_eq!(neutralize_for_decoder("a\u{9b}2J"), "a\\u{009B}2J");
        assert_eq!(neutralize_for_decoder("a\u{1b}7b\u{7}"), "a␛7b␇");
        assert_eq!(neutralize_for_decoder("x\u{1b}[é"), "x␛[é");
        assert_eq!(
            neutralize_for_decoder("x\u{1b}]0;no end\ny"),
            "x0;no end\ny"
        );
        assert_eq!(neutralize_for_decoder("a\r\n\tb"), "a\r\n\tb");
        assert_eq!(neutralize_for_decoder("a\u{202e}b"), "a\\u{202E}b");
    }

    #[test]
    fn bidi_and_hidden_format_characters_are_shown() {
        // A fetched page or a log line carrying U+202E cannot reorder what
        // the reader sees.
        assert_eq!(visible("ab\u{202e}cd"), "ab\\u{202E}cd");
        assert_eq!(visible("a\u{2066}b\u{2069}"), "a\\u{2066}b\\u{2069}");
        assert_eq!(
            visible("a\u{200b}b\u{feff}c\u{2060}"),
            "a\\u{200B}b\\u{FEFF}c\\u{2060}"
        );
        assert_eq!(visible("a\u{1b}[2J\tb\n"), "a␛[2J\tb\n");
        assert_eq!(visible_line("a\tb\nc\u{202e}"), "a␉b␊c\\u{202E}");
        assert_eq!(shown("x\u{202e}y\u{7}"), "x\\u{202E}y␇");
    }

    #[test]
    fn joiners_and_variation_selectors_stay() {
        // Emoji sequences and Indic or Persian text need them.
        for text in [
            "👩\u{200d}💻",
            "👨\u{200d}👩\u{200d}👧",
            "❤\u{fe0f}",
            "क्\u{200d}ष",
            "می\u{200c}خواهم",
            "a\u{ad}b",
        ] {
            assert_eq!(visible(text), text);
            assert_eq!(visible_line(text), text);
        }
    }

    #[test]
    fn sizes_read_naturally() {
        assert_eq!(size(64 * 1024 * 1024), "64 MiB");
        assert_eq!(size(8192), "8 KiB");
        assert_eq!(size(10), "10 bytes");
    }
}
