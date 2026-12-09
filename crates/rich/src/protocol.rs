//! Rendering & extension protocols.
//!
//! Port of upstream `rich/protocol.py` + `rich/abc.py` + the highlighter
//! interface. **These traits are the sanctioned extension points of the port.**
//! Extensions in `rich-ext` (and, later, third-party plugins) implement them;
//! the faithful core only ever ships upstream's built-in implementations. See
//! [docs/PLUGINS.md](https://buchochelliq-labs.github.io/rs-rich-cli/PLUGINS/).

use crate::console::{Console, ConsoleOptions};
use crate::measure::Measurement;
use crate::segment::Segment;
use crate::text::Text;

/// The supertrait that seals [`LineRenderable`], [`ConsoleCodeHighlighting`],
/// [`ConsoleRegions`] and [`ConsoleExtensions`]: public, so it can bound them,
/// in a private module, so no other crate can implement it.
mod sealed {
    pub trait Sealed {}
    impl Sealed for crate::console::Console {}
    impl Sealed for crate::table::Table {}
}

/// Anything that can be rendered to a stream of [`Segment`]s within a width.
///
/// The Rust equivalent of upstream's `__rich_console__(console, options)`
/// protocol. Implement it to make a custom type printable by [`Console`]. The
/// `options` carry the available width (and, later, height/justify) the
/// renderable must fit into. Newlines between lines are emitted as ordinary
/// segments containing `\n`.
///
/// This trait is open: it is meant to be implemented outside core, by users
/// and plugins.
///
/// It is `Send + Sync`, so every renderable, and every box or `Arc` of one,
/// can cross threads (a [`Live`](crate::live::Live) refresh thread, a shared
/// layout). Upstream's protocol has no such bound; see [docs/DIVERGENCES.md](https://buchochelliq-labs.github.io/rs-rich-cli/DIVERGENCES/).
pub trait Renderable: Send + Sync {
    /// Render to segments that fit `options.max_width`. Port of
    /// `__rich_console__`.
    fn rich_render(&self, console: &Console, options: &ConsoleOptions) -> Vec<Segment>;

    /// The `(minimum, maximum)` cell width this renderable wants. Port of
    /// `__rich_measure__`. The default is what upstream's `Measurement.get`
    /// returns for a renderable without one: anything from nothing to the
    /// whole width, `(0, max_width)`.
    fn measure(&self, _console: &Console, options: &ConsoleOptions) -> Measurement {
        Measurement::new(0, options.max_width)
    }

    /// Whether a top-level `Console::print` shrinks this renderable to its
    /// measured width. Upstream renders every top-level renderable at the full
    /// console width, so the default is `false`; an extension may opt in.
    fn fit_to_measurement(&self) -> bool {
        false
    }

    /// The `Text` a top-level print renders in place of this renderable.
    ///
    /// Upstream's `Console._collect_renderables` rebuilds printed `str`/`Text`
    /// values through `Text(sep, end=end).join(...)`, whose `blank_copy` takes
    /// `justify`, `overflow` and `no_wrap` from the separator. Only `Text`
    /// overrides this.
    #[doc(hidden)]
    fn printed_text(&self) -> Option<Text> {
        None
    }

    /// The vertical alignment a `Table` cell holding this renderable uses in
    /// place of its column's. Upstream reads `getattr(renderable, "vertical",
    /// None)`; [`Align`](crate::align::Align) sets it.
    fn vertical(&self) -> Option<crate::align::VerticalAlign> {
        None
    }

    /// Whether a top-level print ends this renderable's last line. This
    /// port's renderables *separate* lines, where upstream's end each line
    /// with `"\n"`, so a print adds the final line break. A renderable
    /// whose upstream output stops without one (`Screen`, `LiveRender`, a
    /// `Rule` whose `end` has no newline) returns `false`, and the next
    /// output continues its last line. `options` are the print's options.
    fn print_end_line(&self, _options: &ConsoleOptions) -> bool {
        true
    }
}

/// Optional line-streaming extension point for renderables.
///
/// Mirrors the incremental consumption of upstream's rendering generators.
/// Consumers can write each visual line immediately instead of collecting the
/// complete segment stream. Implementations may still retain source data for
/// measurement. This trait keeps streaming hooks out of inherent core APIs.
///
/// This trait is sealed: only core implements it (on its own types), so
/// methods can be added to it without a breaking change.
pub trait LineRenderable: Renderable + sealed::Sealed {
    /// Emit styled visual lines without trailing newlines, stopping immediately
    /// on the callback's first error. An empty segment represents a blank line;
    /// calling the callback zero times represents no output.
    fn try_for_each_line<E>(
        &self,
        console: &Console,
        options: &ConsoleOptions,
        emit: impl FnMut(Vec<Segment>) -> Result<(), E>,
    ) -> Result<(), E>;
}

/// A transformer that adds style spans to [`Text`] (e.g. syntax/number/URL
/// highlighting). The Rust equivalent of upstream's `Highlighter` ABC.
///
/// This is the primary *plugin* seam for the first slice: `rich-ext` registers
/// [`Highlighter`]s onto a [`Console`] without the core knowing they exist.
///
/// This trait is open: it is meant to be implemented outside core, by users
/// and plugins. It is `Send + Sync`, as [`Renderable`] is, so a console
/// shares its highlighters across threads without a lock; one that keeps
/// state while highlighting puts it in an atomic or a `Mutex`.
pub trait Highlighter: Send + Sync {
    /// Inspect `text` and apply any style spans in place.
    fn highlight(&self, text: &mut Text);

    /// A highlighted copy of `text`, leaving `text` itself alone. Port of
    /// `Highlighter.__call__` (a `str` is `Text::new(…)` first).
    fn highlighted(&self, text: &Text) -> Text {
        let mut copy = text.clone();
        self.highlight(&mut copy);
        copy
    }
}

/// One styled byte range of a highlighted line.
#[derive(Clone, Debug, PartialEq)]
pub struct HighlightSpan {
    /// Byte range within the line (the line's text, without its `\n`).
    pub range: std::ops::Range<usize>,
    /// The style of the range.
    pub style: crate::style::Style,
}

/// The spans of one source line, plus the style of the line break after it.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct HighlightedLine {
    /// Sorted, non-overlapping spans. Bytes no span covers take
    /// [`HighlightedCode::default_style`].
    pub spans: Vec<HighlightSpan>,
    /// The style an engine gives the `\n` ending this line (for example, inside a
    /// multi-line string). `None` when the engine does not style line breaks.
    pub newline_style: Option<crate::style::Style>,
}

impl HighlightedLine {
    /// A line with `spans` (sorted, non-overlapping byte ranges of the line)
    /// and no style on its line break.
    pub fn new(spans: Vec<HighlightSpan>) -> Self {
        HighlightedLine {
            spans,
            newline_style: None,
        }
    }

    /// Set `newline_style`: the style an engine gives the `\n` ending this line.
    #[must_use]
    pub fn newline_style(mut self, newline_style: Option<crate::style::Style>) -> Self {
        self.newline_style = newline_style;
        self
    }
}

/// What a [`CodeHighlighter`] returns: one [`HighlightedLine`] per element of
/// `code.split('\n')`, so a trailing newline yields a final empty line.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct HighlightedCode {
    /// One highlighted line per element of `code.split('\n')`.
    pub lines: Vec<HighlightedLine>,
    /// The theme's background, if it has one. `Syntax` paints its block with it.
    pub background: Option<crate::color::Color>,
    /// The style for text no span covers.
    pub default_style: crate::style::Style,
}

impl HighlightedCode {
    /// Highlighted code made of `lines`, one per element of `code.split('\n')`,
    /// with no background and a plain default style.
    pub fn new(lines: Vec<HighlightedLine>) -> Self {
        HighlightedCode {
            lines,
            background: None,
            default_style: crate::style::Style::default(),
        }
    }

    /// Set `background`: the theme's background, if it has one.
    #[must_use]
    pub fn background(mut self, background: Option<crate::color::Color>) -> Self {
        self.background = background;
        self
    }

    /// Set `default_style`: the style for text no span covers.
    #[must_use]
    pub fn default_style(mut self, default_style: crate::style::Style) -> Self {
        self.default_style = default_style;
        self
    }
}

/// Why a [`CodeHighlighter`] could not highlight. An unknown *language* is not an
/// error: highlighters fall back to plain text.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum HighlightError {
    /// The theme name is not one this highlighter provides.
    UnknownTheme(String),
    /// The engine failed on this input.
    Engine(String),
}

impl std::fmt::Display for HighlightError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HighlightError::UnknownTheme(name) => write!(f, "unknown syntax theme {name:?}"),
            HighlightError::Engine(message) => write!(f, "syntax highlighting failed: {message}"),
        }
    }
}

impl std::error::Error for HighlightError {}

/// A syntax-highlighting engine behind [`Syntax`](crate::syntax::Syntax) and
/// Markdown code blocks.
///
/// Upstream highlights with Pygments; the port's default is
/// [`SyntectHighlighter`](crate::syntax::SyntectHighlighter), and anything that
/// implements this trait can replace it (see [`Syntax::highlighter`](crate::syntax::Syntax::highlighter)).
///
/// # Contract
///
/// - `lines` has one entry per element of `code.split('\n')`.
/// - Spans are sorted, do not overlap, stay inside their line and start and end
///   on UTF-8 character boundaries.
/// - An unknown language highlights as plain text rather than failing.
///
/// Core validates what an implementation returns: out-of-range, overlapping or
/// misaligned spans are dropped, missing lines render unstyled, and span styles
/// lose any hyperlink. The rendered characters always come from the source, so
/// a highlighter cannot add text or terminal control sequences.
///
/// ```
/// use rich::protocol::{CodeHighlighter, HighlightError, HighlightSpan, HighlightedCode, HighlightedLine};
/// use rich::Style;
///
/// /// Makes every line bold.
/// struct Bold;
///
/// impl CodeHighlighter for Bold {
///     fn highlight(&self, code: &str, _language: Option<&str>, _theme: &str)
///         -> Result<HighlightedCode, HighlightError>
///     {
///         let bold = Style::parse("bold").unwrap();
///         let lines = code
///             .split('\n')
///             .map(|line| {
///                 HighlightedLine::new(
///                     vec![HighlightSpan { range: 0..line.len(), style: bold.clone() }]
///                         .into_iter()
///                         .filter(|span| !span.range.is_empty())
///                         .collect(),
///                 )
///             })
///             .collect();
///         Ok(HighlightedCode::new(lines))
///     }
///     fn default_theme(&self) -> &str { "bold" }
///     fn themes(&self) -> Vec<String> { vec!["bold".into()] }
///     fn languages(&self) -> Vec<String> { Vec::new() }
/// }
///
/// # #[cfg(feature = "code")] {
/// use rich::{Console, Syntax};
/// use std::sync::Arc;
///
/// let console = Console::builder().width(20).force_terminal(true).build();
/// let out = console.render_to_string(&Syntax::new("x = 1", "python").highlighter(Arc::new(Bold)));
/// assert!(out.contains("\x1b[1mx = 1"));
/// # }
/// ```
///
/// This trait is open: it is meant to be implemented outside core, by users
/// and plugins.
pub trait CodeHighlighter: Send + Sync {
    /// Highlight `code`. `language` is a name or file extension (`"rust"`,
    /// `"rs"`); `None` means plain text. `theme` is one of [`themes`](Self::themes).
    fn highlight(
        &self,
        code: &str,
        language: Option<&str>,
        theme: &str,
    ) -> Result<HighlightedCode, HighlightError>;

    /// The theme used when none is chosen.
    fn default_theme(&self) -> &str;

    /// Every theme name `highlight` accepts.
    fn themes(&self) -> Vec<String>;

    /// Language names this highlighter knows, for help text and completion.
    fn languages(&self) -> Vec<String>;

    /// The language for a file path, if the highlighter recognises it.
    fn language_for_path(&self, _path: &std::path::Path) -> Option<String> {
        None
    }

    /// `theme`'s style for a Pygments token type — `"Text"` or `"Comment"` —
    /// as upstream's `SyntaxTheme.get_style_for_token`. `Syntax` colours its
    /// line numbers and indent guides with it; `None` (the default) means the
    /// theme sets nothing for the token.
    fn token_style(&self, _theme: &str, _token: &str) -> Option<crate::style::Style> {
        None
    }
}

/// Renders fenced Markdown code blocks of particular languages (for example
/// ```` ```mermaid ````) in place of the usual highlighted code.
///
/// Upstream always renders a fence through `Syntax`, and so does
/// [`Markdown`](crate::markdown::Markdown) unless a renderer is added with
/// [`Markdown::fence_renderer`](crate::markdown::Markdown::fence_renderer).
/// Markdown asks each renderer in turn; the first to return `Some` wins, and if
/// none does the block is highlighted as code as before.
///
/// The fence body comes from the document, so treat it as untrusted: whatever
/// text of it an implementation echoes must not carry terminal control
/// sequences.
///
/// This trait is open: it is meant to be implemented outside core, by users
/// and plugins.
pub trait FenceRenderer: Send + Sync {
    /// Render the body of a fence whose info string starts with `language`, or
    /// return `None` to decline. The returned segments fit `options.max_width`
    /// and separate lines with `\n` segments, like [`Renderable::rich_render`].
    fn render_fence(
        &self,
        language: &str,
        code: &str,
        console: &Console,
        options: &ConsoleOptions,
    ) -> Option<Vec<Segment>>;
}

/// A console-wide default [`CodeHighlighter`] and the theme to use with it.
/// See [`ConsoleCodeHighlighting`].
#[derive(Clone)]
pub struct CodeHighlighting {
    /// The highlighter.
    pub highlighter: std::sync::Arc<dyn CodeHighlighter>,
    /// One of `highlighter`'s themes; `None` is its default theme.
    pub theme: Option<String>,
}

impl std::fmt::Debug for CodeHighlighting {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CodeHighlighting")
            .field("default_theme", &self.highlighter.default_theme())
            .field("theme", &self.theme)
            .finish()
    }
}

/// Attach/query a console's default code highlighter.
///
/// A [`Syntax`](crate::syntax::Syntax) without a highlighter of its own, and
/// so Markdown code blocks, highlights with the console's when it renders;
/// the console's theme applies when the `Syntax` names none. Without one,
/// the default `SyntectHighlighter` is used, as before: upstream has no such
/// setting. In a build with core's `code` feature but not `syntax` there is
/// no default engine, and this is how code gets highlighted at all; without
/// one, code renders plain.
///
/// This trait is sealed: only core implements it (on its own types), so
/// methods can be added to it without a breaking change.
pub trait ConsoleCodeHighlighting: sealed::Sealed {
    /// Make `value` the console's default code highlighting; `None` removes it.
    fn set_code_highlighting(&mut self, value: Option<CodeHighlighting>);
    /// The console's default code highlighting, if it has one.
    fn code_highlighting(&self) -> Option<&CodeHighlighting>;
}

/// A per-console slot for values extensions keep on a [`Console`], one per
/// type. Not part of upstream.
///
/// Core never reads these values: they exist so that an extension (such as
/// rs-rich-ext's render targets) can hand context to the renderables it
/// nests, through the console they render on, without core knowing the
/// type. A value is shared by the console's clones.
///
/// ```
/// use rich::Console;
/// use rich::protocol::ConsoleExtensions;
///
/// struct Dpi(u32);
///
/// let mut console = Console::new();
/// assert!(console.extension::<Dpi>().is_none());
/// console.set_extension(Some(Dpi(96)));
/// assert_eq!(console.clone().extension::<Dpi>().map(|dpi| dpi.0), Some(96));
/// console.set_extension::<Dpi>(None);
/// assert!(console.extension::<Dpi>().is_none());
/// ```
///
/// This trait is sealed: only core implements it (on its own types), so
/// methods can be added to it without a breaking change.
pub trait ConsoleExtensions: sealed::Sealed {
    /// Keep `value` as this console's value of type `T`, replacing any it
    /// had; `None` removes it.
    fn set_extension<T: std::any::Any + Send + Sync>(&mut self, value: Option<T>);
    /// This console's value of type `T`, if one was set.
    fn extension<T: std::any::Any + Send + Sync>(&self) -> Option<&T>;
}

/// What a semantic region is: the role a renderable reports for the cells it
/// drew. See [`RegionSink`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum RegionRole {
    /// A [`Panel`](crate::panel::Panel): its border, padding and content.
    Panel,
    /// A [`Table`](crate::table::Table), title and caption included.
    Table,
    /// A header cell of column `column` (from 0).
    TableHeader {
        /// The column, from 0.
        column: usize,
    },
    /// A body cell: row `row` of the table's rows, column `column` (from 0).
    TableCell {
        /// The row of the table's rows, from 0.
        row: usize,
        /// The column, from 0.
        column: usize,
    },
    /// A footer cell of column `column` (from 0).
    TableFooter {
        /// The column, from 0.
        column: usize,
    },
    /// A [`Rule`](crate::rule::Rule).
    Rule,
    /// A Markdown heading, `level` 1 to 6.
    Heading {
        /// The level, 1 to 6.
        level: u8,
    },
    /// A Markdown code block.
    Code,
    /// A hyperlink. Core reports links through [`Style::link`](crate::style::Style::link),
    /// not through a sink; consumers derive link regions from styles.
    Link,
    /// A role an extension names.
    Other(String),
}

/// A region a renderable reports: its role, and an optional label (a panel's
/// title, a heading's text) and link target.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct RegionInfo {
    /// What the region is.
    pub role: RegionRole,
    /// A label, such as a panel's title or a heading's text.
    pub label: Option<String>,
    /// A link target the region points to.
    pub link: Option<String>,
}

impl RegionInfo {
    /// A region with `role` and no label or link.
    pub fn new(role: RegionRole) -> Self {
        RegionInfo {
            role,
            label: None,
            link: None,
        }
    }

    /// With `label`, trimmed, unless that leaves it empty.
    pub fn label(mut self, label: impl AsRef<str>) -> Self {
        let label = label.as_ref().trim();
        self.label = (!label.is_empty()).then(|| label.to_string());
        self
    }

    /// With `link` as its link target.
    pub fn link(mut self, link: impl Into<String>) -> Self {
        self.link = Some(link.into());
        self
    }
}

/// A region's identity, chosen by the [`RegionSink`] that recorded it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RegionId(pub u64);

/// The [`Meta`](crate::style::Meta) key under which a region's id rides on the
/// styles of the segments it drew. It never renders.
pub const REGION_META_KEY: &str = "rich.region";

/// Observes semantic regions (#226): which cells a panel, table, table cell,
/// rule, Markdown heading or code block drew. Not part of upstream.
///
/// Install one with [`ConsoleRegions::set_region_sink`]. Without one (the
/// default) no renderable asks for a region, nothing is tagged, and output is
/// exactly as before. With one, a reporting renderable calls
/// [`enter`](Self::enter) before it renders its children and
/// [`exit`](Self::exit) after, so the sink sees nesting in call order. It
/// then tags every segment it drew that no child tagged, by setting
/// [`REGION_META_KEY`] in the segment's style metadata. Metadata never
/// renders, so the terminal bytes do not change; it does make styles compare
/// unequal, so a consumer that merges equal styles (HTML export) should read
/// the tags and strip them first, as `rich_ext::frame` does.
///
/// This trait is open: it is meant to be implemented outside core, by users
/// and plugins.
pub trait RegionSink: Send + Sync {
    /// A region starts. Return an id unique within this sink.
    fn enter(&self, region: RegionInfo) -> RegionId;
    /// The region `id` has finished rendering.
    fn exit(&self, id: RegionId);
}

/// Attach/query a console's [`RegionSink`].
///
/// This trait is sealed: only core implements it (on its own types), so
/// methods can be added to it without a breaking change.
pub trait ConsoleRegions: sealed::Sealed {
    /// Install `value` as the console's region sink; `None` removes it.
    fn set_region_sink(&mut self, value: Option<std::sync::Arc<dyn RegionSink>>);
    /// The console's region sink, if it has one.
    fn region_sink(&self) -> Option<&dyn RegionSink>;
}

/// An entered region, exited when dropped, so an early return still exits.
pub struct RegionGuard<'a> {
    sink: &'a dyn RegionSink,
    id: RegionId,
}

impl<'a> std::fmt::Debug for RegionGuard<'a> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RegionGuard")
            .field("id", &self.id)
            .finish_non_exhaustive()
    }
}

impl RegionGuard<'_> {
    /// The id the sink gave the region.
    pub fn id(&self) -> RegionId {
        self.id
    }

    /// Tag the segments of `segments` that carry no region yet with this one.
    pub fn tag(&self, segments: &mut [Segment]) {
        tag_region(segments, self.id);
    }
}

impl Drop for RegionGuard<'_> {
    fn drop(&mut self) {
        self.sink.exit(self.id);
    }
}

/// Enter a region when `console` has a sink. With none, `None`, and `info` is
/// never called.
pub fn enter_region<'a>(
    console: &'a Console,
    info: impl FnOnce() -> RegionInfo,
) -> Option<RegionGuard<'a>> {
    let sink = console.region_sink()?;
    let id = sink.enter(info());
    Some(RegionGuard { sink, id })
}

/// `render()` as a region. Without a sink, exactly `render()`.
pub fn report_region(
    console: &Console,
    info: impl FnOnce() -> RegionInfo,
    render: impl FnOnce() -> Vec<Segment>,
) -> Vec<Segment> {
    match enter_region(console, info) {
        None => render(),
        Some(guard) => {
            let mut segments = render();
            guard.tag(&mut segments);
            segments
        }
    }
}

/// Set [`REGION_META_KEY`] to `id` on every non-control segment that has no
/// region yet. An unstyled segment gets a style holding only the tag.
pub fn tag_region(segments: &mut [Segment], id: RegionId) {
    use crate::style::{Meta, MetaValue};
    for segment in segments.iter_mut().filter(|segment| !segment.control) {
        let style = segment.style.take().unwrap_or_default();
        if region_of(&style).is_some() {
            segment.style = Some(style);
            continue;
        }
        let mut meta = style.meta_ref().cloned().unwrap_or_else(Meta::new);
        meta.insert(REGION_META_KEY, MetaValue::Int(id.0 as i64));
        segment.style = Some(style.with_meta(meta));
    }
}

/// The region `style` was tagged with, if any.
pub fn region_of(style: &crate::style::Style) -> Option<RegionId> {
    match style.meta_ref()?.get(REGION_META_KEY)? {
        crate::style::MetaValue::Int(id) => Some(RegionId(*id as u64)),
        _ => None,
    }
}
