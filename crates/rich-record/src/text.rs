//! How text the recorder does not trust is shown: a committed text grid,
//! the screen a program left, a file name it wrote.
//!
//! [`visible`] makes every control character (Unicode Cc) and format
//! character (Cf: the bidirectional controls, zero-width spaces and the
//! like) visible, keeping line feeds and tabs, so the text cannot drive the
//! terminal it is printed to or display as other text. Emoji keep the
//! format characters they are made of: the zero-width joiner and the tag
//! characters of subdivision flags. Typed values keep the raw text.

/// Whether `c` is a format character (Unicode general category Cf, as of
/// Unicode 16).
fn is_format(c: char) -> bool {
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

/// The format characters emoji are made of: the zero-width joiner and the
/// tag characters of subdivision flags.
fn emoji_format(c: char) -> bool {
    matches!(c as u32, 0x200d | 0xe0020..=0xe007f)
}

/// `text` with its control and format characters made visible: C0
/// controls, ESC and DEL as their control pictures (`␛`), C1 controls and
/// format characters as `\u{202E}`. Line feeds and tabs are kept.
pub(crate) fn visible(text: &str) -> String {
    let text = rich_ext::sanitize::sanitize_terminal_controls(text);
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
    fn controls_and_format_characters_are_shown() {
        assert_eq!(visible("a\x1b]0;x\x07b\n\tc"), "a␛]0;x␇b\n\tc");
        assert_eq!(visible("\u{9b}31m"), "\\u{009B}31m");
        assert_eq!(visible("abc\u{202e}def"), "abc\\u{202E}def");
        assert_eq!(visible("a\u{200b}b"), "a\\u{200B}b");
        // Emoji keep their joiners and tags.
        let family = "👩\u{200d}👧 🏴\u{e0067}\u{e0062}\u{e0073}\u{e0063}\u{e0074}\u{e007f}";
        assert_eq!(visible(family), family);
    }
}
