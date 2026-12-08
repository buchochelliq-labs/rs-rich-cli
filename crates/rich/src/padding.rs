//! Padding around a renderable.
//!
//! Port of upstream `rich/padding.py`. [`Padding`] surrounds a child renderable
//! with blank space on any of its four sides.

use crate::console::{Console, ConsoleOptions};
use crate::measure::Measurement;
use crate::protocol::Renderable;
use crate::segment::Segment;
use crate::style::{Style, StyleType};

/// Blank space around a child renderable. Mirrors `rich.padding.Padding`.
///
/// The pad is `(top, right, bottom, left)` — the same order as CSS and upstream.
pub struct Padding {
    child: Box<dyn Renderable>,
    pad: (usize, usize, usize, usize),
    style: StyleType,
    expand: bool,
}

impl std::fmt::Debug for Padding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Padding")
            .field("pad", &self.pad)
            .field("style", &self.style)
            .field("expand", &self.expand)
            .finish_non_exhaustive()
    }
}

impl Padding {
    /// Pad `child` by an explicit `(top, right, bottom, left)`.
    pub fn new(child: Box<dyn Renderable>, pad: (usize, usize, usize, usize)) -> Self {
        Padding {
            child,
            pad,
            style: StyleType::Style(Style::new()),
            expand: true,
        }
    }

    /// Indent `child` by `level` cells without expanding it. Port of
    /// `Padding.indent` (`pad=(0, 0, 0, level)`, `expand=False`).
    pub fn indent(child: Box<dyn Renderable>, level: usize) -> Self {
        Padding::new(child, (0, 0, 0, level)).expand(false)
    }

    /// Expand to the available width (upstream `expand=`, default on), or fit
    /// the child's measured width plus the padding.
    pub fn expand(mut self, expand: bool) -> Self {
        self.expand = expand;
        self
    }

    /// Equal padding on all four sides.
    pub fn uniform(child: Box<dyn Renderable>, amount: usize) -> Self {
        Padding::new(child, (amount, amount, amount, amount))
    }

    /// `(vertical, horizontal)` padding (top==bottom, left==right).
    pub fn symmetric(child: Box<dyn Renderable>, vertical: usize, horizontal: usize) -> Self {
        Padding::new(child, (vertical, horizontal, vertical, horizontal))
    }

    /// Set the style applied to the padding (and blank lines): a [`Style`],
    /// or a theme name or style definition resolved at render time, as
    /// upstream's `style=` is.
    pub fn style(mut self, style: impl Into<StyleType>) -> Self {
        self.style = style.into();
        self
    }

    /// Unpack padding given CSS style, as `(top, right, bottom, left)`. Port
    /// of `Padding.unpack`: one value pads every side, two are
    /// `(vertical, horizontal)` and four are explicit. Any other count is
    /// `None`, where upstream raises `ValueError`.
    pub fn unpack(pad: &[usize]) -> Option<(usize, usize, usize, usize)> {
        match *pad {
            [pad] => Some((pad, pad, pad, pad)),
            [top, right] => Some((top, right, top, right)),
            [top, right, bottom, left] => Some((top, right, bottom, left)),
            _ => None,
        }
    }
}

impl Renderable for Padding {
    fn rich_render(&self, console: &Console, options: &ConsoleOptions) -> Vec<Segment> {
        let (top, right, bottom, left) = self.pad;
        // `style = console.get_style(self.style)`.
        let style = console.get_style(&self.style).unwrap_or_default();
        let width = if self.expand {
            options.max_width
        } else {
            let child = Measurement::get(console, options, self.child.as_ref()).maximum;
            (child + left + right).min(options.max_width)
        };
        let child_width = width.saturating_sub(left).saturating_sub(right);

        let mut child_options = options.update_width(child_width);
        // `render_options.update_height(height - top - bottom)`.
        if let Some(height) = options.height {
            child_options = child_options.update_height(height.saturating_sub(top + bottom));
        }
        // Upstream renders the child with `style=style`, so the padding style
        // also sits under the content and its fill (#442).
        let lines =
            console.render_lines_styled(self.child.as_ref(), &child_options, Some(&style), true);

        let style = Some(style);
        let blank = || Segment::new(" ".repeat(width), style.clone());
        let left_pad = |row: &mut Vec<Segment>| {
            if left > 0 {
                row.push(Segment::new(" ".repeat(left), style.clone()));
            }
        };
        let right_pad = |row: &mut Vec<Segment>| {
            if right > 0 {
                row.push(Segment::new(" ".repeat(right), style.clone()));
            }
        };

        let mut rows: Vec<Vec<Segment>> = Vec::new();
        for _ in 0..top {
            rows.push(vec![blank()]);
        }
        for line in lines {
            let mut row = Vec::new();
            left_pad(&mut row);
            row.extend(line);
            right_pad(&mut row);
            rows.push(row);
        }
        for _ in 0..bottom {
            rows.push(vec![blank()]);
        }

        join_rows(rows)
    }

    /// Port of `Padding.__rich_measure__`: the child's measurement plus the
    /// horizontal padding, or the whole width when the padding leaves no room.
    fn measure(&self, console: &Console, options: &ConsoleOptions) -> Measurement {
        let (_, right, _, left) = self.pad;
        let max_width = options.max_width;
        let extra_width = left + right;
        if max_width < extra_width + 1 {
            return Measurement::new(max_width, max_width);
        }
        let child = Measurement::get(console, options, self.child.as_ref());
        Measurement::new(child.minimum + extra_width, child.maximum + extra_width)
            .with_maximum(max_width)
    }
}

/// Flatten rows into a segment stream separated by newline segments (no trailing
/// newline — the console adds one on export/print).
pub(crate) fn join_rows(rows: Vec<Vec<Segment>>) -> Vec<Segment> {
    let mut segments = Vec::new();
    let last = rows.len().saturating_sub(1);
    for (index, row) in rows.into_iter().enumerate() {
        segments.extend(row);
        if index != last {
            segments.push(Segment::line());
        }
    }
    segments
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::text::Text;

    fn console() -> Console {
        Console::builder()
            .force_terminal(true)
            .color_system(Some(crate::color::ColorSystem::Truecolor))
            .width(10)
            .build()
    }

    #[test]
    fn pads_all_sides() {
        let padding = Padding::new(Box::new(Text::new("hi")), (1, 2, 1, 2));
        let out = console().render_export(&padding);
        assert_eq!(out, "          \n  hi      \n          \n");
    }

    #[test]
    fn horizontal_only() {
        let padding = Padding::new(Box::new(Text::new("hi")), (0, 1, 0, 1));
        let out = console().render_export(&padding);
        assert_eq!(out, " hi       \n");
    }

    #[test]
    fn empty_content_keeps_its_line_and_the_style_reaches_the_content() {
        // Captured from real rich 15.0.0 (#442).
        let console = Console::builder()
            .force_terminal(true)
            .color_system(Some(crate::color::ColorSystem::Truecolor))
            .width(5)
            .highlight(false)
            .build();
        let empty = Padding::new(Box::new(Text::new("")), (1, 0, 0, 0));
        assert_eq!(console.render_export(&empty), "     \n     \n");
        let styled = Padding::new(Box::new(Text::new("ab")), (0, 0, 0, 1))
            .style(Style::parse("on blue").unwrap());
        assert_eq!(
            console.render_export(&styled),
            "\x1b[44m \x1b[0m\x1b[44mab\x1b[0m\x1b[44m  \x1b[0m\n"
        );
    }
}
