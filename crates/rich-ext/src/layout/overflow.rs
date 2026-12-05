//! Shared cell-aware overflow, preserving resolved segment styles.
use rich::{Justify, Overflow, Segment, Style, Text, Theme};
/// What happens to a line wider than its space.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum OverflowPolicy {
    /// Wrap at word boundaries; a word wider than the space is cropped.
    Wrap,
    /// Wrap, breaking a word wider than the space.
    #[default]
    Fold,
    /// Keep one line, cropped.
    Crop,
    /// Keep one line, cropped with an ellipsis.
    Ellipsis,
    /// Keep one line, as wide as it is.
    Visible,
}
/// `segments` laid out in lines of at most `width` cells by `policy`,
/// their styles kept (control segments dropped).
pub fn fit_segments(
    segments: &[Segment],
    width: usize,
    policy: OverflowPolicy,
) -> Vec<Vec<Segment>> {
    if width == 0 {
        return Vec::new();
    }
    let mut text = Text::new("");
    for segment in segments.iter().filter(|s| !s.control) {
        text.append(&segment.text, segment.style.clone().map(Into::into));
    }
    let (overflow, no_wrap) = match policy {
        OverflowPolicy::Wrap => (Overflow::Crop, false),
        OverflowPolicy::Fold => (Overflow::Fold, false),
        OverflowPolicy::Crop => (Overflow::Crop, true),
        OverflowPolicy::Ellipsis => (Overflow::Ellipsis, true),
        OverflowPolicy::Visible => (Overflow::Ignore, true),
    };
    text.render_lines_wrapped(
        &Theme::default_theme(),
        &Style::new(),
        Some(width),
        Justify::Default,
        overflow,
        no_wrap,
    )
}
