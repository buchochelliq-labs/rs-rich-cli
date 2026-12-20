//! Bars and rows an app's chrome is made of: a [`status_bar`] of
//! powerline segments, a [`breadcrumb`] trail, a footer of [`key_hints`],
//! a row of percentage [`cells`], and a [`live`] node that draws at most so
//! many times a second.

use std::time::Duration;

use rich::{Console, Renderable, Segment, Style};

use crate::help::KeyHintsOptions;
#[cfg(feature = "ratatui-layout")]
use crate::node::row;
use crate::node::{Axis, Node, leaf};
use crate::reactive::{Runtime, Signal};
use crate::sizing::Size;
use crate::widget::{Canvas, DrawCx, EventCx, MeasureCx, Used, Widget, WidgetEvent, theme_style};
use rich_interact::{Button as MouseButton, MouseKind};

/// The glyphs between a [`status_bar`]'s segments.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Caps {
    /// None: the segments side by side (the default).
    #[default]
    None,
    /// Powerline's arrows (U+E0B0, U+E0B2), as vim-airline's and
    /// lualine's: no cap before the left group or after the right one.
    Powerline,
    /// Rounded ends (U+E0B6, U+E0B4), as Yazi's, which also round the
    /// outer ends of both groups. Both need a Nerd Font.
    Rounded,
}

impl Caps {
    /// The glyphs that open a segment (pointing left) and close one
    /// (pointing right); `None` for none.
    fn glyphs(self) -> Option<(&'static str, &'static str)> {
        match self {
            Caps::None => None,
            Caps::Powerline => Some(("\u{e0b2}", "\u{e0b0}")),
            Caps::Rounded => Some(("\u{e0b6}", "\u{e0b4}")),
        }
    }
}

/// One segment of a [`status_bar`]: markup (which may read signals) on a
/// style of its own. Made by [`seg`].
#[must_use = "builder methods return a new value; it does nothing until it is used"]
pub struct StatusSegment {
    markup: Box<dyn Fn() -> String>,
    style: Box<dyn Fn() -> String>,
    /// For [`seg_gauge`]: the share filled, and the cells it takes.
    gauge: Option<(Box<dyn Fn() -> f64>, u16)>,
    /// Shown only while this holds ([`when`](StatusSegment::when)).
    when: Option<Box<dyn Fn() -> bool>>,
    /// Run when it is clicked ([`on_click`](StatusSegment::on_click)).
    click: Option<OnClick>,
}

impl std::fmt::Debug for StatusSegment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StatusSegment").finish_non_exhaustive()
    }
}

/// A [`status_bar`] segment showing console `markup`, which may read
/// signals; with no [`style`](StatusSegment::style) it is plain text, with
/// no cap round it. Pad it yourself: `seg(|| " NOR ".into())`.
pub fn seg(markup: impl Fn() -> String + 'static) -> StatusSegment {
    StatusSegment {
        markup: Box::new(markup),
        style: Box::new(String::new),
        gauge: None,
        when: None,
        click: None,
    }
}

/// A [`status_bar`] segment that is a gauge: `width` cells (10 unless
/// [`width`](StatusSegment::width) says), the first `fraction` of them
/// (0 to 1, which may read signals) filled, with `label` (plain text, which
/// may read signals) centred over both parts: Yazi's task progress. The
/// filled part is in the segment's [`style`](StatusSegment::style), the
/// theme's `status_bar.gauge` by default (black on green), the rest in
/// `status_bar.gauge.rest` (white on bright black); its caps take the
/// filled part's colour. An empty label still shows the gauge.
///
/// ```
/// use intuituive::prelude::*;
/// use intuituive::widgets::{seg, seg_gauge, status_bar};
///
/// let app = App::new(|| {
///     let done = signal(0.5);
///     status_bar(
///         [seg(|| "copying ".into())],
///         [seg_gauge(move || done.get(), || "50%".into()).width(8)],
///     )
/// });
/// let mut driver = app.driver(20, 1);
/// driver.settle();
/// assert_eq!(driver.screen().plain()[0], "copying       50%   ");
/// let styled = intuituive::testing::styled(&driver);
/// assert!(styled.contains("[black on green]  50[/][white on bright_black]%"), "{styled}");
/// ```
pub fn seg_gauge(
    fraction: impl Fn() -> f64 + 'static,
    label: impl Fn() -> String + 'static,
) -> StatusSegment {
    StatusSegment {
        markup: Box::new(label),
        style: Box::new(|| "status_bar.gauge".into()),
        gauge: Some((Box::new(fraction), 10)),
        when: None,
        click: None,
    }
}

impl StatusSegment {
    /// Its style (or theme style name): its background is the colour its
    /// caps take.
    pub fn style(self, style: &str) -> StatusSegment {
        let style = style.to_string();
        self.style_with(move || style.clone())
    }

    /// A style that changes, read from `style` (which may read signals):
    /// Yazi's mode is blue, red in visual mode.
    pub fn style_with(mut self, style: impl Fn() -> String + 'static) -> StatusSegment {
        self.style = Box::new(style);
        self
    }

    /// Show the segment (and its caps) only while `shown` is true (it may
    /// read signals): a gauge while tasks run, a mode only when it is not
    /// the usual one. A segment left out takes no room, as an empty one.
    ///
    /// ```
    /// use intuituive::prelude::*;
    /// use intuituive::widgets::{seg, seg_gauge, status_bar};
    ///
    /// let app = App::new(|| {
    ///     let running = signal(0usize);
    ///     status_bar(
    ///         [seg(|| "files".into())],
    ///         [seg_gauge(|| 0.5, || "50%".into()).width(6).when(move || running.get() > 0)],
    ///     )
    ///     .on_key("r", move |_| running.set(1))
    /// });
    /// let mut driver = app.driver(16, 1);
    /// driver.settle();
    /// assert_eq!(driver.screen().plain()[0].trim_end(), "files");
    /// driver.press("r");
    /// assert_eq!(driver.screen().plain()[0], "files      50%  ");
    /// ```
    pub fn when(mut self, shown: impl Fn() -> bool + 'static) -> StatusSegment {
        self.when = Some(Box::new(shown));
        self
    }

    /// Run `action` when the segment is clicked, as Textual's header and
    /// footer run theirs: a mode that cycles, a count that opens its list.
    /// A click between segments, or on a cap, does nothing.
    ///
    /// ```
    /// use intuituive::prelude::*;
    /// use intuituive::widgets::{seg, status_bar};
    ///
    /// let app = App::new(|| {
    ///     let mode = signal("NOR");
    ///     status_bar(
    ///         [seg(move || format!(" {} ", mode.get())).on_click(move |_| mode.set("INS"))],
    ///         [seg(|| "1/12".into())],
    ///     )
    /// });
    /// let mut driver = app.driver(16, 1);
    /// assert!(driver.click_text("NOR"));
    /// assert_eq!(driver.screen().plain()[0], " INS        1/12");
    /// ```
    pub fn on_click(mut self, action: impl FnMut(&mut crate::app::Ctx) + 'static) -> StatusSegment {
        self.click = Some(Box::new(action));
        self
    }

    /// For a [`seg_gauge`]: the cells it takes (10 by default). Ignored on
    /// other segments.
    pub fn width(mut self, cells: u16) -> StatusSegment {
        if let Some((_, width)) = &mut self.gauge {
            *width = cells;
        }
        self
    }
}

/// A [`status_bar`]'s widget.
struct StatusBar {
    left: Vec<StatusSegment>,
    right: Vec<StatusSegment>,
    caps: Caps,
    /// Where the clickable segments were last drawn: their first column,
    /// the column after them, which group (the left one, `true`) and their
    /// place in it.
    hits: Vec<(usize, usize, bool, usize)>,
}

/// A one-row status line of segments, `left` from the left edge and
/// `right` against the right one, each on its own style, with [`Caps`]
/// between them (set with [`Node::caps`]): a cap is drawn in the colour of
/// the segment it ends, on the background of the next, so the colours
/// flow into each other as Yazi's, lualine's and vim-airline's do. A
/// segment with no background gets no cap; an empty one is left out. When
/// the two groups do not fit, the left one is cut with `…`.
///
/// ```
/// use intuituive::prelude::*;
/// use intuituive::widgets::{seg, status_bar, Caps};
///
/// let app = App::new(|| {
///     let mode = signal("NOR");
///     status_bar(
///         [
///             seg(move || format!(" {} ", mode.get())).style("bold white on blue"),
///             seg(|| " 4K ".into()).style("blue on white"),
///             seg(|| " notes.txt".into()),
///         ],
///         [seg(|| " 1/12 ".into()).style("white on blue")],
///     )
///     .caps(Caps::Rounded)
/// });
/// let mut driver = app.driver(34, 1);
/// driver.settle();
/// assert_eq!(
///     driver.screen().plain()[0],
///     "\u{e0b6} NOR \u{e0b4} 4K \u{e0b4} notes.txt    \u{e0b6} 1/12 \u{e0b4}"
/// );
/// ```
pub fn status_bar(
    left: impl IntoIterator<Item = StatusSegment>,
    right: impl IntoIterator<Item = StatusSegment>,
) -> Node {
    let mut node = crate::widget::widget(StatusBar {
        left: left.into_iter().collect(),
        right: right.into_iter().collect(),
        caps: Caps::None,
        hits: Vec::new(),
    });
    node.size = Size::Fixed(1);
    node
}

impl Node {
    /// For a [`status_bar`]: the glyphs between its segments. Ignored on
    /// other nodes.
    pub fn caps(self, caps: Caps) -> Node {
        self.widget_mut(|bar: &mut StatusBar| bar.caps = caps);
        self
    }
}

/// A segment's markup and style, read for one draw; a gauge's cells
/// made.
struct Shown {
    /// Its place among its group's segments.
    at: usize,
    markup: String,
    style: Style,
    cells: Option<Vec<Segment>>,
}

/// A [`seg_gauge`]'s cells: `label` centred in `width` cells, the first
/// `fraction` of them in `fill`, the rest in `rest`.
fn gauge_cells(label: &str, fraction: f64, width: u16, fill: &Style, rest: &Style) -> Vec<Segment> {
    let width = width as usize;
    let fraction = if fraction.is_nan() {
        0.0
    } else {
        fraction.clamp(0.0, 1.0)
    };
    let filled = (fraction * width as f64).round() as usize;
    let label = rich::cells::set_cell_size(label, rich::cells::cell_len(label).min(width));
    let before = (width - rich::cells::cell_len(&label)) / 2;
    let text = format!("{}{label}", " ".repeat(before));
    let text = rich::cells::set_cell_size(&text, width);
    let (mut out, mut at): (Vec<Segment>, usize) = (Vec::new(), 0);
    let (mut run, mut run_fill) = (String::new(), true);
    for c in text.chars() {
        let fill_here = at < filled;
        if fill_here != run_fill && !run.is_empty() {
            let style = if run_fill { fill } else { rest };
            out.push(Segment::new(std::mem::take(&mut run), Some(style.clone())));
        }
        run_fill = fill_here;
        run.push(c);
        at += rich::cells::cell_len(c.encode_utf8(&mut [0; 4]));
    }
    if !run.is_empty() {
        let style = if run_fill { fill } else { rest };
        out.push(Segment::new(run, Some(style.clone())));
    }
    out
}

impl StatusBar {
    /// `segments` as shown now, the empty ones left out.
    fn read(console: &Console, segments: &[StatusSegment]) -> Vec<Shown> {
        segments
            .iter()
            .enumerate()
            .filter(|(_, segment)| segment.when.as_ref().is_none_or(|shown| shown()))
            .filter_map(|(at, segment)| {
                let markup = (segment.markup)();
                let name = (segment.style)();
                if let Some((fraction, width)) = &segment.gauge {
                    let fill = match name.as_str() {
                        "status_bar.gauge" => theme_style(console, &name, "black on green"),
                        _ => theme_style(console, &name, &name),
                    };
                    let rest =
                        theme_style(console, "status_bar.gauge.rest", "white on bright_black");
                    let cells = gauge_cells(&markup, fraction(), *width, &fill, &rest);
                    return Some(Shown {
                        at,
                        markup,
                        style: fill,
                        cells: Some(cells),
                    });
                }
                if markup.is_empty() {
                    return None;
                }
                let style = theme_style(console, &name, &name);
                Some(Shown {
                    at,
                    markup,
                    style,
                    cells: None,
                })
            })
            .collect()
    }

    /// A group's cells: each segment on its style, with the caps. The left
    /// group closes each segment; the right one opens each.
    fn group(&self, console: &Console, shown: &[Shown], left: bool) -> Vec<Segment> {
        self.group_at(console, shown, left).0
    }

    /// [`group`](Self::group), with where each segment's own cells are in
    /// it (caps left out): its place in the group, its first column and
    /// the column after it.
    fn group_at(
        &self,
        console: &Console,
        shown: &[Shown],
        left: bool,
    ) -> (Vec<Segment>, Vec<(usize, usize, usize)>) {
        let mut spans = Vec::new();
        let glyphs = self.caps.glyphs();
        let rounded = self.caps == Caps::Rounded;
        let bg = |i: usize| shown.get(i).and_then(|s| s.style.bgcolor().cloned());
        let cap = |glyph: &str, fg: Option<rich::Color>, bg: Option<rich::Color>| {
            Segment::new(glyph, Some(Style::from_color(fg, bg)))
        };
        let mut out = Vec::new();
        for (i, segment) in shown.iter().enumerate() {
            let own = bg(i);
            if let (Some((open, _)), Some(own)) = (glyphs, own.clone()) {
                // Before the left group (rounded), and before each segment
                // of the right group, on the one before it.
                if left && i == 0 && rounded {
                    out.push(cap(open, Some(own), None));
                } else if !left {
                    let before = if i == 0 { None } else { bg(i - 1) };
                    out.push(cap(open, Some(own), before));
                }
            }
            let start = cells_of(&out);
            if let Some(cells) = &segment.cells {
                out.extend(cells.iter().cloned());
            } else {
                let width = crate::widget::markup_width(&segment.markup);
                let line = crate::widget::markup_line(console, &segment.markup, width);
                out.extend(line.into_iter().map(|piece| {
                    let style = match &piece.style {
                        Some(own) => segment.style.combine(own),
                        None => segment.style.clone(),
                    };
                    Segment::new(piece.text, Some(style))
                }));
            }
            spans.push((segment.at, start, cells_of(&out)));
            if let (Some((_, close)), Some(own)) = (glyphs, own) {
                // After each segment of the left group, on the next; after
                // the right group (rounded).
                let last = i + 1 == shown.len();
                if left {
                    out.push(cap(close, Some(own), bg(i + 1)));
                } else if last && rounded {
                    out.push(cap(close, Some(own), None));
                }
            }
        }
        (out, spans)
    }
}

/// Where cells `start..end` of a line went once [`cut_start`] cut it to
/// `width` cells (the line was `used` cells): its first `used - (width -
/// 1)` cells dropped for a `…`. `None` when they were dropped.
fn shifted_start(start: usize, end: usize, used: usize, width: usize) -> Option<(usize, usize)> {
    if used <= width {
        return Some((start, end));
    }
    let dropped = used - width.saturating_sub(1);
    (end > dropped).then(|| (start.saturating_sub(dropped) + 1, end - dropped + 1))
}

/// `line` cut to `width` cells, with `…` where it was cut.
fn cut_end(line: Vec<Segment>, width: usize) -> Vec<Segment> {
    let used: usize = line.iter().map(Segment::cell_length).sum();
    if used <= width {
        return line;
    }
    if width == 0 {
        return Vec::new();
    }
    let mut out = Segment::adjust_line_length(&line, width - 1, None);
    let style = out.last().and_then(|s| s.style.clone());
    out.push(Segment::new("…", style));
    out
}

/// `line` cut to its last `width` cells, with `…` where it was cut, in
/// the style of the first cell kept.
pub(crate) fn cut_start(line: Vec<Segment>, width: usize) -> Vec<Segment> {
    let used: usize = line.iter().map(Segment::cell_length).sum();
    if used <= width {
        return line;
    }
    if width == 0 {
        return Vec::new();
    }
    let mut skip = used - (width - 1);
    let mut kept = Vec::new();
    for segment in line {
        if skip == 0 {
            kept.push(segment);
            continue;
        }
        let cells = segment.cell_length();
        if cells <= skip {
            skip -= cells;
            continue;
        }
        let mut text = String::new();
        let mut dropped = 0;
        for c in segment.text.chars() {
            if dropped < skip {
                dropped += rich::cells::cell_len(c.encode_utf8(&mut [0; 4]));
                continue;
            }
            text.push(c);
        }
        // Half of a wide character was dropped: a space keeps the width.
        let pad = " ".repeat(dropped - skip);
        skip = 0;
        kept.push(Segment::new(pad + &text, segment.style));
    }
    let style = kept.first().and_then(|s| s.style.clone());
    let mut out = vec![Segment::new("…", style)];
    out.extend(kept);
    out
}

fn cells_of(line: &[Segment]) -> usize {
    line.iter().map(Segment::cell_length).sum()
}

impl Widget for StatusBar {
    fn name(&self) -> &'static str {
        "status_bar"
    }

    fn measure(&mut self, cx: &MeasureCx, axis: Axis, width: u16, _height: u16) -> u16 {
        match axis {
            Axis::Vertical => 1,
            Axis::Horizontal => {
                let console = cx.console();
                let left = self.group(console, &StatusBar::read(console, &self.left), true);
                let right = self.group(console, &StatusBar::read(console, &self.right), false);
                let wanted = (cells_of(&left) + cells_of(&right)).min(u16::MAX as usize) as u16;
                if width == 0 {
                    wanted
                } else {
                    wanted.min(width)
                }
            }
        }
    }

    fn draw(&mut self, cx: &mut DrawCx, canvas: &mut Canvas) {
        let console = cx.console();
        let width = canvas.width() as usize;
        let (left, left_at) = self.group_at(console, &StatusBar::read(console, &self.left), true);
        let (right, right_at) =
            self.group_at(console, &StatusBar::read(console, &self.right), false);
        let right_used = cells_of(&right);
        let right = cut_start(right, width);
        let room = width - cells_of(&right);
        self.hits.clear();
        for (at, start, end) in left_at {
            if self.left[at].click.is_some() && start < room {
                self.hits.push((start, end.min(room), true, at));
            }
        }
        for (at, start, end) in right_at {
            if self.right[at].click.is_some()
                && let Some((start, end)) = shifted_start(start, end, right_used, width)
            {
                self.hits.push((room + start, room + end, false, at));
            }
        }
        let mut line = cut_end(left, room);
        let gap = room - cells_of(&line);
        if gap > 0 {
            line.push(Segment::new(" ".repeat(gap), None));
        }
        line.extend(right);
        canvas.lines(&[line]);
    }

    fn event(&mut self, cx: &mut EventCx, event: &WidgetEvent) -> Used {
        let hit = click_hit(event, |column| {
            self.hits
                .iter()
                .find(|&&(start, end, _, _)| (start..end).contains(&(column as usize)))
                .map(|&(_, _, left, at)| (left, at))
        });
        let Some(((left, at), up)) = hit else {
            return Used::No;
        };
        if up {
            let group = if left {
                &mut self.left
            } else {
                &mut self.right
            };
            if let Some(click) = group.get_mut(at).and_then(|s| s.click.as_mut()) {
                click(cx.app());
            }
        }
        Used::Yes
    }
}

/// For a left press or release: what `find` finds under it, from the
/// column, with whether it was the release.
fn click_hit<T>(event: &WidgetEvent, find: impl FnOnce(u16) -> Option<T>) -> Option<(T, bool)> {
    let WidgetEvent::Mouse(mouse) = event else {
        return None;
    };
    let up = match mouse.kind {
        MouseKind::Down(MouseButton::Left) => false,
        MouseKind::Up(MouseButton::Left) => true,
        _ => return None,
    };
    find(mouse.column).map(|found| (found, up))
}

type Select = Box<dyn FnMut(usize, &mut crate::app::Ctx)>;

/// What a [`StatusSegment`] runs when it is clicked.
type OnClick = Box<dyn FnMut(&mut crate::app::Ctx)>;

/// Give a [`breadcrumb`] `select`, run with a part's index when it is
/// clicked ([`Node::on_select`]); on another node, `select` back.
pub(crate) fn crumb_select(node: &Node, select: Select) -> Option<Select> {
    let mut select = Some(select);
    node.widget_mut(|crumb: &mut Breadcrumb| crumb.select = select.take());
    select
}

/// A [`breadcrumb`]'s widget.
struct Breadcrumb {
    parts: Box<dyn Fn() -> Vec<String>>,
    separator: String,
    after: Option<Box<dyn Fn() -> String>>,
    /// Run with a part's index when it is clicked ([`Node::on_select`]).
    select: Option<Select>,
    /// Where each part was last drawn: its index, its first column and the
    /// column after it.
    hits: Vec<(usize, usize, usize)>,
}

/// A trail of parts as a one-row header: the parts (where you are last)
/// joined by a separator (` › ` by default; [`Node::crumb_separator`]),
/// the last part in the theme's `breadcrumb.last` style (bold by
/// default), the others in `breadcrumb` and the separators in
/// `breadcrumb.separator`. When it does not fit, it loses its start, with
/// `…` where it was cut, so where you are stays in view. A click on a part
/// runs [`on_select`](Node::on_select) with its index (0 the first), to go
/// back up a path or a wizard's steps. `parts` may read
/// signals; an empty part shows nothing, so a leading empty part puts a
/// separator first (a path's root). [`Node::crumb_suffix`] adds markup
/// after the trail that is never cut (a filter, a count). It knows
/// nothing of what the parts are: a file path is one with
/// `files::path_crumb` (the `files` feature), a tree's ancestors or a
/// wizard's steps are others.
///
/// ```
/// use intuituive::prelude::*;
/// use intuituive::widgets::breadcrumb;
///
/// let shown = |width| {
///     let app = App::new(|| {
///         let at = signal(vec!["Settings".to_string(), "Display".into(), "Colours".into()]);
///         breadcrumb(move || at.get()).crumb_suffix(|| " (3)".into())
///     });
///     let mut driver = app.driver(width, 1);
///     driver.settle();
///     driver.screen().plain()[0].trim_end().to_string()
/// };
/// assert_eq!(shown(40), "Settings › Display › Colours (3)");
/// assert_eq!(shown(16), "…y › Colours (3)");
/// ```
pub fn breadcrumb(parts: impl Fn() -> Vec<String> + 'static) -> Node {
    let mut node = crate::widget::widget(Breadcrumb {
        parts: Box::new(parts),
        separator: " › ".into(),
        after: None,
        select: None,
        hits: Vec::new(),
    });
    node.size = Size::Fixed(1);
    node
}

impl Node {
    /// For a [`breadcrumb`]: the text between its parts (` › ` by
    /// default; `/` for a path). Ignored on other nodes.
    pub fn crumb_separator(self, separator: &str) -> Node {
        let separator = separator.to_string();
        self.widget_mut(|crumb: &mut Breadcrumb| crumb.separator = separator);
        self
    }

    /// For a [`breadcrumb`]: console markup after the trail (which may read
    /// signals), kept whole while the trail is cut. Ignored on other nodes.
    pub fn crumb_suffix(self, markup: impl Fn() -> String + 'static) -> Node {
        self.widget_mut(|crumb: &mut Breadcrumb| crumb.after = Some(Box::new(markup)));
        self
    }
}

impl Breadcrumb {
    fn line(&self, console: &Console) -> (Vec<Segment>, Vec<Segment>) {
        let (line, after, _) = self.line_at(console);
        (line, after)
    }

    /// [`line`](Self::line), with where each part is in the trail: its
    /// index, its first column and the column after it.
    #[allow(clippy::type_complexity)]
    fn line_at(
        &self,
        console: &Console,
    ) -> (Vec<Segment>, Vec<Segment>, Vec<(usize, usize, usize)>) {
        let mut spans = Vec::new();
        let parts = (self.parts)();
        let base = theme_style(console, "breadcrumb", "");
        let last = theme_style(console, "breadcrumb.last", "bold");
        let sep = theme_style(console, "breadcrumb.separator", "");
        let mut line = Vec::new();
        let count = parts.len();
        for (i, part) in parts.into_iter().enumerate() {
            if i > 0 {
                line.push(Segment::new(self.separator.clone(), Some(sep.clone())));
            }
            if part.is_empty() {
                continue;
            }
            let style = if i + 1 == count { &last } else { &base };
            let start = cells_of(&line);
            line.push(Segment::new(part, Some(style.clone())));
            spans.push((i, start, cells_of(&line)));
        }
        let after = match &self.after {
            Some(after) => {
                let markup = after();
                let width = crate::widget::markup_width(&markup);
                crate::widget::markup_line(console, &markup, width)
            }
            None => Vec::new(),
        };
        (line, after, spans)
    }
}

impl Widget for Breadcrumb {
    fn name(&self) -> &'static str {
        "breadcrumb"
    }

    fn measure(&mut self, cx: &MeasureCx, axis: Axis, width: u16, _height: u16) -> u16 {
        match axis {
            Axis::Vertical => 1,
            Axis::Horizontal => {
                let (line, after) = self.line(cx.console());
                let wanted = (cells_of(&line) + cells_of(&after)).min(u16::MAX as usize) as u16;
                if width == 0 {
                    wanted
                } else {
                    wanted.min(width)
                }
            }
        }
    }

    fn draw(&mut self, cx: &mut DrawCx, canvas: &mut Canvas) {
        let width = canvas.width() as usize;
        let (line, after, spans) = self.line_at(cx.console());
        let after = cut_end(after, width);
        let (used, room) = (cells_of(&line), width - cells_of(&after));
        let mut line = cut_start(line, room);
        self.hits = spans
            .into_iter()
            .filter_map(|(i, start, end)| {
                shifted_start(start, end, used, room).map(|(start, end)| (i, start, end))
            })
            .collect();
        line.extend(after);
        canvas.lines(&[line]);
    }

    fn event(&mut self, cx: &mut EventCx, event: &WidgetEvent) -> Used {
        if self.select.is_none() {
            return Used::No;
        }
        let hit = click_hit(event, |column| {
            let column = column as usize;
            self.hits
                .iter()
                .find(|&&(_, start, end)| (start..end).contains(&column))
                .map(|&(i, _, _)| i)
        });
        let Some((i, up)) = hit else {
            return Used::No;
        };
        if up && let Some(select) = &mut self.select {
            select(i, cx.app());
        }
        Used::Yes
    }
}

/// A [`key_hints`]'s widget.
struct KeyHints {
    hints: Signal<crate::reactive::Hints>,
    options: KeyHintsOptions,
}

/// The footer's hints signal: the app's, made by the first footer.
fn hints_signal(what: &str) -> Signal<crate::reactive::Hints> {
    let runtime = Runtime::current_for(what);
    match runtime.hints.get() {
        Some(hints) => hints,
        None => {
            let hints = crate::reactive::signal(Vec::new()).untraced();
            runtime.hints.set(Some(hints));
            hints
        }
    }
}

/// A footer of the keys that work now: each described binding
/// ([`bind`](Node::bind)) of the focused node and its ancestors, innermost
/// first, as `key description`, in the theme's `key_hints.key` (bold by
/// default) and `key_hints.desc` (dim) styles, `·` apart in
/// `key_hints.separator`. It follows the focus, and a pop-up's keys while
/// one is open. Hints that do not fit are left out, whole: Bubbles'
/// `help`, Textual's `Footer`. [`key_hints_with`] shows them in other
/// ways.
///
/// ```
/// use intuituive::prelude::*;
/// use intuituive::widgets::key_hints;
///
/// let app = App::new(|| {
///     column([
///         label("files").bind("d", "trash", |_| {}).autofocus(),
///         key_hints(),
///     ])
///     .bind("q", "quit", |cx| cx.quit())
/// });
/// let mut driver = app.driver(30, 2);
/// driver.settle();
/// assert_eq!(driver.screen().plain()[1].trim_end(), "d trash · q quit");
/// ```
pub fn key_hints() -> Node {
    let hints = hints_signal("key_hints()");
    let mut node = crate::widget::widget(KeyHints {
        hints,
        options: KeyHintsOptions::new(),
    });
    node.size = Size::Fixed(1);
    node
}

/// A [`key_hints`] footer shown as `options` say: each hint's text
/// (`Stage [⏎]`), keys said with symbols or in vim's notation, the
/// bindings that do not apply now greyed rather than left out, another
/// separator, and a "more" that expands it onto several rows. One row
/// tall, or as tall as its hints while expanded.
///
/// ```
/// use intuituive::prelude::*;
/// use intuituive::widgets::{key_hints_with, KeyHintsOptions};
///
/// let app = App::new(|| {
///     let more = signal(false);
///     column([
///         key_hints_with(KeyHintsOptions::new().more(more, "more [.]")).auto(),
///         label("files")
///             .bind("a", "Add", |_| {})
///             .bind("b", "Branch", |_| {})
///             .bind("c", "Commit", |_| {})
///             .autofocus(),
///     ])
///     .bind("period", "More", move |_| more.update(|on| *on = !*on))
/// });
/// let mut driver = app.driver(20, 4);
/// driver.settle();
/// assert_eq!(driver.screen().plain()[0].trim_end(), "a Add · more [.]");
/// driver.press("period");
/// let rows = driver.screen().plain();
/// assert_eq!(rows[0].trim_end(), "a Add · b Branch");
/// assert_eq!(rows[1].trim_end(), "c Commit · . More");
/// ```
pub fn key_hints_with(options: KeyHintsOptions) -> Node {
    let hints = hints_signal("key_hints_with()");
    let expands = options.more.is_some();
    let mut node = crate::widget::widget(KeyHints { hints, options });
    node.size = if expands { Size::Auto } else { Size::Fixed(1) };
    node
}

/// What a part of a hint is drawn as.
#[derive(Clone, Copy)]
enum HintPart {
    Key,
    Desc,
    /// A hint in its own format, whole.
    Hint,
    Disabled,
    Separator,
    /// Between a key and its description, unstyled.
    Space,
}

/// A hint's parts and its cells.
/// A hint's parts, its width in cells and its priority for the row.
type HintPieces = (Vec<(String, HintPart)>, usize, u8);

impl KeyHints {
    /// Each hint's parts, in order.
    fn pieces(&self) -> Vec<HintPieces> {
        let options = &self.options;
        self.hints.with(|hints| {
            hints
                .iter()
                .filter(|hint| options.disabled || !hint.disabled)
                .map(|hint| {
                    let keys = options.say(&hint.keys);
                    let keys = match &options.keys_as {
                        Some(say) => say(&keys),
                        None => keys,
                    };
                    let priority = options
                        .priority
                        .as_ref()
                        .map_or(0, |priority| priority(&hint.description));
                    let parts = match (&options.format, hint.disabled) {
                        (Some(format), disabled) => {
                            let part = if disabled {
                                HintPart::Disabled
                            } else {
                                HintPart::Hint
                            };
                            vec![(format(&keys, &hint.description), part)]
                        }
                        (None, true) => {
                            vec![(format!("{keys} {}", hint.description), HintPart::Disabled)]
                        }
                        (None, false) => vec![
                            (keys, HintPart::Key),
                            (" ".to_string(), HintPart::Space),
                            (hint.description.clone(), HintPart::Desc),
                        ],
                    };
                    let cells = parts
                        .iter()
                        .map(|(text, _)| rich::cells::cell_len(text))
                        .sum();
                    (parts, cells, priority)
                })
                .filter(|(_, _, priority)| options.priority.is_none() || *priority != u8::MAX)
                .collect()
        })
    }

    /// The rows the hints take in `width` cells: one, or as many as they
    /// need while expanded.
    fn rows(&self, width: usize) -> Vec<Vec<(String, HintPart)>> {
        let separator = self
            .options
            .separator
            .as_deref()
            .unwrap_or(" · ")
            .to_string();
        let between = rich::cells::cell_len(&separator);
        let pieces = self.pieces();
        let expanded = self
            .options
            .more
            .as_ref()
            .map(|(on, label)| (on.get(), label.clone()));
        let mut rows: Vec<Vec<(String, HintPart)>> = vec![Vec::new()];
        let mut used = 0;
        let place = |row: &mut Vec<(String, HintPart)>,
                     used: &mut usize,
                     parts: &[(String, HintPart)],
                     cells: usize| {
            if !row.is_empty() {
                row.push((separator.clone(), HintPart::Separator));
                *used += between;
            }
            row.extend(parts.iter().cloned());
            *used += cells;
        };
        if let Some((true, _)) = expanded {
            for (parts, cells, _) in &pieces {
                let row = rows.last_mut().expect("a row");
                let gap = if row.is_empty() { 0 } else { between };
                if !row.is_empty() && used + gap + cells > width {
                    rows.push(Vec::new());
                    used = 0;
                }
                let row = rows.last_mut().expect("a row");
                place(row, &mut used, parts, *cells);
            }
            return rows;
        }
        let total: usize = pieces.iter().map(|(_, cells, _)| cells).sum::<usize>()
            + between * pieces.len().saturating_sub(1);
        // Room kept for "more" when they do not all fit.
        let more = match &expanded {
            Some((false, label)) if total > width => Some(label.clone()),
            _ => None,
        };
        let room = match &more {
            Some(label) => width.saturating_sub(rich::cells::cell_len(label) + between),
            None => width,
        };
        let row = &mut rows[0];
        // With priorities and too little room, the room goes to the lowest
        // numbers first; those that got it are shown in their order.
        let kept: Option<Vec<bool>> =
            (self.options.priority.is_some() && total > room).then(|| {
                let mut order: Vec<usize> = (0..pieces.len()).collect();
                order.sort_by_key(|&i| (pieces[i].2, i));
                let mut kept = vec![false; pieces.len()];
                let mut taken = 0;
                for i in order {
                    let gap = if taken == 0 { 0 } else { between };
                    if taken + gap + pieces[i].1 > room {
                        break;
                    }
                    taken += gap + pieces[i].1;
                    kept[i] = true;
                }
                kept
            });
        for (i, (parts, cells, _)) in pieces.iter().enumerate() {
            match &kept {
                Some(kept) if !kept[i] => continue,
                Some(_) => {}
                None => {
                    let gap = if row.is_empty() { 0 } else { between };
                    if used + gap + cells > room {
                        break;
                    }
                }
            }
            place(row, &mut used, parts, *cells);
        }
        if let Some(label) = more {
            place(row, &mut used, &[(label.clone(), HintPart::Separator)], 0);
        }
        rows
    }
}

impl Widget for KeyHints {
    fn name(&self) -> &'static str {
        "key_hints"
    }

    fn measure(&mut self, _cx: &MeasureCx, axis: Axis, width: u16, _height: u16) -> u16 {
        match axis {
            Axis::Vertical => self.rows(width.max(1) as usize).len() as u16,
            Axis::Horizontal => width,
        }
    }

    fn draw(&mut self, cx: &mut DrawCx, canvas: &mut Canvas) {
        let key = cx.style("key_hints.key", "bold");
        let desc = cx.style("key_hints.desc", "dim");
        let hint = cx.style("key_hints.hint", "");
        let disabled = cx.style("key_hints.disabled", "bright_black");
        let sep = cx.style("key_hints.separator", "dim");
        let lines: Vec<Vec<Segment>> = self
            .rows(canvas.width() as usize)
            .into_iter()
            .map(|row| {
                row.into_iter()
                    .map(|(text, part)| {
                        let style = match part {
                            HintPart::Space => return Segment::new(text, None),
                            HintPart::Key => &key,
                            HintPart::Desc => &desc,
                            HintPart::Hint => &hint,
                            HintPart::Disabled => &disabled,
                            HintPart::Separator => &sep,
                        };
                        Segment::new(text, (!style.is_null()).then(|| style.clone()))
                    })
                    .collect()
            })
            .collect();
        canvas.lines(&lines);
    }
}

/// A row of cells sized by percentages, as ratatui's one-row `Table` lays
/// out its header: each `(percent, node)` a share of the width, with
/// ratatui's solver ([`Solver::Ratatui`](crate::Solver::Ratatui)) and a
/// cell of space between them (ratatui's `column_spacing`; change it with
/// [`gap`](Node::gap)), one row tall. Text in a cell is cut at its edge,
/// with no `…`, as in [`cell`](crate::widgets::cell): scope-tui's header.
/// With the `ratatui-layout` feature.
///
/// ```
/// use intuituive::prelude::*;
/// use intuituive::widgets::cells;
///
/// let app = App::new(|| {
///     cells([
///         (50, label("[bold]oscilloscope::scope-tui")),
///         (25, text!("60fps")),
///         (25, label("|>")),
///     ])
/// });
/// let mut driver = app.driver(21, 1);
/// driver.settle();
/// assert_eq!(driver.screen().plain()[0].trim_end(), "oscillosc 60fps |>");
/// ```
#[cfg_attr(docsrs, doc(cfg(feature = "ratatui-layout")))]
#[cfg(feature = "ratatui-layout")]
pub fn cells(cells: impl IntoIterator<Item = (u16, Node)>) -> Node {
    let children: Vec<Node> = cells
        .into_iter()
        .map(|(percent, node)| {
            node.no_wrap()
                .overflow(rich::Overflow::Crop)
                .percent(percent)
        })
        .collect();
    row(children)
        .solver(crate::solver::Solver::Ratatui)
        .gap(1)
        .fixed(1)
}

/// Rendered lines, from a console, a width and a height.
type Render = Box<dyn Fn(&Console, u16, u16) -> Vec<Vec<Segment>>>;

/// When a [`live`] node last drew, at what size, and the lines.
type Drawn = (Duration, (u16, u16), Vec<Vec<Segment>>);

/// A [`live`] node's widget.
struct Live {
    render: Render,
    /// The shortest time between two draws.
    every: Duration,
    /// When it last drew, at what size, and the lines.
    last: Option<Drawn>,
    /// A draw is due, waited for on the app's clock.
    waiting: bool,
    /// Bumped when the wait is over: the node reads it, so it draws again.
    wake: Signal<u64>,
}

/// A [`renderable`](crate::renderable) that draws at most `fps_cap` times
/// a second, on the app's clock: a plot fed by a fast source (a sound
/// card's buffers, a sensor) draws at the cap, and the changes between are
/// dropped, the next draw showing the newest. A change within the cap
/// waits for its time, so the last one is always shown. `make` may read
/// signals. A cap of 0 draws on every change, as a renderable does.
///
/// ```
/// use intuituive::prelude::*;
/// use intuituive::widgets::live;
/// use std::time::Duration;
///
/// use std::cell::Cell;
/// use std::rc::Rc;
///
/// let made = Rc::new(Cell::new(0));
/// let count = made.clone();
/// let app = App::new(move || {
///     let sample = signal(0);
///     // A source writing a hundred times a second, drawn ten.
///     every(Duration::from_millis(10), move |_| sample.update(|s| *s += 1));
///     live(10, move || {
///         count.set(count.get() + 1);
///         format!("sample {}", sample.get())
///     })
/// });
/// let mut driver = app.driver(12, 1);
/// driver.advance(Duration::from_millis(1000));
/// assert_eq!(driver.screen().plain()[0].trim_end(), "sample 100");
/// assert!(made.get() <= 12, "drawn {} times", made.get());
/// ```
pub fn live<R: Renderable + 'static>(fps_cap: u32, make: impl Fn() -> R + 'static) -> Node {
    let render = move |console: &Console, width: u16, height: u16| {
        let options = console.options().update_width(width.max(1) as usize);
        let options = if height == 0 {
            options
        } else {
            options.update_height(height as usize)
        };
        console.render_lines(&make(), &options, false)
    };
    if fps_cap == 0 {
        return leaf(render).what("live");
    }
    crate::widget::widget(Live {
        render: Box::new(render),
        every: Duration::from_secs(1) / fps_cap,
        last: None,
        waiting: false,
        wake: crate::reactive::signal(0u64).untraced(),
    })
}

impl Widget for Live {
    fn name(&self) -> &'static str {
        "live"
    }

    fn measure(&mut self, cx: &MeasureCx, axis: Axis, width: u16, height: u16) -> u16 {
        let lines = (self.render)(cx.console(), width.max(1), 0);
        match axis {
            Axis::Vertical => lines.len().min(u16::MAX as usize) as u16,
            Axis::Horizontal => {
                let widest = lines.iter().map(|l| cells_of(l)).max().unwrap_or(0) as u16;
                let _ = height;
                widest.min(width.max(1))
            }
        }
    }

    fn draw(&mut self, cx: &mut DrawCx, canvas: &mut Canvas) {
        let now = cx.now();
        // Read, so the end of a wait draws it again.
        self.wake.get();
        let size = (canvas.width(), canvas.height());
        let early = match &self.last {
            Some((at, drawn, _)) if *drawn == size => {
                let next = *at + self.every;
                (now < next).then_some(next - now)
            }
            _ => None,
        };
        match early {
            // Too soon: what it showed stays, and it draws at its time.
            // Until then it reads only the wake, so the changes between
            // are dropped.
            Some(wait) => {
                if !self.waiting {
                    self.waiting = true;
                    let wake = self.wake;
                    crate::app::after(wait, move |_| wake.update(|n| *n += 1));
                }
            }
            None => {
                let lines = (self.render)(cx.console(), size.0, size.1);
                self.last = Some((now, size, lines));
                self.waiting = false;
            }
        }
        if let Some((_, _, lines)) = &self.last {
            canvas.lines(lines);
        }
    }
}
