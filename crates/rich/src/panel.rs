//! Panels — a box drawn around a renderable.
//!
//! Port of upstream `rich/panel.py`. A [`Panel`] frames a child renderable with
//! a box border, inner padding, and an optional centered title.
//!
//! Slice scope: title + subtitle (with alignment), box + border style +
//! padding, `expand` (and [`Panel::fit`]) and a fixed `width`.

use crate::align::HorizontalAlign;
use crate::r#box::{Box as BoxSet, ROUNDED};
use crate::console::{Console, ConsoleOptions};
use crate::measure::Measurement;
use crate::padding::join_rows;
use crate::protocol::Renderable;
use crate::segment::Segment;
use crate::style::{Style, StyleType};
use crate::text::{DEFAULT_TAB_SIZE, Text};

/// A bordered box around a renderable. Mirrors `rich.panel.Panel`.
///
/// From upstream's "Panel" page: a panel with a title and a subtitle, fitted
/// to its content.
///
/// ```
/// use rich::{Console, Panel, Text};
///
/// let panel = Panel::fit(Box::new(Text::from_markup("Hello, [red]World!").unwrap()))
///     .title("Welcome")
///     .subtitle("Thank you");
/// let console = Console::builder().width(40).build();
/// let text = console.export_text(|c| c.print(&panel));
/// assert_eq!(text.lines().nth(1), Some("│ Hello, World! │"));
/// assert!(text.starts_with("╭"));
/// ```
pub struct Panel {
    child: Box<dyn Renderable>,
    box_set: BoxSet,
    title: Option<String>,
    /// A literal title (upstream `Panel(title=Text(…))`), in place of `title`.
    title_value: Option<Text>,
    title_align: HorizontalAlign,
    subtitle: Option<String>,
    /// A literal subtitle (upstream `Panel(subtitle=Text(…))`).
    subtitle_value: Option<Text>,
    subtitle_align: HorizontalAlign,
    /// `None` takes the console's `safe_box` (upstream `safe_box`).
    safe_box: Option<bool>,
    padding: (usize, usize, usize, usize),
    border_style: StyleType,
    style: StyleType,
    expand: bool,
    width: Option<usize>,
    height: Option<usize>,
    highlight: bool,
}

impl std::fmt::Debug for Panel {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Panel")
            .field("box_set", &self.box_set)
            .field("title", &self.title)
            .field("title_value", &self.title_value)
            .field("title_align", &self.title_align)
            .field("subtitle", &self.subtitle)
            .field("subtitle_value", &self.subtitle_value)
            .field("subtitle_align", &self.subtitle_align)
            .field("safe_box", &self.safe_box)
            .field("padding", &self.padding)
            .field("border_style", &self.border_style)
            .field("style", &self.style)
            .field("expand", &self.expand)
            .field("width", &self.width)
            .field("height", &self.height)
            .field("highlight", &self.highlight)
            .finish_non_exhaustive()
    }
}

impl Panel {
    /// A panel around `child` with default box (`ROUNDED`) and padding `(0,1)`.
    pub fn new(child: Box<dyn Renderable>) -> Self {
        Panel {
            child,
            box_set: ROUNDED,
            title: None,
            title_value: None,
            title_align: HorizontalAlign::Center,
            subtitle: None,
            subtitle_value: None,
            subtitle_align: HorizontalAlign::Center,
            safe_box: None,
            padding: (0, 1, 0, 1),
            border_style: StyleType::Style(Style::new()),
            style: StyleType::Style(Style::new()),
            expand: true,
            width: None,
            height: None,
            highlight: false,
        }
    }

    /// A panel that fits its content rather than expanding to the available
    /// width. Port of `Panel.fit` (`expand=False`).
    pub fn fit(child: Box<dyn Renderable>) -> Self {
        Panel::new(child).expand(false)
    }

    /// Expand to the full available width (upstream `expand`, default on), or
    /// fit the measured width of the content and title.
    pub fn expand(mut self, expand: bool) -> Self {
        self.expand = expand;
        self
    }

    /// A fixed width for the whole panel, borders included (upstream `width`),
    /// capped at the available width.
    pub fn width(mut self, width: usize) -> Self {
        self.width = Some(width);
        self
    }

    /// Set a title (drawn into the top border, centered by default).
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Set a literal [`Text`] title (upstream `Panel(title=Text(…))`): no
    /// markup is parsed. Replaces a [`title`](Self::title).
    pub fn title_as_text(mut self, title: Text) -> Self {
        self.title_value = Some(title);
        self
    }

    /// Set the title alignment within the top border.
    pub fn title_align(mut self, align: HorizontalAlign) -> Self {
        self.title_align = align;
        self
    }

    /// Set a subtitle (drawn into the bottom border, centered by default).
    pub fn subtitle(mut self, subtitle: impl Into<String>) -> Self {
        self.subtitle = Some(subtitle.into());
        self
    }

    /// Set a literal [`Text`] subtitle (upstream `Panel(subtitle=Text(…))`):
    /// no markup is parsed. Replaces a [`subtitle`](Self::subtitle).
    pub fn subtitle_as_text(mut self, subtitle: Text) -> Self {
        self.subtitle_value = Some(subtitle);
        self
    }

    /// Whether to substitute boxes a legacy Windows console cannot draw
    /// (upstream `safe_box`; `None`, the default, takes the console's).
    pub fn safe_box(mut self, safe_box: Option<bool>) -> Self {
        self.safe_box = safe_box;
        self
    }

    /// Set the subtitle alignment within the bottom border.
    pub fn subtitle_align(mut self, align: HorizontalAlign) -> Self {
        self.subtitle_align = align;
        self
    }

    /// Choose the box-drawing set.
    pub fn box_set(mut self, box_set: BoxSet) -> Self {
        self.box_set = box_set;
        self
    }

    /// Set the inner padding `(top, right, bottom, left)`.
    pub fn padding(mut self, padding: (usize, usize, usize, usize)) -> Self {
        self.padding = padding;
        self
    }

    /// Highlight strings rendered inside the panel (upstream
    /// `Panel(highlight=…)`, default off). Passed to the child as
    /// [`ConsoleOptions::highlight`].
    pub fn highlight(mut self, highlight: bool) -> Self {
        self.highlight = highlight;
        self
    }

    /// Set the border style: a [`Style`], or a theme name / definition.
    /// It is combined over [`style`](Self::style).
    pub fn border_style(mut self, style: impl Into<StyleType>) -> Self {
        self.border_style = style.into();
        self
    }

    /// The style of the whole panel, border and contents (upstream `style`,
    /// default none): the background under the padded child, and beneath the
    /// border style.
    pub fn style(mut self, style: impl Into<StyleType>) -> Self {
        self.style = style.into();
        self
    }

    /// A fixed height for the whole panel, borders included (upstream
    /// `height`); else the options' height, else the content's.
    pub fn height(mut self, height: usize) -> Self {
        self.height = Some(height);
        self
    }

    /// Build a top/bottom border. Port of `Panel._title`, `_subtitle` and
    /// `align_text`: markup is styled before its visible cell width is measured.
    #[allow(clippy::too_many_arguments)]
    fn border_line(
        &self,
        console: &Console,
        border: &Style,
        inner_width: usize,
        corners: (char, char, char),
        label: Option<Text>,
        align: HorizontalAlign,
    ) -> Vec<Segment> {
        let (left_corner, fill_char, right_corner) = corners;
        let border_style = Some(border.clone());
        let Some(mut label) = label.filter(|_| inner_width > 2) else {
            return vec![Segment::new(
                format!(
                    "{left_corner}{}{right_corner}",
                    fill_char.to_string().repeat(inner_width)
                ),
                border_style,
            )];
        };

        // `title_text.stylize_before(border_style)`, then `align_text`'s
        // `text.stylize(text.style)` for a title with its own base style.
        if label.base_style().is_null_style() {
            label.set_base_style(border.clone());
        } else {
            let own = console.get_style(label.base_style()).unwrap_or_default();
            let len = label.plain().len();
            label.stylize_before(border.clone(), 0, len);
            label.stylize(own, 0, len);
        }
        let label_width = inner_width - 2;
        label.truncate(label_width, None, false);

        let fill = label_width.saturating_sub(label.cell_len());
        let (left, right) = match align {
            HorizontalAlign::Center => (fill / 2, fill - fill / 2),
            HorizontalAlign::Left => (0, fill),
            HorizontalAlign::Right => (fill, 0),
        };
        let mut text =
            Text::styled(fill_char.to_string().repeat(left), border.clone()).append_text(&label);
        text.append(
            &fill_char.to_string().repeat(right),
            Some(border.clone().into()),
        );
        let mut segments = vec![Segment::new(
            format!("{left_corner}{fill_char}"),
            border_style.clone(),
        )];
        segments.extend(text.render(console.theme(), console.base_style()));
        segments.push(Segment::new(
            format!("{fill_char}{right_corner}"),
            border_style,
        ));
        segments
    }
}

/// The title/subtitle `Text`: port of `Panel._title` / `_subtitle`.
/// Text.from_markup expands emoji independently of the console's emoji flag.
/// Preserve markup offsets while flattening newlines to spaces.
fn label_text(label: &str) -> Text {
    let expanded = crate::emoji::replace(label);
    let parsed = Text::from_markup(&expanded).unwrap_or_else(|_| Text::new(expanded));
    label_from_text(&parsed)
}

/// `Panel._title` for a `Text` title: a copy with newlines flattened, tabs
/// expanded and a space either side.
fn label_from_text(parsed: &Text) -> Text {
    let mut text = parsed.blank_copy();
    text.append(&parsed.plain().replace('\n', " "), None);
    for span in parsed.spans() {
        text.push_span(span.clone());
    }
    text.expand_tabs(DEFAULT_TAB_SIZE);
    text.pad(1, ' ');
    text
}

/// Read access to what a panel holds: upstream's public `Panel` fields. Not
/// upstream as methods, and they change nothing; they let an extension read
/// a panel instead of its rendering.
///
/// ```
/// use rich::{Panel, Text};
/// use rich::table::Cell;
///
/// let panel = Panel::new(Box::new(Text::new("body"))).title("[b]Status[/]");
/// assert!(matches!(panel.get_title(), Some(Cell::Markup(t)) if t == "[b]Status[/]"));
/// assert!(panel.get_subtitle().is_none());
/// assert_eq!(panel.renderable().printed_text().unwrap().plain(), "body");
/// ```
impl Panel {
    /// The renderable inside the panel (upstream `Panel.renderable`).
    pub fn renderable(&self) -> &dyn Renderable {
        self.child.as_ref()
    }

    /// The title (upstream `Panel.title`): a [`Cell::Text`](crate::table::Cell::Text)
    /// when set with [`title_as_text`](Self::title_as_text), which wins, else a
    /// [`Cell::Markup`](crate::table::Cell::Markup) set with [`title`](Self::title).
    pub fn get_title(&self) -> Option<crate::table::Cell> {
        label_cell(self.title_value.as_ref(), self.title.as_deref())
    }

    /// The subtitle (upstream `Panel.subtitle`), as [`get_title`](Self::get_title).
    pub fn get_subtitle(&self) -> Option<crate::table::Cell> {
        label_cell(self.subtitle_value.as_ref(), self.subtitle.as_deref())
    }

    /// The title's alignment (upstream `Panel.title_align`).
    pub fn get_title_align(&self) -> HorizontalAlign {
        self.title_align
    }

    /// The subtitle's alignment (upstream `Panel.subtitle_align`).
    pub fn get_subtitle_align(&self) -> HorizontalAlign {
        self.subtitle_align
    }
}

/// A title as a cell: the literal `Text` when set, else the markup.
fn label_cell(text: Option<&Text>, markup: Option<&str>) -> Option<crate::table::Cell> {
    match (text, markup) {
        (Some(text), _) => Some(crate::table::Cell::Text(text.clone())),
        (None, Some(markup)) => Some(crate::table::Cell::Markup(markup.to_string())),
        (None, None) => None,
    }
}

impl Panel {
    /// The title as `Panel._title` builds it, when there is one.
    fn title_text(&self) -> Option<Text> {
        if let Some(title) = &self.title_value {
            return (!title.plain().is_empty()).then(|| label_from_text(title));
        }
        self.title
            .as_deref()
            .filter(|title| !title.is_empty())
            .map(label_text)
    }

    /// The subtitle as `Panel._subtitle` builds it, when there is one.
    fn subtitle_text(&self) -> Option<Text> {
        if let Some(subtitle) = &self.subtitle_value {
            return (!subtitle.plain().is_empty()).then(|| label_from_text(subtitle));
        }
        self.subtitle
            .as_deref()
            .filter(|subtitle| !subtitle.is_empty())
            .map(label_text)
    }

    /// `Measurement.get` of the child wrapped in upstream's
    /// `Padding(renderable, padding)` (only when there is any padding).
    fn measure_padded_child(&self, console: &Console, options: &ConsoleOptions) -> Measurement {
        let (top, right, bottom, left) = self.padding;
        let max_width = options.max_width;
        if max_width < 1 {
            return Measurement::new(0, 0);
        }
        if top == 0 && right == 0 && bottom == 0 && left == 0 {
            return Measurement::get(console, options, self.child.as_ref());
        }
        // `Padding.__rich_measure__`, then `Measurement.get`'s normalization.
        let extra_width = left + right;
        let width = if max_width < extra_width + 1 {
            Measurement::new(max_width, max_width)
        } else {
            let child = Measurement::get(console, options, self.child.as_ref());
            Measurement::new(child.minimum + extra_width, child.maximum + extra_width)
                .with_maximum(max_width)
        };
        let width = width.normalize().with_maximum(max_width);
        if width.maximum < 1 {
            Measurement::new(0, 0)
        } else {
            width.normalize()
        }
    }
}

impl Renderable for Panel {
    fn rich_render(&self, console: &Console, options: &ConsoleOptions) -> Vec<Segment> {
        // Not upstream: a semantic region, only when a sink is installed.
        crate::protocol::report_region(
            console,
            || {
                let info = crate::protocol::RegionInfo::new(crate::protocol::RegionRole::Panel);
                match self.title_text() {
                    Some(title) => info.label(title.plain()),
                    None => info,
                }
            },
            || self.render_panel(console, options),
        )
    }

    /// Port of `Panel.__rich_measure__`: the widest of the content and the
    /// title, measured inside the borders and padding, plus both; or the
    /// fixed `width`. Either way the panel asks for exactly one width.
    fn measure(&self, console: &Console, options: &ConsoleOptions) -> Measurement {
        self.measure_panel(console, options)
    }
}

impl Panel {
    /// Port of `Panel.__rich_console__`.
    fn render_panel(&self, console: &Console, options: &ConsoleOptions) -> Vec<Segment> {
        let width = match self.width {
            Some(width) => width.min(options.max_width),
            None => options.max_width,
        };
        // `style = console.get_style(self.style)`,
        // `border_style = style + console.get_style(self.border_style)`.
        let style = console.get_style(&self.style).unwrap_or_default();
        let border_style =
            style.combine(&console.get_style(&self.border_style).unwrap_or_default());
        // `child_height = self.height or options.height or None`.
        let height = self
            .height
            .filter(|&height| height > 0)
            .or(options.height)
            .filter(|&height| height > 0);
        // A zero `width` still draws the two-cell empty box upstream (its
        // `width - 2` is negative); a zero-width console renders nothing
        // before any renderable is asked (`Console.render`).
        // Fall back to a terminal-safe box on legacy Windows / non-UTF-8.
        let box_set = self
            .box_set
            .substitute_for(options, self.safe_box.unwrap_or_else(|| console.safe_box()));
        // The padded child fills `width - 2`, or, when not expanding, its
        // measured width; a title may widen it up to the available width.
        let mut inner_width = if self.expand {
            width.saturating_sub(2)
        } else {
            self.measure_padded_child(console, &options.update_width(width.saturating_sub(2)))
                .maximum
        };
        if let Some(title) = self.title_text() {
            inner_width = options
                .max_width
                .saturating_sub(2)
                .min(inner_width.max(title.cell_len() + 2));
        }
        // Upstream renders the padded child through `Console.render`, which
        // yields nothing at all in no width: with no inner width there is no
        // padding either, only the (height-padded) empty rows.
        let (pt, pr, pb, pl) = if inner_width == 0 {
            (0, 0, 0, 0)
        } else {
            self.padding
        };
        let child_width = inner_width.saturating_sub(pl).saturating_sub(pr);

        let mut child_options = options.update_width(child_width);
        // `options.update(width=…, height=…, highlight=self.highlight)`.
        child_options.highlight = Some(self.highlight);
        // When a height is imposed (e.g. as a Layout leaf), the child fills the
        // space left by the two borders and the top/bottom padding rows, so the
        // panel expands to exactly `height` rows. Port of `Panel`'s
        // `child_height = height - 2` (padding here lives outside the child).
        child_options.height = height.map(|h| h.saturating_sub(2 + pt + pb));
        // Upstream: `console.render_lines(renderable, child_options, style=style)`.
        let child_lines =
            console.render_lines_styled(self.child.as_ref(), &child_options, Some(&style), true);

        let border = Some(border_style.clone());
        let inner_style = Some(style.clone());
        let left_border = || Segment::new(box_set.mid_left.to_string(), border.clone());
        let right_border = || Segment::new(box_set.mid_right.to_string(), border.clone());
        let blank_inner = || Segment::new(" ".repeat(inner_width), inner_style.clone());

        let mut rows: Vec<Vec<Segment>> = Vec::new();

        // Top border (with title if present).
        rows.push(self.border_line(
            console,
            &border_style,
            inner_width,
            (box_set.top_left, box_set.top, box_set.top_right),
            self.title_text(),
            self.title_align,
        ));

        // The padded child as upstream's `Padding` yields it: blank rows,
        // then each line between the side padding. `Console.render_lines`
        // then fits every row to the inner width and, under a height, the
        // row count to `height - 2`.
        let mut inner_rows: Vec<Vec<Segment>> = Vec::new();
        for _ in 0..pt {
            inner_rows.push(vec![blank_inner()]);
        }
        for line in child_lines {
            let mut row = Vec::new();
            if pl > 0 {
                row.push(Segment::new(" ".repeat(pl), inner_style.clone()));
            }
            row.extend(line);
            if pr > 0 {
                row.push(Segment::new(" ".repeat(pr), inner_style.clone()));
            }
            inner_rows.push(row);
        }
        for _ in 0..pb {
            inner_rows.push(vec![blank_inner()]);
        }
        if let Some(height) = height {
            let height = height.saturating_sub(2);
            inner_rows.truncate(height);
            while inner_rows.len() < height {
                inner_rows.push(vec![blank_inner()]);
            }
        }
        for row in inner_rows {
            let mut line = vec![left_border()];
            line.extend(Segment::adjust_line_length(
                &row,
                inner_width,
                inner_style.clone(),
            ));
            line.push(right_border());
            rows.push(line);
        }

        // Bottom border (with subtitle if present).
        rows.push(self.border_line(
            console,
            &border_style,
            inner_width,
            (box_set.bottom_left, box_set.bottom, box_set.bottom_right),
            self.subtitle_text(),
            self.subtitle_align,
        ));

        join_rows(rows)
    }

    fn measure_panel(&self, console: &Console, options: &ConsoleOptions) -> Measurement {
        let (_, right, _, left) = self.padding;
        let padding = left + right;
        let width = match self.width {
            Some(width) => width,
            None => {
                // `measure_renderables(console, options.update_width(...),
                // [renderable, _title])`, whose maximum is the widest maximum.
                let inner = options.update_width(options.max_width.saturating_sub(padding + 2));
                let child = Measurement::get(console, &inner, self.child.as_ref()).maximum;
                let title = self
                    .title_text()
                    .map_or(0, |title| Measurement::get(console, &inner, &title).maximum);
                child.max(title) + padding + 2
            }
        };
        Measurement::new(width, width)
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn tiny_widths_match_upstream() {
        // Expected output captured from rich 15.0.0 (`Console.print`).
        let render = |panel: Panel, width| {
            let console = Console::builder().width(width).color_system(None).build();
            let out = console.render_to_string(&panel);
            if out.is_empty() { out } else { out + "\n" }
        };
        for width in [0, 1, 2] {
            let expected = ["", "╭\n╰\n", "╭╮\n╰╯\n"][width];
            assert_eq!(
                render(Panel::new(Box::new(crate::text::Text::new("hi"))), width),
                expected,
                "width {width}"
            );
            assert_eq!(
                render(Panel::fit(Box::new(crate::text::Text::new("hi"))), width),
                expected,
                "fit width {width}"
            );
        }
    }

    use super::*;
    use crate::r#box::SQUARE;
    use crate::text::Text;

    fn console() -> Console {
        Console::builder()
            .force_terminal(true)
            .color_system(Some(crate::color::ColorSystem::Truecolor))
            .width(20)
            .build()
    }

    #[test]
    fn plain_panel() {
        let out = console().render_export(&Panel::new(Box::new(Text::new("hello"))));
        assert_eq!(
            out,
            "╭──────────────────╮\n│ hello            │\n╰──────────────────╯\n"
        );
    }

    #[test]
    fn titled_panel() {
        let out = console().render_export(&Panel::new(Box::new(Text::new("hello"))).title("T"));
        assert_eq!(
            out,
            "╭─────── T ────────╮\n│ hello            │\n╰──────────────────╯\n"
        );
    }

    #[test]
    fn square_box() {
        let out = console().render_export(&Panel::new(Box::new(Text::new("hi"))).box_set(SQUARE));
        assert_eq!(
            out,
            "┌──────────────────┐\n│ hi               │\n└──────────────────┘\n"
        );
    }

    #[test]
    fn legacy_windows_substitutes_rounded_to_square() {
        // On a legacy Windows console, ROUNDED falls back to SQUARE. Captured
        // from real rich 15.0.0 (legacy_windows=True, width 12).
        let legacy = Console::builder()
            .force_terminal(true)
            .color_system(Some(crate::color::ColorSystem::Truecolor))
            .width(12)
            .no_color(false)
            .legacy_windows(true)
            .build();
        let out = legacy.render_export(&Panel::new(Box::new(Text::new("hi"))));
        assert_eq!(out, "┌──────────┐\n│ hi       │\n└──────────┘\n");
    }

    #[test]
    fn zero_inner_width_renders_no_body_and_empty_text_one_row() {
        // Captured from real rich 15.0.0 (#449, #442).
        let narrow = Console::builder()
            .force_terminal(true)
            .color_system(Some(crate::color::ColorSystem::Truecolor))
            .width(4)
            .highlight(false)
            .build();
        let panel = Panel::new(Box::new(Text::new("ab cd"))).box_set(crate::r#box::HEAVY);
        assert_eq!(narrow.render_export(&panel), "┏━━┓\n┗━━┛\n");
        let empty = Panel::new(Box::new(Text::new(""))).box_set(SQUARE);
        assert_eq!(
            Console::builder()
                .force_terminal(true)
                .color_system(Some(crate::color::ColorSystem::Truecolor))
                .width(10)
                .highlight(false)
                .build()
                .render_export(&empty),
            "┌────────┐\n│        │\n└────────┘\n"
        );
    }
}
