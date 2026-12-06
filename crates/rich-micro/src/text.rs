//! What text from a package may hold, and how text from packages and file
//! names is shown (#955 item 16).
//!
//! Text fields (alt text, fallbacks, `version`, `license`, `author`,
//! `description`) and package paths refuse control characters (Unicode Cc)
//! and format characters (Unicode Cf: the bidirectional controls, zero-width
//! spaces and the like), which print nothing and can make one line display
//! as another. Emoji keep the format characters they are made of: the
//! zero-width joiner and the tag characters of subdivision flags.
//!
//! [`shown`] is how errors and load records display such text: every
//! control and format character made visible, the typed value kept as it
//! was.

/// Whether `c` is a format character (Unicode general category Cf, as of
/// Unicode 16).
pub(crate) fn is_format(c: char) -> bool {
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
            | 0x200b..=0x200f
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

/// The format characters emoji are made of: the zero-width joiner
/// (U+200D) and the tag characters (U+E0020–U+E007F) of subdivision flags.
fn emoji_format(c: char) -> bool {
    matches!(c as u32, 0x200d | 0xe0020..=0xe007f)
}

/// The first character of `value` that plain text may not hold: a control
/// character, or a format character other than those emoji are made of.
pub(crate) fn forbidden(value: &str) -> Option<char> {
    value
        .chars()
        .find(|&c| c.is_control() || (is_format(c) && !emoji_format(c)))
}

/// `text` with every control and format character made visible, as
/// `\u{202E}` (C0 controls and DEL as their control pictures, `␛` for
/// ESC): for messages and records, which quote file names and package
/// text.
pub(crate) fn shown(text: &str) -> String {
    let text = rich_ext::sanitize::sanitize_single_line(text);
    if !text.chars().any(|c| is_format(c) && !emoji_format(c)) {
        return text;
    }
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if is_format(c) && !emoji_format(c) {
            out.push_str(&format!("\\u{{{:04X}}}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn format_characters_are_refused_but_emoji_keep_theirs() {
        for bad in [
            "a\u{202e}b",
            "\u{2066}x",
            "x\u{200b}",
            "\u{feff}",
            "a\u{61c}",
            "a\u{200f}",
            "a\u{e0001}",
            "a\u{7}",
            "a\u{9b}",
        ] {
            assert!(forbidden(bad).is_some(), "{bad:?}");
        }
        // Family (ZWJ sequence), a variation selector, the flag of Scotland
        // (tag characters), a keycap.
        for good in [
            "👨\u{200d}👩\u{200d}👧",
            "❤\u{fe0f}",
            "🏴\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}",
            "1\u{fe0f}\u{20e3}",
            "café",
        ] {
            assert_eq!(forbidden(good), None, "{good:?}");
        }
    }

    #[test]
    fn shown_makes_controls_and_format_characters_visible() {
        assert_eq!(shown("a\u{202e}b"), "a\\u{202E}b");
        assert_eq!(shown("x\u{200b}y"), "x\\u{200B}y");
        assert_eq!(shown("t\u{1b}]0;x\u{7}"), "t␛]0;x␇");
        assert_eq!(shown("two\nlines"), "two␊lines");
        assert_eq!(shown("👨\u{200d}👩"), "👨\u{200d}👩");
    }
}
