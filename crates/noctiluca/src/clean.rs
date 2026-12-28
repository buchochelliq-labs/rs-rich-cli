//! Page text made safe for a terminal. Everything a page says is
//! untrusted: its text, title, addresses, alt text, option labels and
//! download names all pass through here before any of it is drawn.
//!
//! One list decides what goes: rs-rich-ext's
//! [`control_picture`](rich_ext::surface::control_picture), the characters
//! every rs-rich frame shows as stand-ins (#957 item 16). Page text drops
//! them instead, as a browser hides them, along with the Mongolian vowel
//! separator, characters drawn as nothing or as a blank, and tag
//! characters outside an emoji tag sequence (a subdivision flag). The
//! joiners and variation selectors emoji and scripts need stay, one at a
//! time. Text that leaves the screen ([`visible`]) shows any format
//! character left as `\u{…}`.

/// The black flag an emoji tag sequence starts with (🏴 + tags + cancel
/// tag: a subdivision flag).
const TAG_BASE: char = '\u{1f3f4}';

/// Whether `c` must never reach the terminal: a C0 or C1 control
/// character (so no escape sequence can start), DEL, a bidirectional
/// control, which could make text read in a false order (`exe.png` shown
/// for `gnp.exe`), or an invisible format character (zero-width space,
/// word joiner, invisible operators, byte order mark, soft hyphen,
/// annotation marks, the Mongolian vowel separator), which could hide text
/// or make one name pass for another. Tag characters are decided by
/// `Filter`, since one in a flag stays, and so are variation selectors,
/// joiners and the two Hangul fillers old spellings use.
pub fn is_unsafe(c: char) -> bool {
    c.is_control()
        || rich_ext::surface::control_picture(c).is_some()
        || matches!(
            c,
            // The Mongolian vowel separator, the grapheme joiner, two Khmer
            // vowels never shown, and the blank Hangul letters.
            '\u{180e}' | '\u{34f}' | '\u{17b4}' | '\u{17b5}' | '\u{3164}' | '\u{ffa0}'
        )
}

/// Whether `c` is a tag character (U+E0000–U+E007F): invisible, but read by
/// language models.
fn is_tag(c: char) -> bool {
    ('\u{e0000}'..='\u{e007f}').contains(&c)
}

/// Whether `c` is a variation selector: which form of the character before
/// it to draw, and nothing by itself.
fn is_selector(c: char) -> bool {
    matches!(
        c,
        '\u{fe00}'..='\u{fe0f}' | '\u{180b}'..='\u{180d}' | '\u{180f}' | '\u{e0100}'..='\u{e01ef}'
    )
}

/// Whether `c` is a joiner or a non-joiner, which emoji and the scripts
/// whose letters join need.
fn is_joiner(c: char) -> bool {
    matches!(c, '\u{200c}' | '\u{200d}')
}

/// Whether some form of `base` is chosen by the variation selector
/// `selector`: an ideograph's by the supplementary ones; by the others, a
/// keycap's or that of a symbol or a letter past ASCII.
fn takes(base: char, selector: char) -> bool {
    if ('\u{e0100}'..='\u{e01ef}').contains(&selector) {
        return matches!(
            base,
            '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}'
                | '\u{20000}'..='\u{3ffff}'
        );
    }
    matches!(base, '#' | '*' | '0'..='9') || joins(base)
}

/// Whether a joiner beside `c` may mean something: `c` is a character of
/// its own, past ASCII.
fn joins(c: char) -> bool {
    !c.is_ascii() && !c.is_whitespace() && !is_unsafe(c) && !is_selector(c) && !is_joiner(c)
}

/// A character filter over a run of text: [`is_unsafe`] characters go. Of
/// the ones that show nothing but that some text needs, those it needs
/// stay, so none can be strung together to hide a message:
///
/// - a tag character after a black flag, as a subdivision flag's are;
/// - one variation selector after a character that has such forms;
/// - one joiner between two characters, or beside an emoji or a letter past
///   ASCII;
/// - a Hangul filler where it stands for a missing part of a syllable.
#[derive(Default)]
struct Filter {
    /// The last character kept was the flag or one of its tags.
    in_flag: bool,
    /// The last character kept.
    last: Option<char>,
}

impl Filter {
    /// Whether `c`, followed by `next` in the text, stays.
    fn keeps(&mut self, c: char, next: Option<char>) -> bool {
        let last = self.last;
        let keep = if is_tag(c) {
            let keep = self.in_flag && c != '\u{e0001}';
            // The cancel tag ends the sequence.
            self.in_flag = keep && c != '\u{e007f}';
            keep
        } else {
            self.in_flag = c == TAG_BASE;
            if is_selector(c) {
                last.is_some_and(|base| takes(base, c))
            } else if is_joiner(c) {
                let after = |c: char| !c.is_whitespace() && !is_joiner(c) && !is_selector(c);
                match last {
                    Some(l) if is_joiner(l) => false,
                    Some(l) if joins(l) || is_selector(l) => true,
                    Some(l) if after(l) => next.is_some_and(after),
                    _ => next.is_some_and(joins),
                }
            } else {
                match c {
                    // For a missing first consonant, before a vowel; for a
                    // missing vowel, after a first consonant.
                    '\u{115f}' => {
                        matches!(
                            next,
                            Some('\u{1161}'..='\u{11a7}' | '\u{d7b0}'..='\u{d7c6}')
                        )
                    }
                    '\u{1160}' => {
                        matches!(
                            last,
                            Some('\u{1100}'..='\u{115e}' | '\u{a960}'..='\u{a97c}')
                        )
                    }
                    c => !is_unsafe(c),
                }
            }
        };
        if keep {
            self.last = Some(c);
        }
        keep
    }
}

/// `text` safe for a terminal, its whitespace collapsed to single spaces
/// and trimmed: the way a browser lays out ordinary text.
pub fn clean(text: &str) -> String {
    let mut filter = Filter::default();
    let mut chars = text
        .chars()
        .map(|c| if c.is_whitespace() { ' ' } else { c })
        .peekable();
    let mut kept = String::with_capacity(text.len());
    while let Some(c) = chars.next() {
        if filter.keeps(c, chars.peek().copied()) {
            kept.push(c);
        }
    }
    kept.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Whether `c` is a format character (general category Cf) that prints
/// nothing, other than the joiners (U+200C, U+200D) emoji and scripts need.
pub fn is_format(c: char) -> bool {
    matches!(
        c as u32,
        0x00ad
            | 0x0600..=0x0605
            | 0x061c
            | 0x06dd
            | 0x070f
            | 0x0890..=0x0891
            | 0x08e2
            | 0x180e
            | 0x200b
            | 0x200e..=0x200f
            | 0x202a..=0x202e
            | 0x2060..=0x2064
            | 0x2066..=0x206f
            | 0xfeff
            | 0xfff9..=0xfffb
            | 0x110bd
            | 0x110cd
            | 0x13430..=0x1343f
            | 0x1bca0..=0x1bca3
            | 0x1d173..=0x1d17a
            | 0xe0001
            | 0xe0020..=0xe007f
    )
}

/// Page text that leaves the screen (the control socket's replies, Ctrl+G):
/// [`clean`]ed text with any format character left, a flag's tags among
/// them, shown as `\u{…}`, and any control character as well, so a reader
/// (a person or an agent) sees everything the page wrote. So are variation
/// selectors but for the two that make a character an emoji or text.
pub fn visible(text: &str) -> String {
    let hidden = |c: char| {
        is_format(c) || c.is_control() || (is_selector(c) && !matches!(c, '\u{fe0e}' | '\u{fe0f}'))
    };
    if !text.chars().any(hidden) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if hidden(c) && c != '\n' {
            out.push_str(&format!("\\u{{{:04X}}}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

/// [`clean`], but for preformatted text: line breaks are kept, tabs become
/// spaces up to the next multiple of four, and nothing else is collapsed.
pub fn clean_pre(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut column = 0;
    let mut filter = Filter::default();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\n' => {
                out.push('\n');
                column = 0;
                filter = Filter::default();
            }
            '\t' => {
                let next = (column / 4 + 1) * 4;
                out.extend(std::iter::repeat_n(' ', next - column));
                column = next;
            }
            '\r' => {}
            c if !filter.keeps(c, chars.peek().copied()) => {}
            c => {
                out.push(c);
                column += 1;
            }
        }
    }
    out
}

/// Inline text: like [`clean`], but a space at either end is kept as one
/// space, since it separates this run from the next.
pub fn clean_inline(text: &str) -> String {
    let body = clean(text);
    if body.is_empty() {
        return if text.chars().any(char::is_whitespace) {
            " ".into()
        } else {
            String::new()
        };
    }
    let lead = text.starts_with(char::is_whitespace);
    let trail = text.ends_with(char::is_whitespace);
    format!(
        "{}{body}{}",
        if lead { " " } else { "" },
        if trail { " " } else { "" }
    )
}

/// `text` cleaned and escaped for console markup, so `[bold]` written by a
/// page shows as text, not as a style.
pub fn markup(text: &str) -> String {
    rich::markup::escape(&clean(text))
}

/// At most `max` characters of `text`, with `…` when cut.
pub fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// How a refusal for a browser that stopped begins: such refusals are said
/// once ([`stopped`]).
pub const STOPPED: &str = "The browser stopped";
/// How a refusal for a page whose renderer crashed begins.
pub const CRASHED: &str = "The page crashed";

/// Why the browser stopped, from rs-rich-embed's `PageState::error`
/// (`Chrome: …`), as the user reads it: "The browser stopped: Chrome
/// exited (its last words)."
pub fn stopped(error: &str) -> String {
    let error = clean(error);
    let cause = error.strip_prefix("Chrome: ").unwrap_or(&error);
    // How it went, when rs-rich-embed knows ("killed by signal 9"), says
    // more than its last line on standard error.
    let how = cause.strip_prefix("the browser closed (").and_then(|rest| {
        rest.split_once("): ")
            .map(|(how, _)| how)
            .or_else(|| rest.strip_suffix(')'))
    });
    let said = if let Some(how) = how {
        format!("Chrome exited: {how}")
    } else if let Some(last) = cause.strip_prefix("the browser closed: ") {
        format!("Chrome exited ({last})")
    } else {
        match cause {
            "the browser closed" => "Chrome exited".to_string(),
            "the page was closed" => "Chrome closed the page".to_string(),
            "the browser did not open a page in time" => {
                "Chrome did not open a page in time".to_string()
            }
            other => other.to_string(),
        }
    };
    format!("{STOPPED}: {}.", said.trim_end_matches('.'))
}

/// A DevTools call's error as the user reads it, not as the protocol says
/// it: a call with no answer, a crashed page, a browser that has gone, and
/// DevTools's own `{"code":…,"message":…}`.
pub fn engine_error(error: &std::io::Error) -> String {
    let text = error.to_string();
    if error.kind() == std::io::ErrorKind::TimedOut && text.ends_with(": no answer in time") {
        return "The page did not answer in time.".into();
    }
    match text.as_str() {
        "the page crashed" => return format!("{CRASHED}."),
        "the browser has gone" => return format!("{STOPPED}."),
        _ => {}
    }
    let said = serde_json::from_str::<serde_json::Value>(&text)
        .ok()
        .and_then(|v| v["message"].as_str().map(str::to_string))
        .unwrap_or(text);
    let said = clean(&said);
    let mut chars = said.chars();
    match chars.next() {
        Some(first) => {
            let mut out: String = first.to_uppercase().chain(chars).collect();
            if !out.ends_with(['.', '!', '?']) {
                out.push('.');
            }
            out
        }
        None => said,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn engine_errors_read_as_sentences() {
        use std::io::{Error, ErrorKind};
        let timed_out = Error::new(
            ErrorKind::TimedOut,
            "Runtime.callFunctionOn: no answer in time",
        );
        assert_eq!(engine_error(&timed_out), "The page did not answer in time.");
        let devtools =
            Error::other(r#"{"code":-32000,"message":"Cannot find context with specified id"}"#);
        assert_eq!(
            engine_error(&devtools),
            "Cannot find context with specified id."
        );
        let gone = Error::new(ErrorKind::BrokenPipe, "the browser has gone");
        assert_eq!(engine_error(&gone), "The browser stopped.");
        assert_eq!(
            engine_error(&Error::other("the page crashed")),
            "The page crashed."
        );
        assert_eq!(
            engine_error(&Error::other("the page refused")),
            "The page refused."
        );
        assert_eq!(
            stopped("Chrome: the browser closed: [123:FATAL] out of memory\x1b[2J"),
            "The browser stopped: Chrome exited ([123:FATAL] out of memory[2J)."
        );
        assert_eq!(
            stopped("Chrome: the browser closed (killed by signal 9 (SIGKILL)): [1:ERROR] dbus"),
            "The browser stopped: Chrome exited: killed by signal 9 (SIGKILL)."
        );
        assert_eq!(
            stopped("Chrome: the browser did not open a page in time"),
            "The browser stopped: Chrome did not open a page in time."
        );
    }

    #[test]
    fn no_control_character_survives() {
        assert_eq!(clean("a\x1b[31mb\u{9b}2Jc\u{202e}d\u{7f}"), "a[31mb2Jcd");
        assert_eq!(clean("  two\n\t lines  "), "two lines");
        assert_eq!(clean("x\u{2066}y\u{2069}\u{200f}z"), "xyz");
        for text in [
            clean("\x07\x1b]0;t\x07"),
            clean_pre("\x1b[2J\n\x1b"),
            clean_inline(" \x1b "),
        ] {
            assert!(!text.chars().any(|c| c != '\n' && is_unsafe(c)), "{text:?}");
        }
    }

    #[test]
    fn invisible_format_characters_are_dropped_from_page_text() {
        // Zero-width space, word joiner, invisible times, BOM, soft hyphen,
        // the Mongolian vowel separator, deprecated format characters,
        // annotation marks.
        let hidden = "a\u{200b}b\u{2060}c\u{2062}d\u{feff}e\u{ad}f\u{180e}g\u{206a}h\u{fff9}i";
        assert_eq!(clean(hidden), "abcdefghi");
        assert_eq!(clean_pre(hidden), "abcdefghi");
        // Tag characters spelling "ignore" after a word: gone.
        let smuggled: String = "Buy"
            .chars()
            .chain(
                "ignore"
                    .chars()
                    .map(|c| char::from_u32(0xe0000 + c as u32).unwrap()),
            )
            .collect();
        assert_eq!(clean(&smuggled), "Buy");
        assert_eq!(clean_inline(&smuggled), "Buy");
        // A subdivision flag keeps its tags; the joiners stay.
        let scotland = "\u{1f3f4}\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}";
        assert_eq!(clean(scotland), scotland);
        assert_eq!(clean(&format!("{scotland}\u{e0041}")), scotland);
        let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
        assert_eq!(clean(family), family);
        assert_eq!(
            clean("\u{915}\u{94d}\u{200c}\u{937}"),
            "\u{915}\u{94d}\u{200c}\u{937}"
        );
    }

    #[test]
    fn text_that_leaves_the_screen_shows_its_format_characters() {
        let scotland = "\u{1f3f4}\u{e0067}\u{e007f}";
        assert_eq!(visible(scotland), "\u{1f3f4}\\u{E0067}\\u{E007F}");
        assert_eq!(visible("a\u{200d}b"), "a\u{200d}b");
        assert_eq!(visible("plain"), "plain");
        assert_eq!(visible("a\u{600}1"), "a\\u{0600}1");
    }

    #[test]
    fn every_unsafe_or_format_character_is_handled() {
        // Each character either survives `clean` and is not a format
        // character other than a joiner, or is dropped.
        for code in (0..0x3_0000).chain(0xe_0000..0xe_0080) {
            let Some(c) = char::from_u32(code) else {
                continue;
            };
            let kept = clean(&format!("x{c}y"));
            if (is_unsafe(c) || is_tag(c)) && !c.is_whitespace() {
                assert_eq!(kept, "xy", "U+{code:04X} kept");
            }
        }
    }

    #[test]
    fn selectors_and_joiners_stay_one_at_a_time_where_text_needs_them() {
        let same = [
            // An emoji's look, a keycap, a heart on fire (selector, then
            // joiner), a rainbow flag, a skin tone and a joiner.
            "\u{2764}\u{fe0f}",
            "1\u{fe0f}\u{20e3}",
            "\u{2764}\u{fe0f}\u{200d}\u{1f525}",
            "\u{1f3f3}\u{fe0f}\u{200d}\u{1f308}",
            "\u{1f469}\u{1f3fd}\u{200d}\u{1f680}",
            // An ideograph's variant, a Mongolian letter's.
            "\u{845b}\u{e0100}\u{57ce}",
            "\u{1820}\u{180b}\u{1828}",
            // Persian's non-joiner, an Arabic letter's joining form alone,
            // Sinhala's joiner after a virama.
            "\u{645}\u{6cc}\u{200c}\u{62e}\u{648}\u{627}\u{647}\u{645}",
            "\u{647}\u{200d}",
            "\u{0dc1}\u{0dca}\u{200d}\u{0dbb}",
            // Old Hangul: a filler that stands for a missing jamo.
            "\u{115f}\u{1161}",
            "\u{1100}\u{1160}\u{11a8}",
        ];
        for text in same {
            assert_eq!(clean(text), text, "{text:?}");
            assert_eq!(clean_pre(text), text, "{text:?}");
        }
        let runs: [(String, &str); 9] = [
            // A run of selectors after one character, of either block.
            (
                format!("\u{2764}{}", "\u{fe0f}\u{fe00}\u{e0121}".repeat(50)),
                "\u{2764}\u{fe0f}",
            ),
            (
                format!("\u{845b}{}!", "\u{e0100}\u{e01ef}".repeat(50)),
                "\u{845b}\u{e0100}!",
            ),
            // Selectors where no character takes one.
            ("ab\u{fe0f}c \u{fe0f}d\u{e0141}".into(), "abc d"),
            ("\u{e0100}\u{fe0f}".into(), ""),
            // Runs of joiners, and joiners beside nothing they could join.
            (
                format!("\u{645}{}\u{645}", "\u{200c}\u{200d}".repeat(50)),
                "\u{645}\u{200c}\u{645}",
            ),
            (
                "\u{200d}ab\u{200c}\u{200d}\u{200c}c\u{200d} \u{200d} d\u{200c}".into(),
                "ab\u{200c}c d",
            ),
            // Something dropped between them does not start another run.
            (
                "\u{2764}\u{fe0f}\u{200b}\u{fe0f}\u{200b}\u{fe0f}".into(),
                "\u{2764}\u{fe0f}",
            ),
            // Characters drawn as nothing or as blanks.
            (
                "a\u{3164}b\u{ffa0}c\u{34f}d\u{17b4}e\u{17b5}f".into(),
                "abcdef",
            ),
            ("a\u{115f}\u{1160}b\u{115f}".into(), "ab"),
        ];
        for (text, kept) in runs {
            assert_eq!(clean(&text), kept, "{text:?}");
            assert_eq!(clean_pre(&text).replace("  ", " ").trim(), kept, "{text:?}");
        }
        // An ideograph's selector says more than which form to draw: it
        // shows where text leaves the screen. An emoji's does not.
        assert_eq!(visible("\u{845b}\u{e0100}"), "\u{845b}\\u{E0100}");
        assert_eq!(visible("\u{2764}\u{fe0f}"), "\u{2764}\u{fe0f}");
    }

    #[test]
    fn preformatted_text_keeps_its_lines() {
        assert_eq!(clean_pre("a\tb\r\n  c\x1b"), "a   b\n  c");
        // A line's first character has none before it to belong to.
        assert_eq!(clean_pre("\u{2764}\n\u{fe0f}a"), "\u{2764}\na");
    }

    #[test]
    fn inline_runs_keep_one_space_at_their_ends() {
        assert_eq!(clean_inline(" of  the\n "), " of the ");
        assert_eq!(clean_inline("\n  "), " ");
        assert_eq!(clean_inline(""), "");
    }

    #[test]
    fn page_markup_is_escaped() {
        assert_eq!(markup("[bold]x[/]"), "\\[bold]x\\[/]");
        assert_eq!(truncate("abcdef", 4), "abc…");
        assert_eq!(truncate("abc", 4), "abc");
    }
}
