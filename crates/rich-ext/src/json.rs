//! Escape-safe JSON presentation: [`EscapeSafeJson`] ([DIVERGENCES §22](https://buchochelliq-labs.github.io/rs-rich-cli/DIVERGENCES/#22-escape-safe-json-presentation-json-escape-safe)).
//!
//! Not part of upstream `rich`. Until 0.1.0 this was rs-rich's
//! off-by-default `json-escape-safe` feature (`Json::escape_safe`); it moved
//! here, behind rs-rich-ext's `json-escape-safe` feature, built on
//! [`Json`]'s public API alone.
//!
//! A [`Json`] lays out like upstream's: it folds and crops a line wherever the
//! width falls, inside an escape too, so `\u0001` can print as `\u00` on one
//! line and `01` on the next. [`EscapeSafeJson`] keeps short escapes (`\n`)
//! and `\uXXXX` whole when they fit the width: cropping stops before an
//! incomplete escape, and folding chooses each boundary from what remains
//!. At a width narrower than the escape itself, folding splits its
//! ASCII spelling rather than lose bytes. A line without a backslash folds
//! and crops exactly as upstream's.
//!
//! ```
//! use rich::{Console, Json};
//! use rich_ext::json::EscapeSafeJson;
//!
//! let json = Json::new(r#"{"v": "a\u0001b"}"#).unwrap();
//! let console = Console::builder().width(12).build();
//! let out = console.render_to_string(&EscapeSafeJson::new(json));
//! assert!(out.contains("\\u0001"));
//! ```

use rich::Json;
use rich::console::{Console, ConsoleOptions};
use rich::measure::Measurement;
use rich::protocol::Renderable;
use rich::segment::Segment;

/// A [`Json`] whose escapes are never split when it is cropped or folded.
/// See the [module docs](self).
pub struct EscapeSafeJson {
    json: Json,
    no_wrap: bool,
}

impl std::fmt::Debug for EscapeSafeJson {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EscapeSafeJson")
            .field("no_wrap", &self.no_wrap)
            .finish_non_exhaustive()
    }
}

impl EscapeSafeJson {
    /// Present `json` escape-safely, folding long lines.
    pub fn new(json: Json) -> Self {
        EscapeSafeJson {
            json,
            no_wrap: false,
        }
    }

    /// Crop each line at the width instead of folding it, as
    /// [`Json::no_wrap`] does (and give the same flag to nothing else: the
    /// wrapped `Json` is rendered here, not through its own `rich_render`).
    #[must_use]
    pub fn no_wrap(mut self, no_wrap: bool) -> Self {
        self.no_wrap = no_wrap;
        self
    }

    /// The document, as [`Json`] holds it.
    pub fn json(&self) -> &Json {
        &self.json
    }

    /// The document's lines rendered without wrapping, joined by newlines.
    fn render_unwrapped(&self, console: &Console) -> Vec<Segment> {
        let text = self.json.text();
        let lines = if text.plain().contains('\n') {
            text.split("\n", false, true)
        } else {
            vec![text]
        };
        let mut out = Vec::new();
        for (index, line) in lines.iter().enumerate() {
            if index > 0 {
                out.push(Segment::line());
            }
            out.extend(line.render(console.theme(), console.base_style()));
        }
        out
    }
}

impl Renderable for EscapeSafeJson {
    fn measure(&self, console: &Console, options: &ConsoleOptions) -> Measurement {
        self.json.measure(console, options)
    }

    fn rich_render(&self, console: &Console, options: &ConsoleOptions) -> Vec<Segment> {
        let segments = self.render_unwrapped(console);
        escape_safe_lines(&segments, options.max_width, self.no_wrap)
    }
}

/// Tokenize each physical line into JSON escapes and ordinary graphemes, then
/// choose every boundary from the space actually remaining. No stale absolute
/// wrap points survive an adjusted escape boundary.
fn escape_safe_lines(segments: &[Segment], width: usize, crop: bool) -> Vec<Segment> {
    if width == 0 {
        return Vec::new();
    }
    let lines = Segment::split_lines(segments);
    let last = lines.len().saturating_sub(1);
    let mut out = Vec::new();
    for (line_index, line) in lines.into_iter().enumerate() {
        let plain: String = line
            .iter()
            .filter(|s| !s.control)
            .map(|s| s.text.as_str())
            .collect();
        // Keep upstream's exact behavior when there is no escape to protect.
        if !plain.contains('\\') {
            out.extend(if crop {
                Segment::crop_lines(&line, width)
            } else {
                Segment::fold_lines_words(&line, width)
            });
        } else {
            let (spans, _) = rich::cells::split_graphemes(&plain);
            let mut atoms = Vec::new();
            let mut index = 0;
            while index < spans.len() {
                let (start, mut end, mut cells) = spans[index];
                if plain.as_bytes()[start] == b'\\' {
                    let escape_end = start
                        + if plain.as_bytes().get(start + 1) == Some(&b'u') {
                            6
                        } else {
                            2
                        };
                    while end < escape_end && index + 1 < spans.len() {
                        index += 1;
                        end = spans[index].1;
                        cells += spans[index].2;
                    }
                    if !crop && cells > width {
                        // An atom wider than the whole console cannot both fit
                        // and stay atomic. Split its ASCII spelling rather than
                        // overrun into Console's final crop and lose characters.
                        for offset in start..escape_end {
                            atoms.push((offset, offset + 1, 1));
                        }
                        if end > escape_end {
                            atoms.push((escape_end, end, 0));
                        }
                        index += 1;
                        continue;
                    }
                }
                atoms.push((start, end, cells));
                index += 1;
            }
            let mut breaks = Vec::new();
            let mut cells = 0;
            let mut stop = plain.len();
            for (start, _, atom_width) in atoms {
                if cells + atom_width > width {
                    if crop {
                        stop = start;
                        break;
                    }
                    if cells > 0 {
                        breaks.push(start);
                        cells = 0;
                    }
                }
                cells += atom_width;
            }
            let mut position = 0;
            let mut next = 0;
            for segment in line {
                if segment.control {
                    out.push(segment);
                    continue;
                }
                let mut buffer = String::new();
                for ch in segment.text.chars() {
                    if position >= stop {
                        break;
                    }
                    if breaks.get(next) == Some(&position) {
                        if !buffer.is_empty() {
                            out.push(Segment::new(
                                std::mem::take(&mut buffer),
                                segment.style.clone(),
                            ));
                        }
                        out.push(Segment::line());
                        next += 1;
                    }
                    buffer.push(ch);
                    position += ch.len_utf8();
                }
                if !buffer.is_empty() {
                    out.push(Segment::new(buffer, segment.style));
                }
            }
        }
        if line_index != last {
            out.push(Segment::line());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adjusted_escape_boundaries_preserve_the_remaining_payload() {
        let input = format!(r#"{{"v":"aa\u0001{}"}}"#, "b".repeat(40));
        for width in 6..=20 {
            let output = Console::builder()
                .width(width)
                .force_terminal(false)
                .build()
                .render_to_string(&EscapeSafeJson::new(Json::new(&input).unwrap()));
            assert_eq!(output.matches('b').count(), 40, "width {width}: {output:?}");
        }
    }

    #[test]
    fn wrapping_keeps_json_escapes_atomic_at_narrow_widths() {
        let payload = r#"{"v":"a\"b\\c\nd\u0001e"}"#;
        for width in 8..=14 {
            let output = Console::builder()
                .width(width)
                .force_terminal(false)
                .build()
                .render_to_string(&EscapeSafeJson::new(Json::new(payload).unwrap()));
            for line in output.lines() {
                let bytes = line.as_bytes();
                let mut index = 0;
                while index < bytes.len() {
                    if bytes[index] != b'\\' {
                        index += 1;
                        continue;
                    }
                    assert!(
                        index + 1 < bytes.len(),
                        "split escape at width {width}: {output:?}"
                    );
                    if bytes[index + 1] == b'u' {
                        assert!(
                            index + 6 <= bytes.len(),
                            "split unicode escape at width {width}: {output:?}"
                        );
                        index += 6;
                    } else {
                        index += 2;
                    }
                }
            }
        }
    }

    #[test]
    fn escape_folding_preserves_bytes_even_below_the_escape_width() {
        let payload = r#"{"v":"a\"b\\c\nd\u0001eeeeeeeeeeee"}"#;
        let wide = Console::builder()
            .width(100)
            .force_terminal(false)
            .build()
            .render_to_string(&EscapeSafeJson::new(Json::new(payload).unwrap()))
            .replace('\n', "");
        for width in 1..=20 {
            let output = Console::builder()
                .width(width)
                .force_terminal(false)
                .build()
                .render_to_string(&EscapeSafeJson::new(Json::new(payload).unwrap()));
            assert_eq!(output.replace('\n', ""), wide, "width {width}");
            assert!(
                output
                    .lines()
                    .all(|line| rich::cells::cell_len(line) <= width)
            );
        }
    }

    #[test]
    fn escape_cropping_never_emits_a_partial_escape() {
        let payload = r#""a\"b\\c\nd\u0001eeee""#;
        for width in 1..=24 {
            let output = Console::builder()
                .width(width)
                .force_terminal(false)
                .build()
                .render_to_string(&EscapeSafeJson::new(Json::new(payload).unwrap()).no_wrap(true));
            let mut chars = output.chars();
            while let Some(c) = chars.next() {
                if c == '\\' {
                    let next = chars.next().expect("complete short escape");
                    if next == 'u' {
                        for _ in 0..4 {
                            assert!(chars.next().is_some_and(|c| c.is_ascii_hexdigit()));
                        }
                    }
                }
            }
        }
    }
}
