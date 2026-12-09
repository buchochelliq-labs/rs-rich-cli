//! FIGlet-style text banners.
//!
//! Parses the FIGfont (`.flf`) format and lays characters out with FIGlet's
//! kerning/smushing rules — the algorithm shared by `figlet(6)` and `pyfiglet`.
//! Output is byte-parity with `pyfiglet` for the bundled font (see
//! [`tests/figlet_parity.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-art-v0.1.0/crates/rich-art/tests/figlet_parity.rs)).

use std::collections::HashMap;
use std::fmt;

/// Smushing-mode bits, lifted from figlet's `figlet222` constants (the same
/// names `pyfiglet` uses).
mod smush {
    pub const EQUAL: i64 = 1; // smush equal chars (not hardblanks)
    pub const LOWLINE: i64 = 2; // `_` smushes with any char in the hierarchy
    pub const HIERARCHY: i64 = 4; // hierarchy: | , /\ , [] , {} , () , <>
    pub const PAIR: i64 = 8; // [ + ] -> | , { + } -> | , ( + ) -> |
    pub const BIGX: i64 = 16; // / + \ -> | , \ + / -> Y , > + < -> X
    pub const HARDBLANK: i64 = 32; // hardblank + hardblank -> hardblank
    pub const KERN: i64 = 64;
    pub const SMUSH: i64 = 128;
}

/// How a rendered banner is positioned within the available width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FigletJustify {
    /// Against the left edge.
    #[default]
    Left,
    /// Centred in the width.
    Center,
    /// Against the right edge.
    Right,
}

/// Anything that can go wrong loading a font.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum FontError {
    /// The file didn't start with the `flf2a` signature.
    BadSignature,
    /// A header field is missing or out of range.
    BadHeader {
        /// Which field.
        field: HeaderField,
        /// What is wrong with it.
        problem: HeaderProblem,
    },
    /// The character data ended sooner than the header promised.
    Truncated,
}

/// A FIGfont header field [`FontError::BadHeader`] names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum HeaderField {
    /// The hard blank, the character after `flf2a`.
    HardBlank,
    /// The height of every character, in rows.
    Height,
    /// The old layout (smushing) number.
    OldLayout,
    /// The number of comment lines after the header.
    CommentLines,
}

/// What is wrong with a [`HeaderField`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum HeaderProblem {
    /// The header stops before it.
    Missing,
    /// It is not a whole number.
    NotANumber,
    /// It is negative where only a count makes sense.
    Negative,
    /// It is zero where at least one is needed (the height).
    Zero,
    /// It is larger than any font needs ([`FigletFont::MAX_HEIGHT`] rows).
    TooLarge,
}

impl fmt::Display for HeaderField {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            HeaderField::HardBlank => "hardblank character",
            HeaderField::Height => "height",
            HeaderField::OldLayout => "old layout",
            HeaderField::CommentLines => "comment line count",
        })
    }
}

impl fmt::Display for FontError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FontError::BadSignature => write!(f, "not a FIGfont (missing `flf2a` signature)"),
            FontError::BadHeader { field, problem } => {
                let problem = match problem {
                    HeaderProblem::Missing => "missing",
                    HeaderProblem::NotANumber => "not a number",
                    HeaderProblem::Negative => "negative",
                    HeaderProblem::Zero => "zero",
                    HeaderProblem::TooLarge => "too large",
                };
                write!(f, "malformed FIGfont header: {field} is {problem}")
            }
            FontError::Truncated => write!(f, "FIGfont ended mid-character"),
        }
    }
}

impl std::error::Error for FontError {}

/// A parsed FIGfont. Mirrors the parts of `pyfiglet`'s `FigletFont` that
/// rendering needs.
#[derive(Debug, Clone)]
pub struct FigletFont {
    /// Each character's rows, keyed by code point. Every entry has `height` rows.
    chars: HashMap<u32, Vec<String>>,
    /// Printable width of each character (its rows are all this wide).
    widths: HashMap<u32, usize>,
    height: usize,
    hard_blank: char,
    smush_mode: i64,
}

/// The FIGfont bundled with this crate (`standard.flf` from the FIGlet
/// distribution — see `fonts/README.md` for provenance and its permission
/// notice).
pub const STANDARD_FONT: &str = include_str!("../fonts/standard.flf");

impl FigletFont {
    /// The tallest font [`parse`](Self::parse) reads, in rows.
    pub const MAX_HEIGHT: usize = 256;

    /// Parse a FIGfont from a `.flf` file's bytes: UTF-8, or, when they are
    /// not, Latin-1 (each byte one character), as many fonts in the wild
    /// are written.
    ///
    /// ```
    /// use rich_art::FigletFont;
    ///
    /// let font = FigletFont::from_bytes(rich_art::STANDARD_FONT.as_bytes()).unwrap();
    /// assert_eq!(font.height(), 6);
    /// ```
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, FontError> {
        match std::str::from_utf8(bytes) {
            Ok(text) => Self::parse(text),
            Err(_) => Self::parse(&bytes.iter().map(|&b| char::from(b)).collect::<String>()),
        }
    }

    /// Parse a FIGfont from the contents of a `.flf` file.
    ///
    /// The header's numbers are checked: a missing, non-numeric, negative
    /// or out-of-range height or comment count is a typed
    /// [`FontError::BadHeader`]. A glyph's control characters (and Unicode
    /// bidirectional controls) become spaces, so a font can only ever draw
    /// characters, never send the terminal an escape sequence; a
    /// well-formed font has none.
    ///
    /// ```
    /// use rich_art::{FigletFont, FontError, HeaderField, HeaderProblem};
    ///
    /// let font = FigletFont::parse(rich_art::STANDARD_FONT).unwrap();
    /// assert_eq!(font.height(), 6);
    /// assert_eq!(
    ///     FigletFont::parse("flf2a$ -1 1 10 0 0").unwrap_err(),
    ///     FontError::BadHeader { field: HeaderField::Height, problem: HeaderProblem::Negative },
    /// );
    /// ```
    pub fn parse(source: &str) -> Result<Self, FontError> {
        // Normalise line endings; `.flf` files in the wild use both.
        let lines: Vec<&str> = source
            .split('\n')
            .map(|l| l.trim_end_matches('\r'))
            .collect();
        let header = lines.first().ok_or(FontError::BadSignature)?;
        if !header.starts_with("flf2a") {
            return Err(FontError::BadSignature);
        }

        let fields: Vec<&str> = header.split_whitespace().collect();
        // fields[0] is `flf2a` + the hardblank character.
        let signature = fields.first().ok_or(FontError::BadSignature)?;
        let bad = |field, problem| FontError::BadHeader { field, problem };
        let hard_blank = signature
            .chars()
            .nth(5)
            .ok_or(bad(HeaderField::HardBlank, HeaderProblem::Missing))?;

        let number = |index: usize, field: HeaderField| -> Result<i64, FontError> {
            fields
                .get(index)
                .ok_or(bad(field, HeaderProblem::Missing))?
                .parse::<i64>()
                .map_err(|_| bad(field, HeaderProblem::NotANumber))
        };
        // A count: not negative, and at most `max`.
        let count = |index: usize, field: HeaderField, max: usize| -> Result<usize, FontError> {
            let value = number(index, field)?;
            if value < 0 {
                return Err(bad(field, HeaderProblem::Negative));
            }
            usize::try_from(value)
                .ok()
                .filter(|value| *value <= max)
                .ok_or(bad(field, HeaderProblem::TooLarge))
        };

        let height = count(1, HeaderField::Height, Self::MAX_HEIGHT)?;
        let old_layout = number(4, HeaderField::OldLayout)?;
        // More comment lines than the file has leaves no characters: the
        // font is truncated, as it always was.
        let comment_lines = count(5, HeaderField::CommentLines, usize::MAX - 1)?;
        // `full_layout` (field 7) is optional — older fonts stop after
        // `print_direction`, or even before it.
        let full_layout = fields.get(7).and_then(|f| f.parse::<i64>().ok());

        // Port of figlet's smush-mode derivation: a full layout wins outright;
        // otherwise the legacy `old_layout` is promoted.
        let smush_mode = match full_layout {
            Some(layout) => layout,
            None => match old_layout {
                0 => smush::KERN,
                n if n < 0 => 0,
                n => (n & 31) | smush::SMUSH,
            },
        };

        if height == 0 {
            return Err(bad(HeaderField::Height, HeaderProblem::Zero));
        }

        let mut chars = HashMap::new();
        let mut widths = HashMap::new();
        let mut cursor = 1 + comment_lines;

        // Characters 32..=126 appear first, in order, followed by the required
        // German set, then any code-tagged characters.
        let required: Vec<i64> = (32..=126)
            .chain([196, 214, 220, 228, 246, 252, 223])
            .collect();

        for code in required {
            match read_char(&lines, &mut cursor, height) {
                Some((rows, width)) => {
                    chars.insert(code as u32, rows);
                    widths.insert(code as u32, width);
                }
                // Some fonts in the wild stop early; keep what we have rather
                // than failing the whole font.
                None => break,
            }
        }

        // Code-tagged characters: a line giving the code point (decimal, or
        // `0x`/`0` prefixed), optionally followed by a comment, then its rows.
        while cursor < lines.len() {
            let tag = lines[cursor].trim();
            if tag.is_empty() {
                cursor += 1;
                continue;
            }
            let Some(code) = parse_code_tag(tag) else {
                break;
            };
            cursor += 1;
            match read_char(&lines, &mut cursor, height) {
                Some((rows, width)) => {
                    chars.insert(code, rows);
                    widths.insert(code, width);
                }
                None => break,
            }
        }

        if chars.is_empty() {
            return Err(FontError::Truncated);
        }

        Ok(FigletFont {
            chars,
            widths,
            height,
            hard_blank,
            smush_mode,
        })
    }

    /// `text` laid out in this font to `width` columns and positioned by
    /// `justify`: the `figlet(1)` output, each row ending in a newline. A
    /// line too long for the width wraps onto further banner rows.
    ///
    /// ```
    /// use rich_art::{FigletFont, FigletJustify};
    ///
    /// let banner = FigletFont::standard().render("Hi", 80, FigletJustify::Left);
    /// assert!(banner.starts_with(" _   _ _ \n"));
    /// ```
    pub fn render(&self, text: &str, width: usize, justify: FigletJustify) -> String {
        render(text, self, width, justify)
    }

    /// The bundled `standard` font.
    pub fn standard() -> Self {
        FigletFont::parse(STANDARD_FONT).expect("bundled standard.flf is valid")
    }

    /// Row count of every character in this font.
    pub fn height(&self) -> usize {
        self.height
    }

    /// The character this font uses as a "hard blank" (rendered as a space).
    pub fn hard_blank(&self) -> char {
        self.hard_blank
    }

    fn rows_for(&self, code: u32) -> Option<&Vec<String>> {
        self.chars.get(&code)
    }

    fn width_for(&self, code: u32) -> Option<usize> {
        self.widths.get(&code).copied()
    }
}

impl Default for FigletFont {
    fn default() -> Self {
        FigletFont::standard()
    }
}

/// Read one character's `height` rows starting at `cursor`, stripping the
/// trailing end-mark run. Returns the rows and their common width.
fn read_char(lines: &[&str], cursor: &mut usize, height: usize) -> Option<(Vec<String>, usize)> {
    if cursor.checked_add(height)? > lines.len() {
        return None;
    }
    let mut rows = Vec::with_capacity(height);
    for offset in 0..height {
        let raw = lines[*cursor + offset];
        rows.push(printable(strip_end_marks(raw)));
    }
    *cursor += height;
    // Every row of a character is padded to the same width by the font, but be
    // defensive: pad to the widest.
    let width = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0);
    for row in &mut rows {
        let short = width - row.chars().count();
        if short > 0 {
            row.push_str(&" ".repeat(short));
        }
    }
    Some((rows, width))
}

/// `row` with every control character (C0, DEL, C1) and Unicode
/// bidirectional control made a space: a glyph draws characters only, and
/// keeps its width.
fn printable(row: String) -> String {
    let unsafe_char = |c: char| {
        c.is_control()
            || matches!(c, '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
    };
    if row.chars().any(unsafe_char) {
        row.chars()
            .map(|c| if unsafe_char(c) { ' ' } else { c })
            .collect()
    } else {
        row
    }
}

/// Strip a row's end-mark run: the final character is the end mark (usually
/// `@`), and the last row of a character doubles it.
fn strip_end_marks(row: &str) -> String {
    let chars: Vec<char> = row.chars().collect();
    let Some(&mark) = chars.last() else {
        return String::new();
    };
    let mut end = chars.len();
    while end > 0 && chars[end - 1] == mark {
        end -= 1;
    }
    chars[..end].iter().collect()
}

/// Parse a code-tag line's leading code point (decimal, `0xNN` hex, or `0NN`
/// octal — figlet accepts all three), ignoring any trailing comment.
fn parse_code_tag(tag: &str) -> Option<u32> {
    let token = tag.split_whitespace().next()?;
    let (negative, digits) = match token.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, token),
    };
    let value = if let Some(hex) = digits
        .strip_prefix("0x")
        .or_else(|| digits.strip_prefix("0X"))
    {
        i64::from_str_radix(hex, 16).ok()?
    } else if digits.len() > 1 && digits.starts_with('0') {
        i64::from_str_radix(&digits[1..], 8).ok()?
    } else {
        digits.parse::<i64>().ok()?
    };
    if negative {
        return None; // negative code points aren't renderable
    }
    u32::try_from(value).ok()
}

/// Lays text out in a [`FigletFont`], applying FIGlet's kerning/smushing rules.
/// Port of `pyfiglet`'s `FigletBuilder`.
struct Builder<'a> {
    text: Vec<u32>,
    font: &'a FigletFont,
    width: usize,
    justify: FigletJustify,

    iterator: usize,
    max_smush: usize,
    cur_char_width: usize,
    prev_char_width: usize,

    buffer: Vec<String>,
    /// Saved `(buffer, iterator)` pairs at each blank, for line wrapping.
    blank_markers: Vec<(Vec<String>, usize)>,
    product: Vec<Vec<String>>,
}

impl<'a> Builder<'a> {
    fn new(text: &str, font: &'a FigletFont, width: usize, justify: FigletJustify) -> Self {
        Builder {
            text: text.chars().map(|c| c as u32).collect(),
            font,
            width,
            justify,
            iterator: 0,
            max_smush: 0,
            cur_char_width: 0,
            prev_char_width: 0,
            buffer: vec![String::new(); font.height],
            blank_markers: Vec::new(),
            product: Vec::new(),
        }
    }

    fn cur_code(&self) -> Option<u32> {
        self.text.get(self.iterator).copied()
    }

    fn cur_rows(&self) -> Option<&'a Vec<String>> {
        self.font.rows_for(self.cur_code()?)
    }

    fn cur_width(&self) -> Option<usize> {
        self.font.width_for(self.cur_code()?)
    }

    /// Port of `FigletBuilder.addCharToProduct`.
    fn add_char(&mut self) {
        let Some(code) = self.cur_code() else {
            return;
        };
        if code == '\n' as u32 {
            self.blank_markers
                .push((self.buffer.clone(), self.iterator));
            self.handle_new_line();
            return;
        }
        let Some(rows) = self.cur_rows() else {
            return;
        };
        let Some(char_width) = self.cur_width() else {
            return;
        };
        // A character wider than the whole line can never be laid out.
        if self.width < char_width {
            return;
        }
        self.cur_char_width = char_width;
        self.max_smush = self.smush_amount(rows);

        let current_total = self.buffer[0].chars().count() + self.cur_char_width - self.max_smush;

        if code == ' ' as u32 {
            self.blank_markers
                .push((self.buffer.clone(), self.iterator));
        }

        if current_total >= self.width {
            self.handle_new_line();
        } else {
            for row in 0..self.font.height {
                self.add_row(rows, row);
            }
        }
        self.prev_char_width = self.cur_char_width;
    }

    /// Port of `addCurCharRowToBufferRow` + `smushRow`.
    fn add_row(&mut self, rows: &[String], row: usize) {
        let mut add_left: Vec<char> = self.buffer[row].chars().collect();
        let add_right: Vec<char> = rows[row].chars().collect();

        for i in 0..self.max_smush {
            // Index into the left buffer of the character being smushed.
            let idx = add_left.len() as isize - self.max_smush as isize + i as isize;
            let left = if idx >= 0 && (idx as usize) < add_left.len() {
                Some(add_left[idx as usize])
            } else {
                None
            };
            let Some(&right) = add_right.get(i) else {
                continue;
            };
            let smushed = self.smush_chars(left, Some(right));
            if let (Some(smushed), true) = (smushed, idx >= 0)
                && (idx as usize) < add_left.len()
            {
                add_left[idx as usize] = smushed;
            }
        }

        let tail: String = add_right.iter().skip(self.max_smush).collect();
        self.buffer[row] = add_left.into_iter().collect::<String>() + &tail;
    }

    /// Port of `FigletBuilder.smushAmount`.
    fn smush_amount(&self, rows: &[String]) -> usize {
        if self.font.smush_mode & (smush::SMUSH | smush::KERN) == 0 {
            return 0;
        }
        let mut max_smush = self.cur_char_width;
        for (buffered, incoming) in self.buffer.iter().zip(rows).take(self.font.height) {
            let line_left: Vec<char> = buffered.chars().collect();
            let line_right: Vec<char> = incoming.chars().collect();

            // Only ASCII spaces are stripped, matching figlet exactly.
            let trimmed_len = {
                let mut n = line_left.len();
                while n > 0 && line_left[n - 1] == ' ' {
                    n -= 1;
                }
                n
            };
            let mut linebd = trimmed_len.saturating_sub(1);
            let ch1 = if linebd < line_left.len() {
                Some(line_left[linebd])
            } else {
                linebd = 0;
                None
            };

            let mut charbd = line_right.iter().take_while(|c| **c == ' ').count();
            let ch2 = if charbd < line_right.len() {
                Some(line_right[charbd])
            } else {
                charbd = line_right.len();
                None
            };

            // `charbd + len(left) - 1 - linebd`, guarded against underflow.
            let mut amt = charbd as isize + line_left.len() as isize - 1 - linebd as isize;

            // A blank on the left always yields another column; otherwise the
            // two touching characters have to actually smush.
            let blank_left = ch1.is_none() || ch1 == Some(' ');
            if blank_left || (ch2.is_some() && self.smush_chars(ch1, ch2).is_some()) {
                amt += 1;
            }

            let amt = amt.max(0) as usize;
            if amt < max_smush {
                max_smush = amt;
            }
        }
        max_smush
    }

    /// Port of `FigletBuilder.smushChars`: can these two touching characters be
    /// merged, and into what?
    fn smush_chars(&self, left: Option<char>, right: Option<char>) -> Option<char> {
        // Deliberately not `is_whitespace`: figlet treats only ASCII space here.
        if left == Some(' ') {
            return right;
        }
        if right == Some(' ') {
            return left;
        }
        let (left, right) = (left?, right?);

        // No overlapping when either neighbour is under two columns wide.
        if self.prev_char_width < 2 || self.cur_char_width < 2 {
            return None;
        }
        if self.font.smush_mode & smush::SMUSH == 0 {
            return None; // kerning only
        }

        let hard = self.font.hard_blank;

        // Universal overlapping: no specific rule bits set.
        if self.font.smush_mode & 63 == 0 {
            if left == hard {
                return Some(right);
            }
            if right == hard {
                return Some(left);
            }
            // The later character in the user's text dominates.
            return Some(right);
        }

        if self.font.smush_mode & smush::HARDBLANK != 0 && left == hard && right == hard {
            return Some(left);
        }
        if left == hard || right == hard {
            return None;
        }

        if self.font.smush_mode & smush::EQUAL != 0 && left == right {
            return Some(left);
        }

        // Hierarchy rules: a class on the left smushes with any class to its
        // right (and symmetrically).
        let mut classes: Vec<(&str, &str)> = Vec::new();
        if self.font.smush_mode & smush::LOWLINE != 0 {
            classes.push(("_", r"|/\[]{}()<>"));
        }
        if self.font.smush_mode & smush::HIERARCHY != 0 {
            classes.push(("|", r"/\[]{}()<>"));
            classes.push((r"\/", "[]{}()<>"));
            classes.push(("[]", "{}()<>"));
            classes.push(("{}", "()<>"));
            classes.push(("()", "<>"));
        }
        for (a, b) in classes {
            if a.contains(left) && b.contains(right) {
                return Some(right);
            }
            if a.contains(right) && b.contains(left) {
                return Some(left);
            }
        }

        if self.font.smush_mode & smush::PAIR != 0 {
            for pair in [[left, right], [right, left]] {
                let pair: String = pair.iter().collect();
                if matches!(pair.as_str(), "[]" | "{}" | "()") {
                    return Some('|');
                }
            }
        }

        if self.font.smush_mode & smush::BIGX != 0 {
            if left == '/' && right == '\\' {
                return Some('|');
            }
            if right == '/' && left == '\\' {
                return Some('Y');
            }
            if left == '>' && right == '<' {
                return Some('X');
            }
        }
        None
    }

    /// Port of `handleNewLine` + `cutBufferAt*`.
    fn handle_new_line(&mut self) {
        match self.blank_markers.pop() {
            Some((saved_buffer, saved_iterator)) => {
                self.product.push(saved_buffer);
                self.iterator = saved_iterator;
            }
            None => {
                self.product.push(self.buffer.clone());
                self.iterator = self.iterator.saturating_sub(1);
            }
        }
        self.cut_buffer_common();
    }

    fn cut_buffer_common(&mut self) {
        self.buffer = vec![String::new(); self.font.height];
        self.blank_markers.clear();
        self.prev_char_width = 0;
        if let Some(rows) = self.cur_rows() {
            self.max_smush = self.smush_amount(rows);
        }
    }

    /// Port of `justifyString` + `replaceHardblanks` + `formatProduct`.
    fn finish(mut self) -> String {
        if !self.buffer[0].is_empty() {
            self.product.push(self.buffer.clone());
        }
        let mut out = String::new();
        for buffer in &self.product {
            for row in buffer {
                let pad = match self.justify {
                    FigletJustify::Left => 0,
                    FigletJustify::Center => (self.width.saturating_sub(row.chars().count())) / 2,
                    FigletJustify::Right => self.width.saturating_sub(row.chars().count() + 1),
                };
                if pad > 0 {
                    out.push_str(&" ".repeat(pad));
                }
                out.push_str(row);
                out.push('\n');
            }
        }
        out.replace(self.font.hard_blank, " ")
    }
}

/// Render `text` as a FIGlet banner.
///
/// This is the free-function form; see [`Figlet`](crate::Figlet) for the
/// `rich` renderable.
pub(crate) fn render(
    text: &str,
    font: &FigletFont,
    width: usize,
    justify: FigletJustify,
) -> String {
    let mut builder = Builder::new(text, font, width, justify);
    while builder.iterator < builder.text.len() {
        builder.add_char();
        builder.iterator += 1;
    }
    builder.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_bundled_font() {
        let font = FigletFont::standard();
        assert_eq!(font.height(), 6);
        assert_eq!(font.hard_blank(), '$');
        // Space and every printable ASCII character are present.
        assert!(font.rows_for(' ' as u32).is_some());
        assert!(font.rows_for('A' as u32).is_some());
        assert!(font.rows_for('~' as u32).is_some());
    }

    /// A one-row font whose `A` holds `glyph`.
    fn font_with_a(glyph: &str) -> String {
        let mut font = String::from("flf2a$ 1 1 10 0 0\n");
        for code in 32..=126u8 {
            let row = if code == b'A' {
                glyph.to_string()
            } else {
                (code as char).to_string()
            };
            font.push_str(&format!("{row}@@\n"));
        }
        font
    }

    #[test]
    fn glyph_control_characters_become_spaces() {
        let font = FigletFont::parse(&font_with_a("A\x1b]0;x\x07\u{9b}\u{202e}B")).unwrap();
        let rows = font.rows_for('A' as u32).unwrap();
        // The escape and bell, a C1 CSI and a bidi override are spaces; the
        // printable rest stays.
        assert_eq!(rows, &vec!["A ]0;x   B".to_string()]);
        let banner = font.render("AA", 80, FigletJustify::Left);
        assert!(
            !banner.chars().any(|c| c.is_control() && c != '\n'),
            "{banner:?}"
        );
        // A font without them is read as it is.
        let plain = FigletFont::parse(&font_with_a("A-A")).unwrap();
        assert_eq!(
            plain.rows_for('A' as u32).unwrap(),
            &vec!["A-A".to_string()]
        );
    }

    #[test]
    fn header_numbers_are_checked() {
        let header = |field, problem| FontError::BadHeader { field, problem };
        for (source, expected) in [
            (
                "flf2a$ -1 1 10 0 0",
                header(HeaderField::Height, HeaderProblem::Negative),
            ),
            (
                "flf2a$ 0 1 10 0 0",
                header(HeaderField::Height, HeaderProblem::Zero),
            ),
            (
                "flf2a$ 99999 1 10 0 0",
                header(HeaderField::Height, HeaderProblem::TooLarge),
            ),
            (
                "flf2a$ 9223372036854775807 1 10 0 0",
                header(HeaderField::Height, HeaderProblem::TooLarge),
            ),
            (
                "flf2a$ x 1 10 0 0",
                header(HeaderField::Height, HeaderProblem::NotANumber),
            ),
            (
                "flf2a$ 1 1 10 0",
                header(HeaderField::CommentLines, HeaderProblem::Missing),
            ),
            (
                "flf2a$ 1 1 10 0 -1",
                header(HeaderField::CommentLines, HeaderProblem::Negative),
            ),
            (
                "flf2a",
                header(HeaderField::HardBlank, HeaderProblem::Missing),
            ),
        ] {
            assert_eq!(FigletFont::parse(source).unwrap_err(), expected, "{source}");
        }
        // A comment count past the end leaves no characters.
        assert_eq!(
            FigletFont::parse("flf2a$ 1 1 10 0 9223372036854775807\nA@@").unwrap_err(),
            FontError::Truncated
        );
    }

    #[test]
    fn odd_headers_and_bodies_never_panic() {
        let numbers = [
            "0",
            "1",
            "-1",
            "2",
            "300",
            "-9223372036854775808",
            "18446744073709551616",
            "z",
        ];
        for height in numbers {
            for comments in numbers {
                for layout in numbers {
                    let source = format!(
                        "flf2a$ {height} 1 10 {layout} {comments} 0 {layout}\nA@\n@@\n126\nx@@"
                    );
                    let _ = FigletFont::parse(&source)
                        .map(|font| font.render("A~", 10, FigletJustify::Center));
                }
            }
        }
    }

    #[test]
    fn latin1_fonts_are_read_from_bytes() {
        let mut bytes = font_with_a("A").into_bytes();
        // The seven required Deutsch characters, then an `é` in Latin-1
        // (one byte, not UTF-8) as a code-tagged character.
        bytes.extend_from_slice(&b"x@@\n".repeat(7));
        bytes.extend_from_slice(b"233\n\xe9@@\n");
        let font = FigletFont::from_bytes(&bytes).unwrap();
        assert_eq!(font.rows_for(0xe9).unwrap(), &vec!["\u{e9}".to_string()]);
        assert!(FigletFont::from_bytes(STANDARD_FONT.as_bytes()).is_ok());
    }

    #[test]
    fn rejects_a_non_font() {
        assert_eq!(
            FigletFont::parse("hello world").unwrap_err(),
            FontError::BadSignature
        );
    }

    #[test]
    fn parses_a_synthetic_font() {
        // A hand-written 2-row font with a `#` hardblank and kerning-only
        // layout, exercising the parser independently of any vendored file.
        let mut source = String::from("flf2a# 2 2 4 0 1 0\nsynthetic test font\n");
        for _ in 32..=126 {
            source.push_str("ab@\ncd@@\n");
        }
        let font = FigletFont::parse(&source).expect("valid synthetic font");
        assert_eq!(font.height(), 2);
        assert_eq!(font.hard_blank(), '#');
        assert_eq!(font.rows_for('A' as u32).unwrap(), &["ab", "cd"]);
        // old_layout == 0 means kerning.
        assert_eq!(font.smush_mode, smush::KERN);
    }

    #[test]
    fn strips_end_marks() {
        assert_eq!(strip_end_marks(" $@"), " $");
        assert_eq!(strip_end_marks(" $@@"), " $");
        assert_eq!(strip_end_marks(""), "");
    }

    #[test]
    fn parses_code_tags() {
        assert_eq!(parse_code_tag("196  LATIN CAPITAL"), Some(196));
        assert_eq!(parse_code_tag("0x2C0"), Some(0x2C0));
        assert_eq!(parse_code_tag("0101"), Some(0o101));
        assert_eq!(parse_code_tag("-1"), None);
        assert_eq!(parse_code_tag("notacode"), None);
    }
}
