//! Agent text is untrusted ([the design note]'s security model, rule 6):
//! control sequences are neutralised before anything reaches the terminal,
//! and the characters that hide or reorder text (bidirectional controls,
//! zero-width characters, tags) are revealed where the user decides on
//! something: commands, paths, titles, option names.
//!
//! [the design note]: https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/design/cornacai.md

use rich_intuituive::rich::markup::escape;

/// `text` with every control character but the line break and the tab
/// replaced by `�`: an escape sequence from an agent (or a terminal's
/// output) cannot move the cursor, retitle the window or write to the
/// clipboard. A carriage return before a line break is dropped.
pub(crate) fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\n' | '\t' => out.push(c),
            '\r' if chars.peek() == Some(&'\n') => {}
            c if c.is_control() => out.push('\u{fffd}'),
            c => out.push(c),
        }
    }
    out
}

/// Whether `c` hides or reorders text: what rs-rich-ext's shared list
/// ([`control_picture`](rich_ext::surface::control_picture)) shows as a
/// stand-in among the characters that are not controls (the bidirectional
/// controls, U+061C among them, the zero-width space, word joiner and
/// invisible operators, the deprecated format characters, the byte order
/// mark, the annotation marks, the soft hyphen), and the other characters
/// that print nothing: the Mongolian vowel separator, the tags, the
/// shorthand format controls, the musical symbol format characters and
/// the Hangul fillers.
pub(crate) fn is_hidden(c: char) -> bool {
    (!c.is_control() && rich_ext::surface::control_picture(c).is_some())
        || matches!(c,
            '\u{180e}'
            | '\u{115f}'
            | '\u{1160}'
            | '\u{3164}'
            | '\u{ffa0}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d17a}'
            | '\u{e0000}'..='\u{e007f}')
}

/// [`clean`] `text`, with each [hidden](is_hidden) character shown as its
/// code point, `<U+202E>`: what a permission prompt, a path or a command
/// shows.
pub(crate) fn reveal(text: &str) -> String {
    let cleaned = clean(text);
    if !cleaned.chars().any(is_hidden) {
        return cleaned;
    }
    let mut out = String::with_capacity(cleaned.len() + 8);
    for c in cleaned.chars() {
        if is_hidden(c) {
            out.push_str(&format!("<U+{:04X}>", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// [`reveal`] `text`, escaped for console markup: the agent's words in a
/// label.
pub(crate) fn markup(text: &str) -> String {
    escape(&reveal(text))
}

/// A diff line as a review shows it, when it holds anything hidden: every
/// [hidden](is_hidden) character and every control but the tab as its code
/// point, `<U+202E>`. `None` for a line with nothing to reveal.
pub(crate) fn reveal_line(line: &str) -> Option<String> {
    let shown = |c: char| is_hidden(c) || (c.is_control() && c != '\t');
    if !line.chars().any(shown) {
        return None;
    }
    let mut out = String::with_capacity(line.len() + 8);
    for c in line.chars() {
        if shown(c) {
            out.push_str(&format!("<U+{:04X}>", c as u32));
        } else {
            out.push(c);
        }
    }
    Some(out)
}

/// Text printed outside the app (`--sessions`, `--agents`, the first-run
/// picker, errors) on one line: rs-rich-ext's single-line sanitizer, with
/// the other hidden characters shown as `<U+…>` too.
pub(crate) fn printable(text: &str) -> String {
    let line = rich_ext::sanitize::sanitize_single_line(text);
    if !line.chars().any(is_hidden) {
        return line;
    }
    line.chars()
        .map(|c| {
            if is_hidden(c) {
                format!("<U+{:04X}>", c as u32)
            } else {
                c.to_string()
            }
        })
        .collect()
}

/// `argv` as a POSIX shell would need it typed: each word quoted when it
/// holds anything but letters, digits and `_@%+=:,./-`, and every control
/// or [hidden](is_hidden) character shown as `<U+…>`, so `["rm", "a b"]`
/// reads `rm 'a b'` and `["rm", "a", "b"]` `rm a b`. For showing, not for
/// running.
pub(crate) fn shell_line(argv: &[String]) -> String {
    argv.iter()
        .map(|word| {
            let shown: String = word
                .chars()
                .map(|c| {
                    if c.is_control() || is_hidden(c) {
                        format!("<U+{:04X}>", c as u32)
                    } else {
                        c.to_string()
                    }
                })
                .collect();
            let plain = !shown.is_empty()
                && shown
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));
            if plain {
                shown
            } else {
                format!("'{}'", shown.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_are_neutralised_and_line_breaks_kept() {
        assert_eq!(clean("a\x1b[2Jb\r\nc\td"), "a\u{fffd}[2Jb\nc\td");
        assert_eq!(clean("\u{9b}31m"), "\u{fffd}31m");
    }

    #[test]
    fn hidden_characters_are_revealed() {
        assert_eq!(reveal("rm -rf /\u{202e}gpj.txt"), "rm -rf /<U+202E>gpj.txt");
        assert_eq!(reveal("a\u{200b}b"), "a<U+200B>b");
        assert_eq!(reveal("plain"), "plain");
    }

    /// The gaps the shared list closes: a bidi control, format characters
    /// and fillers that print nothing.
    #[test]
    fn every_invisible_character_is_revealed() {
        for c in [
            '\u{061c}',
            '\u{00ad}',
            '\u{180e}',
            '\u{206a}',
            '\u{fff9}',
            '\u{1bca0}',
            '\u{1d173}',
            '\u{115f}',
            '\u{3164}',
            '\u{ffa0}',
            '\u{e0041}',
        ] {
            let shown = reveal(&format!("a{c}b"));
            assert_eq!(shown, format!("a<U+{:04X}>b", c as u32), "{c:?}");
        }
        // The joiners emoji and scripts need stay.
        assert_eq!(reveal("a\u{200d}b"), "a\u{200d}b");
    }

    #[test]
    fn a_diff_line_shows_what_it_hides() {
        assert_eq!(reveal_line("plain"), None);
        assert_eq!(
            reveal_line("x = 1;\u{202e} // ok\x1b[2K").as_deref(),
            Some("x = 1;<U+202E> // ok<U+001B>[2K")
        );
        assert_eq!(reveal_line("a\tb"), None);
    }

    /// What is printed outside the app stays on its line and drives
    /// nothing.
    #[test]
    fn printed_text_is_one_inert_line() {
        let id = "s1\x1b]52;c;aGk=\x07\nnext\u{202e}";
        let shown = printable(id);
        assert!(!shown.contains('\x1b') && !shown.contains('\n'), "{shown}");
        assert!(!shown.contains('\u{202e}'), "{shown}");
    }

    #[test]
    fn a_command_line_shows_where_each_argument_ends() {
        let argv = |w: &[&str]| w.iter().map(|w| w.to_string()).collect::<Vec<_>>();
        assert_eq!(shell_line(&argv(&["rm", "a b"])), "rm 'a b'");
        assert_eq!(shell_line(&argv(&["rm", "a", "b"])), "rm a b");
        assert_eq!(shell_line(&argv(&["echo", "it's"])), "echo 'it'\\''s'");
        assert_eq!(shell_line(&argv(&["x", "a\nb"])), "x 'a<U+000A>b'");
        assert_eq!(shell_line(&argv(&["x", ""])), "x ''");
    }

    #[test]
    fn markup_is_escaped() {
        assert_eq!(markup("[red]x[/]"), "\\[red]x\\[/]");
    }
}
