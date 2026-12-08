//! Markdown rendering.
//!
//! Port of upstream `rich/markdown.py` (core block/inline elements). Parses
//! CommonMark with `pulldown-cmark` and renders each block as justified,
//! full-width lines separated by blank lines.
//!
//! Scope: paragraphs, ATX headings (h1–h6), bullet + ordered lists, block quotes,
//! thematic breaks, fenced/indented **code blocks** (syntax-highlighted via
//! [`Syntax`]), **links** (OSC 8 hyperlinks), inline strong/emphasis/code, and
//! **GFM tables** (rendered via [`Table`], each cell a styled [`Text`] carrying
//! its inline strong/emphasis/code/link/strike runs, as upstream's
//! `TableDataElement` builds it).

use std::sync::Arc;

use pulldown_cmark::{
    Alignment, CodeBlockKind, CowStr, Event, HeadingLevel, LinkType, Options, Parser, Tag, TagEnd,
};

use crate::r#box::SIMPLE;
use crate::cells::cell_len;
use crate::console::{Console, ConsoleOptions, Justify, Overflow};
use crate::markdown_url::{normalize_link, normalize_link_text, validate_link};
use crate::protocol::{CodeHighlighter, FenceRenderer, Renderable};
use crate::segment::Segment;
use crate::style::Style;
use crate::syntax::Syntax;
use crate::table::Table;
use crate::text::Text;

/// The placeholder upstream's `ImageItem` puts in front of an image
/// (`Text.assemble("🌆 ", title, " ")`). U+1F306 measures two cells.
const IMAGE_MARKER: &str = "\u{1f306} ";
const BULLET: &str = " \u{2022} "; // " • ", in markdown.item.bullet
const QUOTE_PREFIX: &str = "\u{258c} "; // "▌ ", in markdown.block_quote

/// The `markdown.*` styles upstream's renderer reads, each resolved as
/// upstream resolves it: `console.get_style(name, default="none")` against the
/// console's theme, so a theme's entries reach the document and a name the
/// theme lacks is the null style. `markdown.code_block`, `markdown.list`,
/// `markdown.text`, `markdown.emph`, `markdown.h1.border` and `markdown.h7`
/// are in the default theme but nothing in rich 15.0.0's `markdown.py` shows
/// them (a code block renders its source through `Syntax`).
#[derive(Clone, Debug, PartialEq)]
struct MarkdownStyles {
    /// `Paragraph.style_name`.
    paragraph: Style,
    /// `markdown.h1` … `markdown.h6`, `Heading.style_name`.
    headings: [Style; 6],
    /// `BlockQuote.style_name`.
    block_quote: Style,
    /// `ListItem.style_name`.
    item: Style,
    item_bullet: Style,
    item_number: Style,
    hr: Style,
    /// The inline tags: `markdown.em`, `markdown.strong`, `markdown.code`,
    /// `markdown.s`.
    em: Style,
    strong: Style,
    code: Style,
    s: Style,
    /// `<kbd>`, read with `default="bold"`.
    kbd: Style,
    link: Style,
    link_url: Style,
    table_border: Style,
    table_header: Style,
}

impl MarkdownStyles {
    fn resolve(theme: &crate::theme::Theme) -> Self {
        let get =
            |name: &str| theme.get_style_or_null(&crate::style::StyleType::Name(name.to_string()));
        MarkdownStyles {
            paragraph: get("markdown.paragraph"),
            headings: std::array::from_fn(|index| get(&format!("markdown.h{}", index + 1))),
            block_quote: get("markdown.block_quote"),
            item: get("markdown.item"),
            item_bullet: get("markdown.item.bullet"),
            item_number: get("markdown.item.number"),
            hr: get("markdown.hr"),
            em: get("markdown.em"),
            strong: get("markdown.strong"),
            code: get("markdown.code"),
            s: get("markdown.s"),
            // `get_style("markdown.kbd", default="bold")`: the default is only
            // used for a name that neither the theme nor `Style.parse` knows,
            // and `markdown.kbd` never parses.
            kbd: theme
                .get_style(&crate::style::StyleType::Name("markdown.kbd".to_string()))
                .unwrap_or_else(|_| Style::parse("bold").expect("valid style")),
            link: get("markdown.link"),
            link_url: get("markdown.link_url"),
            table_border: get("markdown.table.border"),
            table_header: get("markdown.table.header"),
        }
    }

    /// The styles of upstream's default theme, which a document is parsed
    /// with until a console with another theme renders it.
    fn default_theme() -> &'static MarkdownStyles {
        static DEFAULT: std::sync::OnceLock<MarkdownStyles> = std::sync::OnceLock::new();
        DEFAULT.get_or_init(|| MarkdownStyles::resolve(crate::theme::Theme::default_shared()))
    }
}

/// `StyleStack.push`: `style` over `base`. A null style changes nothing, so
/// pushing one onto an empty stack leaves it empty.
fn push_style(base: Option<&Style>, style: &Style) -> Option<Style> {
    match base {
        Some(base) => Some(base.combine(style)),
        None if style.is_null() => None,
        None => Some(style.clone()),
    }
}

/// One item of a list. An item is a **container**: it holds whatever blocks it
/// contains — paragraphs, code, tables, quotes, further lists — not a single
/// line of text.
///
/// `number` is `Some` for an ordered list and carries the value to print.
struct ListEntry {
    number: Option<u64>,
    blocks: Vec<Block>,
}

/// An open container while parsing.
///
/// Markdown nests, so parsing it needs a stack. Tracking the open list, quote
/// and paragraph in flat `Option`s meant any nested block overwrote its
/// parent's pending content: a heading inside a list item deleted the item's
/// own text, a nested quote deleted the outer quote, and a code block inside an
/// item was hoisted above the whole list.
enum Frame {
    List {
        ordered: bool,
        start: u64,
        entries: Vec<ListEntry>,
    },
    Item {
        blocks: Vec<Block>,
    },
    Quote {
        blocks: Vec<Block>,
    },
}

/// A parsed Markdown block.
enum Block {
    /// A paragraph or heading (its `Text` carries justify + any heading span).
    /// The level is set for a heading; only semantic regions read it.
    Text(Text, Option<u8>),
    /// A bullet or ordered list. Each item holds its own blocks, so a nested
    /// list, code block or quote inside an item is simply part of that item.
    List { items: Vec<ListEntry> },
    /// A block quote, holding whatever blocks it contains.
    Quote {
        blocks: Vec<Block>,
        leading_break: bool,
    },
    /// An ignored HTML block still participates in upstream block spacing.
    Html,
    /// A fenced/indented code block, syntax-highlighted via [`Syntax`].
    Code {
        language: String,
        code: String,
        /// `Markdown(code_theme=…)`; `None` keeps the `Syntax` default.
        theme: Option<String>,
        /// [`Markdown::highlighter`]; `None` keeps the `Syntax` default.
        highlighter: Option<Arc<dyn CodeHighlighter>>,
        /// [`Markdown::fence_renderer`]s, asked before `Syntax` for a fenced
        /// block with a language. Empty unless the caller added one.
        fences: Vec<Arc<dyn FenceRenderer>>,
    },
    /// A thematic break (horizontal rule).
    Rule,
    /// An image placeholder. Upstream's `ImageItem` renders `🌆 <title> ` and
    /// says nothing about the picture itself; `text` is that whole assembly.
    ///
    /// `joins_next` reproduces `ImageItem.new_line = False` together with the
    /// `end=""` on its text: nothing separates the marker from whatever renders
    /// next, so the following block continues on the marker's own row. Only an
    /// image lifted out of a *top-level* paragraph or heading behaves that way —
    /// see [`parse`] for why one inside a list or quote does not.
    ///
    /// `leading_break` is upstream's `new_line` flag frozen at the moment the
    /// image was reached: a break precedes it only if some element had already
    /// closed. It replaces the usual inter-block gap rather than adding to it.
    Image {
        text: Text,
        joins_next: bool,
        leading_break: bool,
    },
    /// A GFM table: per-column justify (from the alignment row), header cells,
    /// and body rows. Rendered via [`Table`], matching upstream's construction.
    Table {
        alignments: Vec<Justify>,
        headers: Vec<Text>,
        rows: Vec<Vec<Text>>,
    },
}

/// Accumulates a GFM table across `pulldown-cmark`'s table events.
#[derive(Default)]
struct TableAccum {
    alignments: Vec<Justify>,
    headers: Vec<Text>,
    rows: Vec<Vec<Text>>,
    in_head: bool,
    in_cell: bool,
    cur_row: Vec<Text>,
    /// The open cell's content: upstream's `TableDataElement.content`, which
    /// appends each text run under the context's current style.
    cur_cell: Text,
}

/// Where an inline run lands: the open table cell if there is one (upstream's
/// `TableDataElement.on_text`), else the open paragraph-level buffer.
fn inline_target<'a>(
    current: &'a mut Option<Text>,
    table: &'a mut Option<TableAccum>,
) -> &'a mut Text {
    match table.as_mut().filter(|acc| acc.in_cell) {
        Some(acc) => &mut acc.cur_cell,
        None => current.get_or_insert_with(|| Text::new("")),
    }
}

fn alignment_justify(alignment: Alignment) -> Justify {
    match alignment {
        Alignment::Right => Justify::Right,
        Alignment::Center => Justify::Center,
        // `None` has no explicit marker; upstream leaves it default (left).
        Alignment::Left | Alignment::None => Justify::Left,
    }
}

/// A rendered Markdown document. Mirrors `rich.markdown.Markdown`.
///
/// From upstream's "Markdown" page:
///
/// ```
/// use rich::Console;
/// use rich::markdown::Markdown;
///
/// let markdown = Markdown::new(
///     "# This is an h1\n\nRich can do a pretty *decent* job of rendering markdown.\n\n1. This is a list item\n2. This is another list item\n",
/// );
/// let console = Console::builder().width(60).build();
/// let text = console.export_text(|c| c.print(&markdown));
/// assert!(text.contains("This is an h1"));
/// assert!(text.contains(" 1 This is a list item"));
/// ```
pub struct Markdown {
    source: String,
    options: MarkdownOptions,
    blocks: Vec<Block>,
}

impl std::fmt::Debug for Markdown {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Markdown")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// The constructor options of `rich.markdown.Markdown` that change what the
/// parsed blocks contain, so changing one re-parses the document.
#[derive(Clone, Default)]
struct MarkdownOptions {
    /// `hyperlinks` (see [`Markdown::hyperlinks`]); stored inverted so the
    /// derived default matches upstream's `True`.
    no_hyperlinks: bool,
    /// `justify` for paragraphs; `None` is upstream's `markdown.justify or "left"`.
    justify: Option<Justify>,
    /// `style`, the root of upstream's style stack; `None` is `"none"`.
    style: Option<Style>,
    /// `code_theme` for fenced and indented code blocks.
    code_theme: Option<String>,
    /// `inline_code_lexer`: when set, inline code is highlighted as this language.
    inline_code_lexer: Option<String>,
    /// `inline_code_theme`, defaulting to `code_theme`.
    inline_code_theme: Option<String>,
    /// The engine for code blocks and highlighted inline code.
    highlighter: Option<Arc<dyn CodeHighlighter>>,
    /// Renderers for fenced blocks, in the order they were added.
    fences: Vec<Arc<dyn FenceRenderer>>,
}

impl Markdown {
    /// The Markdown source this was parsed from (upstream `Markdown.markup`).
    /// Not upstream as a method; it changes nothing.
    ///
    /// ```
    /// use rich::markdown::Markdown;
    ///
    /// assert_eq!(Markdown::new("# Title\n").markup(), "# Title\n");
    /// ```
    pub fn markup(&self) -> &str {
        &self.source
    }

    /// Parse CommonMark `source` into renderable blocks.
    ///
    /// Hyperlinks are on, matching `rich.markdown.Markdown(hyperlinks=True)`.
    /// **The CLI wants them off** — see [`hyperlinks`](Self::hyperlinks).
    pub fn new(source: &str) -> Self {
        let options = MarkdownOptions::default();
        Markdown {
            source: source.to_string(),
            blocks: parse(source, &options, MarkdownStyles::default_theme()),
            options,
        }
    }

    /// Choose how a `[text](url)` is rendered. Port of
    /// `rich.markdown.Markdown(hyperlinks=…)`, default `true`.
    ///
    /// * `true` — the text becomes an OSC 8 hyperlink pointing at the URL.
    /// * `false` — the URL is written out after the text, as
    ///   `text (https://example.com)`.
    ///
    /// The distinction is not cosmetic. An OSC 8 escape is only emitted when
    /// the console has a colour system, so with hyperlinks on a piped or
    /// `NO_COLOR` render drops every destination with nothing left to recover
    /// it from. That is why upstream's **`rich-cli` passes `hyperlinks=False`
    /// by default** and puts the OSC 8 form behind its opt-in `-y/--hyperlinks`
    /// flag; a CLI built on this crate should do the same:
    ///
    /// ```
    /// # use rich::markdown::Markdown;
    /// let opt_in = false; // set by `-y/--hyperlinks`
    /// let md = Markdown::new("A [link](https://example.com).").hyperlinks(opt_in);
    /// ```
    pub fn hyperlinks(mut self, hyperlinks: bool) -> Self {
        // The flag changes what the *text* of a paragraph or table cell is, not
        // just how it is painted, so the document has to be re-parsed.
        self.options.no_hyperlinks = !hyperlinks;
        self.reparse()
    }

    /// Justify every paragraph. Port of `Markdown(justify=…)`; by default
    /// paragraphs are left-justified. Headings keep their own alignment.
    pub fn justify(mut self, justify: Justify) -> Self {
        self.options.justify = Some(justify);
        self.reparse()
    }

    /// The root style every run of text is drawn in. Port of
    /// `Markdown(style=…)`, default `"none"`.
    pub fn style(mut self, style: Style) -> Self {
        self.options.style = Some(style).filter(|style| !style.is_null());
        self.reparse()
    }

    /// The theme for code blocks. Port of `Markdown(code_theme=…)`. Names are
    /// the highlighter's own: with the default, `syntect` theme names plus
    /// upstream's `ansi_dark` and `ansi_light` (see [DIVERGENCES #18](https://buchochelliq-labs.github.io/rs-rich-cli/DIVERGENCES/#18-syntax-highlighting-uses-syntect-not-pygments-non-byte-parity)).
    pub fn code_theme(mut self, theme: impl Into<String>) -> Self {
        self.options.code_theme = Some(theme.into());
        self.reparse()
    }

    /// Highlight inline code as `lexer`. Port of `Markdown(inline_code_lexer=…)`;
    /// by default inline code is not highlighted.
    pub fn inline_code_lexer(mut self, lexer: impl Into<String>) -> Self {
        self.options.inline_code_lexer = Some(lexer.into());
        self.reparse()
    }

    /// The theme for highlighted inline code. Port of
    /// `Markdown(inline_code_theme=…)`, defaulting to the code theme.
    pub fn inline_code_theme(mut self, theme: impl Into<String>) -> Self {
        self.options.inline_code_theme = Some(theme.into());
        self.reparse()
    }

    /// Highlight code blocks, and inline code when an
    /// [`inline_code_lexer`](Self::inline_code_lexer) is set, with `highlighter`
    /// instead of the console's default or the built-in engine (syntect with
    /// the `syntax` feature; without it, code blocks are plain unless a
    /// highlighter is given here or on the console, see [`Syntax`]).
    /// Theme names are then the highlighter's own.
    pub fn highlighter(mut self, highlighter: Arc<dyn CodeHighlighter>) -> Self {
        self.options.highlighter = Some(highlighter);
        self.reparse()
    }

    /// Let `renderer` draw fenced code blocks instead of highlighting them, for
    /// the languages it accepts (see [`FenceRenderer`]). Renderers are asked in
    /// the order they were added. Not in upstream, which always highlights; with
    /// none added, output is unchanged.
    pub fn fence_renderer(mut self, renderer: Arc<dyn FenceRenderer>) -> Self {
        self.options.fences.push(renderer);
        self.reparse()
    }

    fn reparse(mut self) -> Self {
        self.blocks = parse(&self.source, &self.options, MarkdownStyles::default_theme());
        self
    }
}

fn heading_level(level: HeadingLevel) -> usize {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// `Heading.LEVEL_ALIGN`: h1 is centred, every other level left-aligned.
fn heading_justify(level: usize) -> Justify {
    if level == 1 {
        Justify::Center
    } else {
        Justify::Left
    }
}

/// An inline style open on upstream's style stack, so its closing tag pops it.
#[derive(Clone, Copy, PartialEq)]
enum Inline {
    Strong,
    Emphasis,
    Strike,
    /// `link_open` with `hyperlinks=True`: `markdown.link_url` plus the target.
    Link,
    /// `<kbd>`.
    Kbd,
}

/// Pop the innermost open `kind`. Upstream's `leave_style` pops the top of
/// the stack, which is the same entry whenever the tags nest.
fn leave_inline(inline: &mut Vec<(Inline, Style)>, kind: Inline) {
    if let Some(index) = inline.iter().rposition(|(open, _)| *open == kind) {
        inline.remove(index);
    }
}

/// `markdown.link_url` plus the OSC 8 target, which is what upstream pushes for
/// a link when `hyperlinks=True` (`link_style += Style(link=href)`).
///
/// An empty destination (`[k]()`) gives no OSC 8 at all: upstream's
/// `Style(link="")` renders no hyperlink, as its link is falsy.
fn link_style(url: &str, link_url: &Style) -> Style {
    if url.is_empty() {
        link_url.clone()
    } else {
        link_url.clone().with_link(url.to_string())
    }
}

/// The bottom of upstream's style stack at this point in the parse: the
/// document `style`, then `markdown.block_quote` for each enclosing quote and
/// `markdown.item` for each enclosing list item, outermost first, as each
/// container's `on_enter` pushed it.
fn container_root(md: &MarkdownOptions, styles: &MarkdownStyles, stack: &[Frame]) -> Option<Style> {
    let mut root = md.style.clone();
    for frame in stack {
        match frame {
            Frame::Quote { .. } => root = push_style(root.as_ref(), &styles.block_quote),
            Frame::Item { .. } => root = push_style(root.as_ref(), &styles.item),
            Frame::List { .. } => {}
        }
    }
    root
}

/// Upstream's `MarkdownContext.style_stack.current`: the product of every style
/// open at this point, outermost first, each layer overriding the last.
///
/// The order is what makes an inline style compose rather than replace. A link
/// inside `**bold**` is `bold underline blue`, not plain `underline blue`; a
/// `` `code` `` inside a link keeps the link *and* takes cyan over the link's
/// blue. Applying only the innermost layer dropped the outer attributes, and —
/// worse — a link whose whole text was inline code lost its URL entirely.
///
/// `root` is [`container_root`], `block` the open paragraph's or heading's
/// style, `inline` the open inline styles in the order they opened, and
/// `extra` the run's own style (`markdown.code` for a code span), pushed last
/// because upstream enters it after the link.
fn stack_style(
    root: Option<&Style>,
    block: Option<&Style>,
    inline: &[(Inline, Style)],
    extra: Option<&Style>,
) -> Option<Style> {
    let mut current = root.cloned();
    let layers = block
        .into_iter()
        .chain(inline.iter().map(|(_, style)| style))
        .chain(extra);
    for layer in layers {
        current = push_style(current.as_ref(), layer);
    }
    current
}

/// The title upstream shows when an image has no alt text: the last path
/// component of its destination, `destination.strip("/").rsplit("/", 1)[-1]`.
///
/// Without it `![](logo.png)` rendered as a blank line — a badge row in a README
/// simply disappeared.
fn image_fallback_title(destination: &str) -> &str {
    let trimmed = destination.trim_matches('/');
    match trimmed.rsplit_once('/') {
        Some((_, last)) => last,
        None => trimmed,
    }
}

/// Assemble upstream's `Text.assemble("🌆 ", title, " ")` for one image.
///
/// `link` is the URL of an enclosing `[…](…)`, which upstream prefers over the
/// image's own destination (`self.link or self.destination`) so that a linked
/// badge points at the link, not at the picture.
///
/// With `hyperlinks` off the target is dropped entirely:
/// `ImageItem.__rich_console__` guards its `title.stylize(link_style)` behind
/// `if self.hyperlinks`, so the marker carries no OSC 8 escape at all.
fn image_text(
    destination: &str,
    alt: Text,
    link: Option<&str>,
    outer: Option<Style>,
    hyperlinks: bool,
) -> Text {
    // `ImageItem.on_text` appends the alt with `context.current_style`, so it
    // carries whatever was open around the image — a heading's style, and the
    // enclosing link's `markdown.link_url` for a badge wrapped in a link. The
    // fallback, `Text(destination…)`, is built bare: `# ![](a)` shows a plain
    // `a`.
    let mut title = if alt.plain().is_empty() {
        Text::new(image_fallback_title(destination))
    } else {
        let mut alt = alt;
        if let Some(style) = outer {
            let end = alt.plain().len();
            alt.stylize(style, 0, end);
        }
        alt
    };
    let end = title.plain().len();
    // `Style(link=self.link or self.destination or None)`: the enclosing link
    // wins, the image's own destination is the fallback, and neither being set
    // leaves the title unlinked.
    if hyperlinks {
        let target = link.filter(|link| !link.is_empty()).unwrap_or(destination);
        if !target.is_empty() {
            title.stylize(Style::new().with_link(target.to_string()), 0, end);
        }
    }
    let mut text = Text::new(IMAGE_MARKER).append_text(&title);
    text.append(" ", None);
    text
}

/// Where a finished block belongs: the innermost open item or quote, else the
/// document. A `List` frame holds entries rather than blocks, so content passes
/// straight through it to the item that owns it.
fn sink<'a>(document: &'a mut Vec<Block>, stack: &'a mut [Frame]) -> &'a mut Vec<Block> {
    match stack
        .iter()
        .rposition(|frame| matches!(frame, Frame::Item { .. } | Frame::Quote { .. }))
    {
        Some(index) => match &mut stack[index] {
            Frame::Item { blocks } | Frame::Quote { blocks } => blocks,
            Frame::List { .. } => unreachable!("rposition matched Item or Quote"),
        },
        None => document,
    }
}

/// How deep containers may nest before further nesting is flattened.
///
/// Rendering recurses once per level, so an unbounded document overflows the
/// stack and takes the process with it: 400 nested block quotes aborted with
/// STATUS_STACK_OVERFLOW, no output, after burning four seconds of CPU.
///
/// Upstream caps this too — markdown-it's `maxNesting` defaults to 20, which is
/// why it renders such a document rather than dying. Content past the cap is
/// kept; it simply stops indenting.
const MAX_NESTING: usize = 20;

/// Commit any pending inline text to the innermost open container.
///
/// A *tight* list item's text arrives as bare `Text` events with no enclosing
/// paragraph, so it sits in `current` until something closes it. Every
/// block-level start must call this first, or it overwrites that text — which
/// silently deleted the item's own content and reordered code blocks ahead of
/// the paragraph introducing them.
///
/// Returns whether that closed one of markdown-it's hidden paragraphs: the
/// buffer held text, or an image was lifted out of it (`image_in_buffer`).
/// Its `paragraph_close` sets upstream's `new_line`, which is what puts a
/// break above an image in a nested item (`- a\n  - ![]()`).
fn flush_pending(
    current: &mut Option<Text>,
    blocks: &mut Vec<Block>,
    stack: &mut [Frame],
    justify: Justify,
    image_in_buffer: &mut bool,
) -> bool {
    let touched = std::mem::take(image_in_buffer);
    let Some(mut text) = current.take() else {
        return false;
    };
    // A freshly opened item holds an empty buffer; committing it would emit a
    // blank block. One an image was lifted out of is a real (empty) paragraph
    // upstream, and keeps its row.
    if text.plain().is_empty() && !touched {
        return false;
    }
    text.set_justify(justify);
    sink(blocks, stack).push(Block::Text(text, None));
    true
}

/// Emit a literal `~` for a single-tilde span, into whichever buffer the
/// surrounding characters are going to.
///
/// Inside a link label the label text is buffered separately, so appending
/// straight to `current` put BOTH tildes in front of the label: `[~a~ label]`
/// rendered as `~~a label`, characters reordered rather than restyled. Outside
/// one the buffer may not be open yet, so it still has to be created — routing
/// through a plain `as_mut()` silently DROPPED the tilde instead.
fn push_tilde(
    current: &mut Option<Text>,
    table: &mut Option<TableAccum>,
    link_label: &mut Option<String>,
) {
    if let Some(label) = link_label.as_mut() {
        label.push('~');
    } else {
        inline_target(current, table).append("~", None);
    }
}

/// Append a soft/hard break to the open link label if one is being buffered,
/// else to the open text buffer if there is one.
fn append_break(
    current: Option<&mut Text>,
    link_label: Option<&mut String>,
    text: &str,
    style: Option<Style>,
) {
    if let Some(label) = link_label {
        label.push_str(text);
    } else if let Some(block) = current {
        block.append(text, style.map(Into::into));
    }
}

/// One inline token while pairing tildes: an untouched event, literal source
/// text, a `~~` delimiter, or a delimiter that has been paired.
enum Piece<'a> {
    Event(Event<'a>, std::ops::Range<usize>),
    Literal(std::ops::Range<usize>),
    Tilde(std::ops::Range<usize>),
    Open(std::ops::Range<usize>),
    Close(std::ops::Range<usize>),
}

/// A `~~` delimiter in markdown-it's `Delimiter` sense. `length` is always 0
/// for strikethrough (upstream disables the "rule of 3"), so it is omitted.
struct Delimiter {
    piece: usize,
    open: bool,
    close: bool,
    end: Option<usize>,
    /// Innermost emphasis/strong span containing the delimiter. markdown-it
    /// pairs `*`/`_` and `~` in one pass, and a matched pair's jump hides every
    /// delimiter inside it from later closers; tildes are never paired across
    /// an emphasis span here for the same reason (see [DIVERGENCES §21](https://buchochelliq-labs.github.io/rs-rich-cli/DIVERGENCES/#21-strikethrough-across-emphasis-narrowed-in-0010)).
    emphasis: usize,
}

fn is_md_ascii_punct(c: char) -> bool {
    c.is_ascii_punctuation()
}

/// markdown-it's `isPunctChar`: ASCII punctuation or a Unicode punctuation
/// category. `char::is_ascii_punctuation` plus general punctuation/symbols is
/// the closest std-only equivalent.
fn is_punct_char(c: char) -> bool {
    c.is_ascii_punctuation() || (!c.is_alphanumeric() && !c.is_whitespace() && !c.is_control())
}

/// Port of markdown-it's `StateInline.scanDelims` for a tilde run
/// (`canSplitWord = True`), returning `(can_open, can_close)`.
fn scan_delims(last: char, next: char) -> (bool, bool) {
    let last_punct = is_md_ascii_punct(last) || is_punct_char(last);
    let next_punct = is_md_ascii_punct(next) || is_punct_char(next);
    let last_space = last.is_whitespace();
    let next_space = next.is_whitespace();
    let left_flanking = !(next_space || (next_punct && !(last_space || last_punct)));
    let right_flanking = !(last_space || (last_punct && !(next_space || next_punct)));
    (left_flanking, right_flanking)
}

/// Port of markdown-it's `balance_pairs.processDelimiters` for one delimiter
/// list (a single marker, lengths 0).
fn process_delimiters(delimiters: &mut [Delimiter]) {
    if delimiters.is_empty() {
        return;
    }
    // `openersBottom[marker]`, indexed by `closer.open ? 3 : 0` (length % 3 = 0).
    let mut openers_bottom = [-1isize; 6];
    let mut header = 0usize;
    let mut last_piece: isize = -2;
    let mut jumps: Vec<usize> = Vec::with_capacity(delimiters.len());
    for closer_index in 0..delimiters.len() {
        jumps.push(0);
        if last_piece != delimiters[closer_index].piece as isize - 1 {
            header = closer_index;
        }
        last_piece = delimiters[closer_index].piece as isize;
        if !delimiters[closer_index].close {
            continue;
        }
        let slot = if delimiters[closer_index].open { 3 } else { 0 };
        let min_opener = openers_bottom[slot];
        let mut opener_index = header as isize - jumps[header] as isize - 1;
        let mut new_min = opener_index;
        while opener_index > min_opener {
            let i = opener_index as usize;
            let usable = delimiters[i].open
                && delimiters[i].end.is_none()
                && delimiters[i].emphasis == delimiters[closer_index].emphasis;
            if usable {
                let last_jump = if i > 0 && !delimiters[i - 1].open {
                    jumps[i - 1] + 1
                } else {
                    0
                };
                jumps[closer_index] = closer_index - i + last_jump;
                jumps[i] = last_jump;
                delimiters[closer_index].open = false;
                delimiters[i].end = Some(closer_index);
                delimiters[i].close = false;
                new_min = -1;
                last_piece = -2;
                break;
            }
            opener_index -= jumps[i] as isize + 1;
        }
        if new_min != -1 {
            openers_bottom[slot] = new_min;
        }
    }
}

/// A link or image whose destination markdown-it's `validateLink` refuses.
enum Rejected {
    /// `<javascript:…>`: the whole autolink is literal text.
    Autolink,
    /// `[label](…)` / `![alt](…)`: the brackets and destination are literal,
    /// the label still parses. `range` is the whole link's source; `last_end`
    /// where its last inner event ended (the closing `]` follows it).
    Bracket {
        range: std::ops::Range<usize>,
        last_end: usize,
    },
}

/// Un-link destinations markdown-it would refuse (`validateLink`): upstream's
/// link, image and autolink rules fail on them, so the source stays text —
/// `[j](javascript:x)` prints as written, with only its label's own inline
/// markup (emphasis, code…) still parsed. pulldown-cmark makes a link of any
/// destination, so the refused ones are turned back into their source here.
///
/// A refused *reference definition* (`[1]: javascript:x`) is not recovered
/// ([DIVERGENCES #24](https://buchochelliq-labs.github.io/rs-rich-cli/DIVERGENCES/#24-a-refused-markdown-reference-definition-is-not-printed-resolved-in-0022)): pulldown-cmark consumes the definition line, which
/// upstream prints as a paragraph. The link using it does print as literal text.
fn reject_invalid_links<'a>(
    source: &'a str,
    events: impl Iterator<Item = (Event<'a>, std::ops::Range<usize>)>,
) -> Vec<(Event<'a>, std::ops::Range<usize>)> {
    let literal = |range: std::ops::Range<usize>| {
        (Event::Text(CowStr::Borrowed(&source[range.clone()])), range)
    };
    let mut out = Vec::new();
    // One entry per open link or image: `None` when it is kept.
    let mut open: Vec<Option<Rejected>> = Vec::new();
    for (event, range) in events {
        let href = match &event {
            Event::Start(Tag::Link {
                link_type: LinkType::Email,
                dest_url,
                ..
            }) => Some(normalize_link(&format!("mailto:{dest_url}"))),
            Event::Start(Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. }) => {
                Some(normalize_link(dest_url))
            }
            _ => None,
        };
        let pushed = match (&event, href) {
            (_, Some(href)) if validate_link(&href) => {
                open.push(None);
                vec![(event, range.clone())]
            }
            (
                Event::Start(Tag::Link {
                    link_type: LinkType::Autolink | LinkType::Email,
                    ..
                }),
                Some(_),
            ) => {
                open.push(Some(Rejected::Autolink));
                vec![literal(range.clone())]
            }
            (Event::Start(tag), Some(_)) => {
                let opener = if matches!(tag, Tag::Image { .. }) {
                    2
                } else {
                    1
                };
                let opener = range.start..(range.start + opener).min(range.end);
                open.push(Some(Rejected::Bracket {
                    range: range.clone(),
                    last_end: opener.end,
                }));
                vec![literal(opener)]
            }
            (Event::End(TagEnd::Link | TagEnd::Image), _) => match open.pop() {
                Some(Some(Rejected::Autolink)) => Vec::new(),
                Some(Some(Rejected::Bracket { range, last_end })) => {
                    vec![literal(last_end.min(range.end)..range.end)]
                }
                Some(None) | None => vec![(event, range.clone())],
            },
            // The text inside a refused autolink is already in its literal.
            _ if matches!(open.last(), Some(Some(Rejected::Autolink))) => Vec::new(),
            _ => vec![(event, range.clone())],
        };
        for (_, pushed_range) in &pushed {
            for entry in open.iter_mut() {
                if let Some(Rejected::Bracket { last_end, .. }) = entry {
                    *last_end = (*last_end).max(pushed_range.end);
                }
            }
        }
        out.extend(pushed);
    }
    out
}

/// Turn a GFM table that markdown-it would not accept back into a paragraph.
///
/// pulldown-cmark's delimiter row is laxer than markdown-it's (`table.py`):
/// it takes a cell of a lone `:` (`a|b` over `-|:`), where markdown-it wants
/// every cell to match `^:?-+:?$`, no empty cell between two others, and as
/// many cells as the header row. A rejected table is re-parsed as ordinary
/// text (tables off), with its offsets moved back into `source`.
///
/// Inside a list or quote the range's later lines carry the container's
/// markers (`> `, the item's indent), which a standalone parse would read as
/// new containers; they are stripped first, up to the column the table
/// starts at, and the offsets map back through them.
fn reject_invalid_tables<'a>(
    source: &'a str,
    events: impl Iterator<Item = (Event<'a>, std::ops::Range<usize>)>,
) -> Vec<(Event<'a>, std::ops::Range<usize>)> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut skipping = false;
    for (event, range) in events {
        if skipping {
            if matches!(event, Event::End(TagEnd::Table)) {
                skipping = false;
            }
            continue;
        }
        match &event {
            Event::Start(Tag::BlockQuote(_) | Tag::List(_) | Tag::FootnoteDefinition(_)) => {
                depth += 1
            }
            Event::End(TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::FootnoteDefinition) => {
                depth = depth.saturating_sub(1)
            }
            Event::Start(Tag::Table(_)) => {
                let (table, offsets) = strip_container_prefixes(source, range.clone(), depth);
                let mut lines = table.split('\n');
                let header = lines.next().unwrap_or("");
                let delimiter = lines.next().unwrap_or("");
                if !markdown_it_table_start(header, delimiter) {
                    let at = |inner: usize| offsets.get(inner).copied().unwrap_or(range.end);
                    let events: Vec<_> = Parser::new_ext(&table, Options::empty())
                        .into_offset_iter()
                        .map(|(event, inner)| (event.into_static(), at(inner.start)..at(inner.end)))
                        .collect();
                    out.extend(events);
                    skipping = true;
                    continue;
                }
            }
            _ => {}
        }
        out.push((event, range));
    }
    out
}

/// The source of a table at `range`, with the container markers of its
/// later lines removed when it is nested (`depth > 0`): leading spaces and
/// `>` up to the column the table's first line starts at. Also returns, for
/// each byte of the result (and one past its end), the offset in `source`.
fn strip_container_prefixes(
    source: &str,
    range: std::ops::Range<usize>,
    depth: usize,
) -> (String, Vec<usize>) {
    let line_start = source[..range.start].rfind('\n').map_or(0, |i| i + 1);
    let indent = if depth == 0 {
        0
    } else {
        range.start - line_start
    };
    let mut text = String::with_capacity(range.len());
    let mut offsets = Vec::with_capacity(range.len() + 1);
    let mut at = range.start;
    for (index, line) in source[range.clone()].split_inclusive('\n').enumerate() {
        let mut skip = 0;
        if index > 0 {
            for byte in line.bytes().take(indent) {
                if byte == b' ' || byte == b'>' {
                    skip += 1;
                } else {
                    break;
                }
            }
        }
        text.push_str(&line[skip..]);
        offsets.extend(at + skip..at + line.len());
        at += line.len();
    }
    offsets.push(range.end);
    (text, offsets)
}

/// markdown-it's test for a table start (`rules_block/table.py`): the
/// delimiter row's characters, each of its cells, and the header's cell count.
fn markdown_it_table_start(header: &str, delimiter: &str) -> bool {
    let is_space = |c: char| c == ' ' || c == '\t';
    let is_delimiter_char = |c: char| matches!(c, '|' | '-' | ':');
    let delimiter = delimiter
        .trim_end_matches('\r')
        .trim_start_matches(is_space);
    let mut chars = delimiter.chars();
    let (Some(first), Some(second)) = (chars.next(), chars.next()) else {
        return false;
    };
    if !is_delimiter_char(first)
        || !(is_delimiter_char(second) || is_space(second))
        || (first == '-' && is_space(second))
        || !chars.all(|c| is_delimiter_char(c) || is_space(c))
    {
        return false;
    }
    let columns: Vec<&str> = delimiter.split('|').collect();
    let mut aligns = 0usize;
    for (index, column) in columns.iter().enumerate() {
        let cell = column.trim_matches(crate::text::is_python_space);
        if cell.is_empty() {
            if index == 0 || index == columns.len() - 1 {
                continue;
            }
            return false;
        }
        let dashes = cell.trim_start_matches(':');
        let dashes = dashes.strip_suffix(':').unwrap_or(dashes);
        let leading = cell.len() - cell.trim_start_matches(':').len();
        if leading > 1 || dashes.is_empty() || !dashes.bytes().all(|b| b == b'-') {
            return false;
        }
        aligns += 1;
    }
    let header = header
        .trim_end_matches('\r')
        .trim_matches(crate::text::is_python_space);
    if !header.contains('|') {
        return false;
    }
    // `escapedSplit`: a `\|` stays in its cell.
    let mut cells: Vec<String> = vec![String::new()];
    let mut escaped = false;
    for c in header.chars() {
        if c == '|' && !escaped {
            cells.push(String::new());
        } else {
            let cell = cells.last_mut().expect("a cell");
            if c == '|' {
                cell.pop();
            }
            cell.push(c);
        }
        escaped = c == '\\';
    }
    if cells.first().is_some_and(String::is_empty) {
        cells.remove(0);
    }
    if cells.last().is_some_and(String::is_empty) {
        cells.pop();
    }
    !cells.is_empty() && cells.len() == aligns
}

/// Pair tilde runs the way upstream's markdown-it does (its `strikethrough`
/// tokenize + `balance_pairs` + postProcess), over pulldown-cmark events parsed
/// *without* strikethrough.
///
/// Per inline run (a paragraph, heading, table cell or tight list item, with a
/// link label as its own nested scope, as markdown-it scopes delimiters per
/// opening token): each run of two or more tildes in literal text becomes an
/// optional leading `~` (odd runs) plus `~~` delimiters; paired delimiters turn
/// into `Strikethrough` events, and a lone `~` left before a closer moves after
/// it. `a ~~~x~~~ b` renders `a ~` + struck `x` + `~ b`, as upstream does.
fn pair_strikethrough<'a>(
    source: &'a str,
    events: impl Iterator<Item = (Event<'a>, std::ops::Range<usize>)>,
) -> Vec<(Event<'a>, std::ops::Range<usize>)> {
    let mut pieces: Vec<Piece<'a>> = Vec::new();
    // Delimiter lists: one per open scope; a link pushes a nested one.
    let mut scopes: Vec<Vec<Delimiter>> = vec![Vec::new()];
    let mut finished: Vec<Vec<Delimiter>> = Vec::new();
    let mut emphasis_stack: Vec<usize> = Vec::new();
    let mut next_emphasis = 1usize;
    let mut in_code = false;
    let mut in_cell = false;
    let mut image_depth = 0usize;
    // markdown-it's autolink rule consumes `<…>` whole, so tildes inside one
    // are never delimiters.
    let mut in_autolink = false;

    let neighbour = |c: Option<char>, in_cell: bool| match c {
        None => ' ',
        // markdown-it parses a trimmed cell, so a pipe reads as the edge.
        Some('|') if in_cell => ' ',
        Some(c) => c,
    };

    for (event, range) in events {
        if image_depth > 0 {
            match &event {
                Event::Start(Tag::Image { .. }) => image_depth += 1,
                Event::End(TagEnd::Image) => image_depth -= 1,
                _ => {}
            }
            pieces.push(Piece::Event(event, range));
            continue;
        }
        match &event {
            Event::Text(text) if !in_code && !in_autolink && **text == source[range.clone()] => {
                // Merge with a directly preceding literal so a run split across
                // two text events is scanned as one.
                let bytes = source.as_bytes();
                let mut literal_from = range.start;
                let mut at = range.start;
                if let Some(Piece::Literal(previous)) = pieces.last()
                    && previous.end == range.start
                {
                    literal_from = previous.start;
                    // The previous literal holds no run of two or more
                    // tildes (those became pieces), so only a run at its
                    // very end can continue into this event. Rescanning
                    // the whole literal made `[` * 20000 — one text
                    // event per bracket — quadratic.
                    at = previous.end;
                    while at > previous.start && bytes[at - 1] == b'~' {
                        at -= 1;
                    }
                    pieces.pop();
                }
                let end = range.end;
                while at < end {
                    if bytes[at] != b'~' {
                        at += 1;
                        continue;
                    }
                    let run_start = at;
                    while at < end && bytes[at] == b'~' {
                        at += 1;
                    }
                    let length = at - run_start;
                    if length < 2 {
                        continue;
                    }
                    if literal_from < run_start {
                        pieces.push(Piece::Literal(literal_from..run_start));
                    }
                    let last = neighbour(source[..run_start].chars().next_back(), in_cell);
                    let next = neighbour(source[at..].chars().next(), in_cell);
                    let (open, close) = scan_delims(last, next);
                    let mut from = run_start;
                    if length % 2 == 1 {
                        pieces.push(Piece::Literal(from..from + 1));
                        from += 1;
                    }
                    let emphasis = emphasis_stack.last().copied().unwrap_or(0);
                    while from < at {
                        pieces.push(Piece::Tilde(from..from + 2));
                        scopes.last_mut().expect("scope").push(Delimiter {
                            piece: pieces.len() - 1,
                            open,
                            close,
                            end: None,
                            emphasis,
                        });
                        from += 2;
                    }
                    literal_from = at;
                }
                if literal_from < end {
                    pieces.push(Piece::Literal(literal_from..end));
                }
                continue;
            }
            Event::Start(Tag::Emphasis | Tag::Strong) => {
                emphasis_stack.push(next_emphasis);
                next_emphasis += 1;
            }
            Event::End(TagEnd::Emphasis | TagEnd::Strong) => {
                emphasis_stack.pop();
            }
            Event::Start(Tag::Link { link_type, .. }) => {
                in_autolink = matches!(link_type, LinkType::Autolink | LinkType::Email);
                scopes.push(Vec::new());
            }
            Event::End(TagEnd::Link) => {
                in_autolink = false;
                if scopes.len() > 1 {
                    finished.push(scopes.pop().expect("link scope"));
                }
            }
            Event::Start(Tag::Image { .. }) => image_depth = 1,
            Event::Text(_)
            | Event::Code(_)
            | Event::InlineHtml(_)
            | Event::SoftBreak
            | Event::HardBreak
            | Event::FootnoteReference(_)
            | Event::InlineMath(_) => {}
            // Anything else is block structure: the inline run ends here.
            _ => {
                match &event {
                    Event::Start(Tag::CodeBlock(_)) => in_code = true,
                    Event::End(TagEnd::CodeBlock) => in_code = false,
                    Event::Start(Tag::TableCell) => in_cell = true,
                    Event::End(TagEnd::TableCell) => in_cell = false,
                    _ => {}
                }
                finished.append(&mut scopes);
                scopes.push(Vec::new());
                emphasis_stack.clear();
            }
        }
        pieces.push(Piece::Event(event, range));
    }
    finished.append(&mut scopes);

    // Pair, then mark: markdown-it's strikethrough `_postProcess`.
    let mut lone_markers: Vec<usize> = Vec::new();
    for mut delimiters in finished {
        process_delimiters(&mut delimiters);
        for delimiter in &delimiters {
            let Some(end) = delimiter.end else { continue };
            let closer = delimiters[end].piece;
            if let Piece::Tilde(range) = &pieces[delimiter.piece] {
                pieces[delimiter.piece] = Piece::Open(range.clone());
            }
            if let Piece::Tilde(range) = &pieces[closer] {
                pieces[closer] = Piece::Close(range.clone());
            }
            if let Some(Piece::Literal(range)) = closer.checked_sub(1).map(|i| &pieces[i])
                && &source[range.clone()] == "~"
            {
                lone_markers.push(closer - 1);
            }
        }
    }
    // An odd run is split as `~` + `~~`…, so a closer can leave its lone `~`
    // in front of it: move it after the closing tags.
    while let Some(i) = lone_markers.pop() {
        let mut j = i + 1;
        while j < pieces.len() && matches!(pieces[j], Piece::Close(_)) {
            j += 1;
        }
        j -= 1;
        if i != j {
            pieces.swap(i, j);
        }
    }

    // markdown-it's `fragments_join`: adjacent text tokens become one, so a
    // run like `a ~` renders as a single span rather than one per piece.
    let mut out: Vec<(Event<'a>, std::ops::Range<usize>)> = Vec::with_capacity(pieces.len());
    for piece in pieces {
        let (event, range) = match piece {
            Piece::Event(event, range) => (event, range),
            Piece::Literal(range) | Piece::Tilde(range) => {
                (Event::Text(CowStr::Borrowed(&source[range.clone()])), range)
            }
            Piece::Open(range) => (Event::Start(Tag::Strikethrough), range),
            Piece::Close(range) => (Event::End(TagEnd::Strikethrough), range),
        };
        if let (Event::Text(text), Some((Event::Text(previous), previous_range))) =
            (&event, out.last_mut())
        {
            let mut joined = previous.to_string();
            joined.push_str(text);
            *previous = CowStr::Boxed(joined.into_boxed_str());
            *previous_range =
                previous_range.start.min(range.start)..previous_range.end.max(range.end);
            continue;
        }
        out.push((event, range));
    }
    out
}

/// markdown-it keeps a reference definition only when `validateLink` takes
/// its destination; a refused one (`[1]: javascript:x`) is ordinary paragraph
/// text. pulldown-cmark consumes every definition, so the `[` of each refused
/// one is escaped and the source parsed again: the line then prints as the
/// paragraph markdown-it prints, and links to the label stay literal. `None`
/// when no definition is refused.
fn escape_refused_definitions(source: &str) -> Option<String> {
    let parser = Parser::new_ext(source, Options::ENABLE_TABLES);
    let mut starts: Vec<usize> = parser
        .reference_definitions()
        .iter()
        .filter(|(_, def)| !validate_link(&normalize_link(&def.dest)))
        .filter_map(|(_, def)| {
            source[def.span.clone()]
                .find('[')
                .map(|at| def.span.start + at)
        })
        .collect();
    if starts.is_empty() {
        return None;
    }
    starts.sort_unstable();
    let mut escaped = String::with_capacity(source.len() + starts.len());
    let mut from = 0;
    for start in starts {
        escaped.push_str(&source[from..start]);
        escaped.push('\\');
        from = start;
    }
    escaped.push_str(&source[from..]);
    Some(escaped)
}

/// Whether a list item's source is its marker alone (`-`, `2)`), which
/// markdown-it gives no paragraph, as against an item whose inline content
/// prints as nothing (`- ![]()`), which still has one.
fn is_bare_item(item: &str) -> bool {
    let rest = item.trim_start();
    let rest = rest.strip_prefix(['-', '*', '+']).unwrap_or_else(|| {
        let digits = rest.trim_start_matches(|c: char| c.is_ascii_digit());
        digits.strip_prefix(['.', ')']).unwrap_or(rest)
    });
    rest.trim().is_empty()
}

/// markdown-it lets a table interrupt a paragraph (`a\nb|c\n-|-` is a
/// paragraph `a` and then a table); pulldown-cmark does not, and keeps the
/// lines in the paragraph. A blank line is put before each such header row in
/// a top-level paragraph and the source parsed again. `None` when there is
/// none.
fn split_paragraph_tables(source: &str) -> Option<String> {
    let mut depth = 0usize;
    let mut starts: Vec<usize> = Vec::new();
    for (event, range) in Parser::new_ext(source, Options::ENABLE_TABLES).into_offset_iter() {
        match event {
            Event::Start(Tag::BlockQuote(_) | Tag::List(_) | Tag::FootnoteDefinition(_)) => {
                depth += 1
            }
            Event::End(TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::FootnoteDefinition) => {
                depth = depth.saturating_sub(1)
            }
            // A setext heading's lines are paragraph lines until its
            // underline, and markdown-it's table interrupts those too
            // (`~\na|b\n-|-\n-`: the last row reads as an underline here).
            Event::Start(Tag::Paragraph | Tag::Heading { .. }) if depth == 0 => {
                let lines: Vec<(usize, &str)> = source[range.clone()]
                    .split_inclusive('\n')
                    .scan(range.start, |at, line| {
                        let start = *at;
                        *at += line.len();
                        Some((start, line.trim_end_matches('\n')))
                    })
                    .collect();
                for pair in lines.windows(2).skip(1) {
                    let (start, header) = pair[0];
                    let delimiter = pair[1].1;
                    let indent = delimiter.len() - delimiter.trim_start_matches(' ').len();
                    if indent < 4 && markdown_it_table_start(header, delimiter) {
                        starts.push(start);
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    if starts.is_empty() {
        return None;
    }
    let mut split = String::with_capacity(source.len() + starts.len());
    let mut from = 0;
    for start in starts {
        split.push_str(&source[from..start]);
        split.push('\n');
        from = start;
    }
    split.push_str(&source[from..]);
    Some(split)
}

/// Two table rows markdown-it's `table` rule accepts and pulldown-cmark does
/// not, rewritten into forms pulldown-cmark reads the same way:
///
/// - a delimiter row with no pipe (`|d\n--`, one column): markdown-it splits
///   it on `|` like any other, while pulldown-cmark reads a setext heading or
///   a paragraph. A `|` goes in front of its first character.
/// - a body row of a lone pipe (`|`): markdown-it's `escapedSplit` leaves no
///   cells and the row is filled with empty ones, while pulldown-cmark ends the
///   table there. It becomes `| |`.
///
/// Parsed again after each rewrite, since the first can make a table that the
/// second then continues. `None` when nothing changed.
fn pipe_markdown_it_table_rows(source: &str) -> Option<String> {
    // Each rewrite adds a byte to a table row; bound the passes anyway.
    const MAX_PASSES: usize = 64;
    let mut rewritten: Option<String> = None;
    for _ in 0..MAX_PASSES {
        let text = rewritten.as_deref().unwrap_or(source);
        let Some((at, insert)) = next_table_row_rewrite(text) else {
            break;
        };
        let mut next = String::with_capacity(text.len() + 1);
        next.push_str(&text[..at]);
        next.push_str(insert);
        next.push_str(&text[at..]);
        rewritten = Some(next);
    }
    rewritten
}

/// The first rewrite [`pipe_markdown_it_table_rows`] makes: a byte offset and
/// the text to insert there.
fn next_table_row_rewrite(source: &str) -> Option<(usize, &'static str)> {
    let indent = |line: &str| line.len() - line.trim_start_matches(' ').len();
    let mut depth = 0usize;
    let mut table_start = 0usize;
    for (event, range) in Parser::new_ext(source, Options::ENABLE_TABLES).into_offset_iter() {
        match event {
            Event::Start(Tag::BlockQuote(_) | Tag::List(_) | Tag::FootnoteDefinition(_)) => {
                depth += 1
            }
            Event::End(TagEnd::BlockQuote(_) | TagEnd::List(_) | TagEnd::FootnoteDefinition) => {
                depth = depth.saturating_sub(1)
            }
            Event::Start(Tag::Paragraph | Tag::Heading { .. }) => {
                let (text, offsets) = strip_container_prefixes(source, range.clone(), depth);
                let lines: Vec<(usize, &str)> = text
                    .split_inclusive('\n')
                    .scan(0, |at, line| {
                        let start = *at;
                        *at += line.len();
                        Some((start, line.trim_end_matches(['\n', '\r'])))
                    })
                    .collect();
                for pair in lines.windows(2) {
                    let header = pair[0].1;
                    let (start, delimiter) = pair[1];
                    if indent(delimiter) < 4
                        && !delimiter.contains('|')
                        && markdown_it_table_start(header, delimiter)
                    {
                        return offsets.get(start + indent(delimiter)).map(|&at| (at, "|"));
                    }
                }
            }
            Event::Start(Tag::Table(_)) => table_start = range.start,
            Event::End(TagEnd::Table) => {
                // The line after the table's last row.
                let mut end = range.end;
                if end > 0 && source.as_bytes()[end - 1] != b'\n' {
                    end += source[end..].find('\n')? + 1;
                }
                let line_end = source[end..].find('\n').map_or(source.len(), |i| end + i);
                if line_end == end {
                    continue;
                }
                let (text, offsets) =
                    strip_container_prefixes(source, table_start..line_end, depth);
                let start = text.rfind('\n').map_or(0, |i| i + 1);
                let row = text[start..].trim_end_matches('\r');
                if indent(row) < 4 && row.trim_matches([' ', '\t']) == "|" {
                    let pipe = start + row.find('|').expect("a pipe");
                    return offsets.get(pipe + 1).map(|&at| (at, " |"));
                }
            }
            _ => {}
        }
    }
    None
}

fn parse(source: &str, md: &MarkdownOptions, styles: &MarkdownStyles) -> Vec<Block> {
    let piped = pipe_markdown_it_table_rows(source);
    let source = piped.as_deref().unwrap_or(source);
    let split = split_paragraph_tables(source);
    let source = split.as_deref().unwrap_or(source);
    // Again for the tables the split has just let start.
    let repiped = pipe_markdown_it_table_rows(source);
    let source = repiped.as_deref().unwrap_or(source);
    let escaped = escape_refused_definitions(source);
    let source = escaped.as_deref().unwrap_or(source);
    let hyperlinks = !md.no_hyperlinks;
    let paragraph_justify = md.justify.unwrap_or(Justify::Left);
    let mut blocks: Vec<Block> = Vec::new();
    let mut current: Option<Text> = None;
    // The open paragraph's or heading's style (`markdown.paragraph`,
    // `markdown.h<n>`), which sits on the stack over the containers' styles.
    let mut block_style: Option<Style> = None;
    // The open heading's level, for its block (semantic regions only).
    let mut heading_open: Option<u8> = None;
    let mut justify = Justify::Left;
    // The open inline styles, in the order they opened.
    let mut inline: Vec<(Inline, Style)> = Vec::new();
    // Depth of single-tilde spans currently open; their delimiters are re-emitted
    // as literal text so the run is not styled.
    let mut single_tilde = 0usize;
    // Open containers, innermost last. Markdown nests, so this has to be a
    // stack: with flat slots, any nested block overwrote its parent's pending
    // content and the parent then emitted nothing.
    let mut stack: Vec<Frame> = Vec::new();
    // Containers past MAX_NESTING are not pushed; these count them so the
    // matching End events unwind symmetrically and the stack stays balanced.
    let mut suppressed = 0usize;
    let mut item_suppressed = 0usize;
    // (language, accumulated source) while inside a code block.
    let mut code: Option<(String, String)> = None;
    // The destination URL while inside a link.
    let mut link: Option<String> = None;
    // Inside an autolink (`<http://…>`, `<user@host>`), whose text is shown
    // normalised.
    let mut autolink = false;
    // The label of the open link, when hyperlinks are off. Upstream pushes a
    // `Link` **element** at `link_close`-time rather than a style, so every
    // token in between is captured by it instead of by the paragraph, and only
    // `element.text.plain` is re-emitted at the close. That is why the label's
    // own emphasis is lost: `[**bold** label](u)` prints an unbolded
    // `bold label`. `None` whenever hyperlinks are on, where the label is
    // styled in place and this buffer must stay out of the way.
    let mut link_label: Option<String> = None;
    // Destination of the image being parsed, and the source span of its alt.
    let mut image: Option<String> = None;
    let mut image_span: Option<(usize, usize)> = None;
    // Upstream's `new_line` flag: set by every element that closes, cleared by
    // an image (`ImageItem.new_line = False`) and by a rule. Only images read
    // it, and it is why one lifted out of the *second* list item gets a blank
    // row above it while one lifted out of the first does not.
    let mut new_line = false;
    // Whether an image was lifted out of the open paragraph buffer, which
    // markdown-it still closes as a paragraph (see [`flush_pending`]).
    let mut image_in_buffer = false;
    // The table being assembled while inside a GFM table.
    let mut table: Option<TableAccum> = None;

    // Strikethrough is *not* enabled in pulldown-cmark: it pairs tilde runs by
    // GFM rules (equal-length runs, single tildes allowed), while upstream's
    // markdown-it splits runs into `~~` delimiters and pairs those. The
    // tildes arrive as literal text and `pair_strikethrough` reproduces
    // markdown-it's pairing, emitting ordinary `Strikethrough` events whose
    // range is the `~~` delimiter.
    let options = Options::ENABLE_TABLES;
    let events = Parser::new_ext(source, options).into_offset_iter();
    let events = reject_invalid_tables(source, events);
    let events = reject_invalid_links(source, events.into_iter());
    for (event, range) in pair_strikethrough(source, events.into_iter()) {
        // Everything between an image's brackets is its alt text, and upstream
        // takes that from the *raw* markdown (`token.content`) rather than from
        // parsed inline events: `![alt *em*](u)` shows `alt *em*`, asterisks and
        // all. Widening the source span is the only way back to the literal
        // text once pulldown-cmark has turned the markers into events.
        if image.is_some() && !matches!(event, Event::End(TagEnd::Image)) {
            image_span = Some(match image_span {
                Some((start, end)) => (start.min(range.start), end.max(range.end)),
                None => (range.start, range.end),
            });
            continue;
        }
        // Upstream's `new_line = element.new_line` bookkeeping, which runs for
        // every element that closes. Everything declares `new_line = True`
        // except an image and a rule. Images and closing quotes read the
        // preceding value before their own closing event changes it.
        let preceding_new_line = new_line;
        match &event {
            Event::End(
                TagEnd::Paragraph
                | TagEnd::Heading(_)
                | TagEnd::List(_)
                | TagEnd::Item
                | TagEnd::BlockQuote(_)
                | TagEnd::CodeBlock
                | TagEnd::Table
                | TagEnd::TableHead
                | TagEnd::TableRow
                | TagEnd::TableCell
                | TagEnd::HtmlBlock,
            ) => new_line = true,
            Event::Rule => new_line = false,
            _ => {}
        }
        match event {
            // A block start like any other: commit a tight item's text, or
            // drop the empty buffer a fresh item opened. markdown-it gives
            // `* <x>` an `html_block` and no paragraph, so no bullet row.
            Event::Start(Tag::HtmlBlock) => {
                new_line |= flush_pending(
                    &mut current,
                    &mut blocks,
                    &mut stack,
                    paragraph_justify,
                    &mut image_in_buffer,
                );
            }
            Event::End(TagEnd::HtmlBlock) => {
                sink(&mut blocks, &mut stack).push(Block::Html);
            }
            Event::Rule => {
                flush_pending(
                    &mut current,
                    &mut blocks,
                    &mut stack,
                    paragraph_justify,
                    &mut image_in_buffer,
                );
                // `HorizontalRule.new_line = False`, after the paragraph it
                // closed.
                new_line = false;
                sink(&mut blocks, &mut stack).push(Block::Rule);
            }
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                ..
            }) => {
                // An email autolink (`<user@example.org>`) carries a `mailto:`
                // destination in CommonMark, but pulldown-cmark leaves the
                // scheme to the renderer and hands us the bare address. Adding
                // it is what makes the destination a usable URL — upstream's
                // markdown-it puts it in the `href` itself.
                //
                // Every destination then goes through markdown-it's
                // `normalizeLink` (percent-encoding, punycoded host), as
                // upstream's does before rich ever sees it; pulldown-cmark
                // passes it through raw, control characters included.
                link = Some(normalize_link(&match link_type {
                    LinkType::Email => format!("mailto:{dest_url}"),
                    _ => dest_url.to_string(),
                }));
                // An autolink's text is its destination, which markdown-it
                // shows through `normalizeLinkText` instead.
                autolink = matches!(link_type, LinkType::Autolink | LinkType::Email);
                if hyperlinks {
                    // `context.enter_style(link_style)`, in nesting order with
                    // the inline tags around and inside it.
                    if let Some(url) = &link {
                        inline.push((Inline::Link, link_style(url, &styles.link_url)));
                    }
                } else {
                    link_label = Some(String::new());
                }
            }
            Event::End(TagEnd::Link) => {
                autolink = false;
                if hyperlinks {
                    leave_inline(&mut inline, Inline::Link);
                }
                let url = link.take();
                let label = link_label.take();
                // `hyperlinks=False`: upstream flushes the buffered label under
                // `markdown.link` and then writes the destination out after it —
                // `A link (https://example.com) here.`
                //
                // Emitting nothing here (our only behaviour before) loses the
                // URL outright the moment the console has no colour system, and
                // a pipe has no OSC 8 escape to recover it from. `rich -m`
                // passes `hyperlinks=False`, so that was every URL in every
                // redirected render.
                if let Some(url) = url.filter(|_| !hyperlinks) {
                    let label = label.unwrap_or_default();
                    // In a table cell the URL is part of the cell's text, so it
                    // counts towards the column width, as upstream measures it.
                    let block = inline_target(&mut current, &mut table);
                    let root = container_root(md, styles, &stack);
                    let layer = |style: Option<&Style>| {
                        stack_style(root.as_ref(), block_style.as_ref(), &inline, style)
                    };
                    // An empty label appends a zero-length span upstream,
                    // which renders as nothing at all.
                    if !label.is_empty() {
                        block.append(&label, layer(Some(&styles.link)).map(Into::into));
                    }
                    block.append(" (", layer(None).map(Into::into));
                    block.append(&url, layer(Some(&styles.link_url)).map(Into::into));
                    block.append(")", layer(None).map(Into::into));
                }
            }
            // Images are emitted immediately rather than appended to their
            // parent element. `TableDataElement` uses that same base
            // `on_child_close`, so an image in a cell is hoisted above the
            // eventual table and contributes no text to the cell.
            Event::Start(Tag::Image { dest_url, .. }) => {
                image = Some(normalize_link(&dest_url));
                image_span = None;
            }
            Event::End(TagEnd::Image) => {
                if let Some(destination) = image.take() {
                    let alt = image_span
                        .take()
                        .map(|(start, end)| Text::new(&source[start..end]))
                        .unwrap_or_default();
                    // Pushed to the *document*, not to `sink`: upstream renders
                    // the image element the moment its token is reached, while
                    // the list or quote containing it is still open and will not
                    // render until it closes. An image inside a list therefore
                    // appears above the whole list, not inside the item.
                    //
                    // `joins_next` is only true at the top level: upstream emits
                    // no line break after an image, but a container closing
                    // after it (its paragraph having been captured) emits one of
                    // its own, so only a top-level paragraph or heading really
                    // continues on the marker's row.
                    blocks.push(Block::Image {
                        text: image_text(
                            &destination,
                            alt,
                            link.as_deref(),
                            stack_style(
                                container_root(md, styles, &stack).as_ref(),
                                block_style.as_ref(),
                                &inline,
                                None,
                            ),
                            hyperlinks,
                        ),
                        // A table is a container too, even though it uses a
                        // dedicated accumulator rather than a `Frame`. Its own
                        // render begins after the hoisted image's open row.
                        joins_next: stack.is_empty() && table.is_none(),
                        leading_break: new_line,
                    });
                    new_line = false;
                    // The image's paragraph stays open upstream even where
                    // pulldown-cmark gives a tight item's text no buffer yet
                    // (after a heading), and renders as an empty row.
                    if table.as_ref().is_none_or(|acc| !acc.in_cell) {
                        current.get_or_insert_with(|| Text::new(""));
                        image_in_buffer = true;
                    }
                }
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                new_line |= flush_pending(
                    &mut current,
                    &mut blocks,
                    &mut stack,
                    paragraph_justify,
                    &mut image_in_buffer,
                );
                let language = match kind {
                    CodeBlockKind::Fenced(info) => {
                        // The info string is `lang` (possibly with extra tokens).
                        info.split_whitespace().next().unwrap_or("").to_string()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                code = Some((language, String::new()));
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some((language, mut source)) = code.take() {
                    // Drop the single trailing newline the parser appends.
                    if source.ends_with('\n') {
                        source.pop();
                    }
                    sink(&mut blocks, &mut stack).push(Block::Code {
                        language,
                        code: source,
                        theme: md.code_theme.clone(),
                        highlighter: md.highlighter.clone(),
                        fences: md.fences.clone(),
                    });
                }
            }
            Event::Start(Tag::Table(aligns)) => {
                new_line |= flush_pending(
                    &mut current,
                    &mut blocks,
                    &mut stack,
                    paragraph_justify,
                    &mut image_in_buffer,
                );
                // A cell is not a paragraph: no `markdown.paragraph` in it,
                // even in a tight item whose hidden paragraph closed here.
                block_style = None;
                table = Some(TableAccum {
                    alignments: aligns.into_iter().map(alignment_justify).collect(),
                    ..TableAccum::default()
                });
            }
            Event::End(TagEnd::Table) => {
                if let Some(acc) = table.take() {
                    sink(&mut blocks, &mut stack).push(Block::Table {
                        alignments: acc.alignments,
                        headers: acc.headers,
                        rows: acc.rows,
                    });
                }
            }
            Event::Start(Tag::TableHead) => {
                if let Some(acc) = table.as_mut() {
                    acc.in_head = true;
                    acc.cur_row = Vec::new();
                }
            }
            Event::End(TagEnd::TableHead) => {
                if let Some(acc) = table.as_mut() {
                    acc.headers = std::mem::take(&mut acc.cur_row);
                    acc.in_head = false;
                }
            }
            Event::Start(Tag::TableRow) => {
                if let Some(acc) = table.as_mut() {
                    acc.cur_row = Vec::new();
                }
            }
            Event::End(TagEnd::TableRow) => {
                if let Some(acc) = table.as_mut() {
                    let row = std::mem::take(&mut acc.cur_row);
                    acc.rows.push(row);
                }
            }
            Event::Start(Tag::TableCell) => {
                if let Some(acc) = table.as_mut() {
                    acc.in_cell = true;
                    acc.cur_cell = Text::new("");
                }
            }
            Event::End(TagEnd::TableCell) => {
                if let Some(acc) = table.as_mut() {
                    let cell = std::mem::take(&mut acc.cur_cell);
                    acc.cur_row.push(cell);
                    acc.in_cell = false;
                }
            }
            Event::Start(Tag::BlockQuote(_)) => {
                new_line |= flush_pending(
                    &mut current,
                    &mut blocks,
                    &mut stack,
                    paragraph_justify,
                    &mut image_in_buffer,
                );
                if stack.len() >= MAX_NESTING {
                    suppressed += 1;
                } else {
                    stack.push(Frame::Quote { blocks: Vec::new() });
                }
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                if suppressed > 0 {
                    suppressed -= 1;
                } else if let Some(Frame::Quote { blocks: quoted }) = stack.pop() {
                    sink(&mut blocks, &mut stack).push(Block::Quote {
                        blocks: quoted,
                        leading_break: preceding_new_line,
                    });
                }
            }
            Event::Start(Tag::List(first)) => {
                new_line |= flush_pending(
                    &mut current,
                    &mut blocks,
                    &mut stack,
                    paragraph_justify,
                    &mut image_in_buffer,
                );
                if stack.len() >= MAX_NESTING {
                    suppressed += 1;
                } else {
                    stack.push(Frame::List {
                        ordered: first.is_some(),
                        start: first.unwrap_or(1),
                        entries: Vec::new(),
                    });
                }
            }
            Event::End(TagEnd::List(_)) => {
                if suppressed > 0 {
                    suppressed -= 1;
                } else if let Some(Frame::List { entries, .. }) = stack.pop() {
                    sink(&mut blocks, &mut stack).push(Block::List { items: entries });
                }
            }
            Event::Start(Tag::Item) => {
                if stack.len() >= MAX_NESTING {
                    item_suppressed += 1;
                } else {
                    stack.push(Frame::Item { blocks: Vec::new() });
                }
                // A *tight* list emits its item text as bare `Text` events with
                // no enclosing Paragraph, so open a buffer here for it to land
                // in. A loose item simply resets this at its Start(Paragraph).
                current = Some(Text::new(""));
                image_in_buffer = false;
                // markdown-it's hidden paragraph: `markdown.paragraph` is open.
                block_style = Some(styles.paragraph.clone());
                heading_open = None;
                justify = paragraph_justify;
            }
            Event::End(TagEnd::Item) => {
                // A *tight* list emits its item text without a Paragraph, so
                // anything still pending belongs to this item. markdown-it still
                // emits a (hidden) paragraph for it, so upstream justifies it as
                // a paragraph.
                // An empty item (`-` alone) has no paragraph at all upstream,
                // so it renders no rows.
                let bare = is_bare_item(&source[range.clone()]);
                if let Some(mut text) = current
                    .take()
                    .filter(|text| !(bare && text.plain().is_empty()))
                {
                    text.set_justify(paragraph_justify);
                    sink(&mut blocks, &mut stack).push(Block::Text(text, None));
                }
                if item_suppressed > 0 {
                    item_suppressed -= 1;
                } else if let Some(Frame::Item {
                    blocks: item_blocks,
                }) = stack.pop()
                    && let Some(Frame::List {
                        ordered,
                        start,
                        entries,
                    }) = stack.last_mut()
                {
                    let number = ordered.then(|| *start + entries.len() as u64);
                    entries.push(ListEntry {
                        number,
                        blocks: item_blocks,
                    });
                }
            }
            Event::Start(Tag::Paragraph) => {
                new_line |= flush_pending(
                    &mut current,
                    &mut blocks,
                    &mut stack,
                    paragraph_justify,
                    &mut image_in_buffer,
                );
                current = Some(Text::new(""));
                // `context.enter_style("markdown.paragraph")`.
                block_style = Some(styles.paragraph.clone());
                heading_open = None;
                // `Paragraph.create`: `markdown.justify or "left"`.
                justify = paragraph_justify;
            }
            Event::Start(Tag::Heading { level, .. }) => {
                new_line |= flush_pending(
                    &mut current,
                    &mut blocks,
                    &mut stack,
                    paragraph_justify,
                    &mut image_in_buffer,
                );
                let level = heading_level(level);
                current = Some(Text::new(""));
                // `context.enter_style(f"markdown.{tag}")`.
                block_style = Some(styles.headings[level - 1].clone());
                heading_open = Some(level as u8);
                justify = heading_justify(level);
            }
            Event::End(TagEnd::Paragraph) | Event::End(TagEnd::Heading(_)) => {
                if let Some(mut text) = current.take() {
                    let in_quote = stack
                        .iter()
                        .rposition(|f| matches!(f, Frame::Item { .. } | Frame::Quote { .. }))
                        .is_some_and(|i| matches!(stack[i], Frame::Quote { .. }));
                    // Under `justify="full"` the base style would reach only
                    // the gaps `Lines.justify` makes, which upstream leaves
                    // bare (the quote colour still arrives with the row's
                    // style): a styled base gives each gap a span of its own,
                    // so a double space printed as two runs.
                    if in_quote && justify != Justify::Full {
                        // Quote paragraph: the quote style (over the document
                        // style) as its base, so its padding carries it too.
                        if let Some(root) = container_root(md, styles, &stack) {
                            text.set_base_style(root);
                        }
                    }
                    // A heading's style rides on each run (upstream pushes
                    // `markdown.h<n>` onto the style stack at `heading_open`, so
                    // every inline style composes *over* it), never as a base
                    // style — a base style would paint the centring padding too,
                    // which upstream leaves unstyled. Only the alignment is left
                    // to apply here; treating a quoted heading as body text
                    // flattened h1 to plain magenta and left-aligned it.
                    text.set_justify(justify);
                    // An empty ATX heading's `inline` token has no children,
                    // so upstream's `_flatten_tokens` yields the token itself
                    // and its close sets `new_line` before the heading
                    // renders: a top-level `##` opening the document prints a
                    // blank line first. An empty `Html` block stands in for
                    // that token's turn in the block spacing.
                    let bare_atx = heading_open.is_some()
                        && source[range.clone()]
                            .trim()
                            .trim_matches('#')
                            .trim()
                            .is_empty();
                    // After any other block the usual gap already stands
                    // for it.
                    if bare_atx
                        && stack.is_empty()
                        && matches!(blocks.last(), None | Some(Block::Rule))
                    {
                        blocks.push(Block::Html);
                    }
                    sink(&mut blocks, &mut stack).push(Block::Text(text, heading_open));
                }
                block_style = None;
                heading_open = None;
                justify = Justify::Left;
                inline.retain(|(kind, _)| !matches!(kind, Inline::Strong | Inline::Emphasis));
            }
            Event::Start(Tag::Strong) => inline.push((Inline::Strong, styles.strong.clone())),
            Event::End(TagEnd::Strong) => leave_inline(&mut inline, Inline::Strong),
            Event::Start(Tag::Strikethrough) => {
                if source[range.clone()].starts_with("~~") {
                    inline.push((Inline::Strike, styles.s.clone()));
                } else {
                    // Single-tilde: not a delimiter upstream. Keep the literal
                    // text, tildes and all.
                    //
                    // Route it the same way as any other text: inside a link
                    // label the surrounding characters are buffered separately,
                    // so appending straight to `current` put BOTH tildes in
                    // front of the label — `[~a~ label]` came out as
                    // `~~a label`, characters reordered rather than restyled.
                    single_tilde += 1;
                    push_tilde(&mut current, &mut table, &mut link_label);
                }
            }
            Event::End(TagEnd::Strikethrough) => {
                if single_tilde > 0 {
                    single_tilde -= 1;
                    push_tilde(&mut current, &mut table, &mut link_label);
                } else {
                    leave_inline(&mut inline, Inline::Strike);
                }
            }
            Event::Start(Tag::Emphasis) => inline.push((Inline::Emphasis, styles.em.clone())),
            Event::End(TagEnd::Emphasis) => leave_inline(&mut inline, Inline::Emphasis),
            // `<kbd>` enters `markdown.kbd` and `</kbd>` leaves it; upstream
            // skips every other inline tag.
            Event::InlineHtml(html) if &*html == "<kbd>" => {
                inline.push((Inline::Kbd, styles.kbd.clone()));
            }
            Event::InlineHtml(html) if &*html == "</kbd>" => {
                leave_inline(&mut inline, Inline::Kbd);
            }
            Event::Text(text) => {
                let text = if autolink {
                    CowStr::from(normalize_link_text(&text))
                } else {
                    text
                };
                if let Some(label) = link_label.as_mut() {
                    label.push_str(&text);
                } else if let Some((_, source)) = code.as_mut() {
                    source.push_str(&text);
                } else {
                    // A table cell appends under the current style, exactly as
                    // a paragraph does (`TableDataElement.on_text`). Otherwise
                    // open a buffer if none is active: in a tight list item the
                    // text after a nested block arrives bare, with the previous
                    // buffer already flushed by that block's start.
                    let block = inline_target(&mut current, &mut table);
                    let style = stack_style(
                        container_root(md, styles, &stack).as_ref(),
                        block_style.as_ref(),
                        &inline,
                        None,
                    );
                    block.append(&text, style.map(Into::into));
                }
            }
            Event::Code(text) => {
                if let Some(label) = link_label.as_mut() {
                    label.push_str(&text);
                } else {
                    // A table cell or the open buffer, as for plain text.
                    let block = inline_target(&mut current, &mut table);
                    // `markdown.code` is pushed on TOP of the link, so a link
                    // whose whole label is inline code — ``[`rich`](url)`` —
                    // keeps its destination. Applying the code style alone
                    // discarded it.
                    if let Some(lexer) = &md.inline_code_lexer {
                        // `MarkdownContext.on_text` for `code_inline` with a
                        // lexer: the highlighted text, right-stripped, assembled
                        // under the current style (no `markdown.code` layer).
                        let theme = md.inline_code_theme.as_ref().or(md.code_theme.as_ref());
                        let mut syntax = Syntax::new(text.to_string(), lexer.as_str());
                        if let Some(theme) = theme {
                            syntax = syntax.theme(theme.as_str());
                        }
                        if let Some(highlighter) = &md.highlighter {
                            syntax = syntax.highlighter(highlighter.clone());
                        }
                        let mut highlighted = syntax.highlight();
                        highlighted.rstrip();
                        let style = stack_style(
                            container_root(md, styles, &stack).as_ref(),
                            block_style.as_ref(),
                            &inline,
                            None,
                        );
                        let mut fragment = Text::new("");
                        if let Some(style) = style {
                            fragment.set_base_style(style);
                        }
                        let fragment = fragment.append_text(&highlighted);
                        *block = std::mem::take(block).append_text(&fragment);
                        continue;
                    }
                    let style = stack_style(
                        container_root(md, styles, &stack).as_ref(),
                        block_style.as_ref(),
                        &inline,
                        Some(&styles.code),
                    );
                    block.append(&text, style.map(Into::into));
                }
            }
            // `softbreak`/`hardbreak` go through `context.on_text`, so they land
            // in the open link label if there is one, and otherwise carry
            // whatever styles are open just like any other run.
            Event::SoftBreak => append_break(
                current.as_mut(),
                link_label.as_mut(),
                " ",
                stack_style(
                    container_root(md, styles, &stack).as_ref(),
                    block_style.as_ref(),
                    &inline,
                    None,
                ),
            ),
            Event::HardBreak => append_break(
                current.as_mut(),
                link_label.as_mut(),
                "\n",
                stack_style(
                    container_root(md, styles, &stack).as_ref(),
                    block_style.as_ref(),
                    &inline,
                    None,
                ),
            ),
            _ => {}
        }
    }
    blocks
}

impl Renderable for Markdown {
    fn rich_render(&self, console: &Console, options: &ConsoleOptions) -> Vec<Segment> {
        // Inline code is highlighted while parsing, before any console is
        // known. With a console-wide default highlighter and none of our own,
        // parse again with it so inline code and code blocks share one engine
        // and theme.
        //
        // The `markdown.*` styles are upstream's `console.get_style` lookups,
        // so they come from the console's theme. The document was parsed with
        // the default theme's; under any other, parse again with the console's.
        use crate::protocol::ConsoleCodeHighlighting;
        let styles = MarkdownStyles::resolve(console.theme());
        let themed = styles != *MarkdownStyles::default_theme();
        let reparsed;
        let blocks = match (&self.options.highlighter, console.code_highlighting()) {
            (None, Some(default)) if self.options.inline_code_lexer.is_some() => {
                let mut with_default = self.options.clone();
                with_default.highlighter = Some(default.highlighter.clone());
                if with_default.code_theme.is_none() {
                    with_default.code_theme = default.theme.clone();
                }
                reparsed = parse(&self.source, &with_default, &styles);
                &reparsed
            }
            _ if themed => {
                reparsed = parse(&self.source, &self.options, &styles);
                &reparsed
            }
            _ => &self.blocks,
        };
        let mut lines = render_blocks(
            blocks,
            console,
            options,
            &styles,
            options.max_width,
            true,
            self.options.style.as_ref(),
        );

        // Upstream's thematic-break element emits a trailing line break, which is
        // only observable when the rule is the document's last block: it adds one
        // extra blank line there (a mid-document rule merges with the normal block
        // separator). Match that.
        if matches!(blocks.last(), Some(Block::Rule)) {
            lines.push(Vec::new());
        }

        // A document whose only row is a block's leading gap (`-` alone: an
        // empty list) prints that one blank line. Joined rows would give no
        // segment at all, which prints nothing; an empty one prints the line.
        if lines.len() == 1 && lines[0].is_empty() {
            return vec![Segment::new("", None)];
        }
        let mut segments = Vec::new();
        let last = lines.len().saturating_sub(1);
        for (index, line) in lines.into_iter().enumerate() {
            segments.extend(line);
            if index != last {
                segments.push(Segment::line());
            }
        }
        segments
    }
}

/// Pad every row out to `width`, as upstream's `console.render_lines` does —
/// `pad=True` is its default, and both the list-item and block-quote handlers
/// rely on it.
///
/// Without this a child rendered in a narrower box hands back short rows and
/// every enclosing level inherits the shortfall, so nesting lost two cells per
/// level: quotes measured 68, 66, 64, 62 at depths 1–4 where upstream holds a
/// flat 68.
fn pad_lines(lines: &mut [Vec<Segment>], width: usize) {
    for line in lines.iter_mut() {
        let len: usize = line.iter().map(Segment::cell_length).sum();
        if len < width {
            line.push(Segment::new(" ".repeat(width - len), None));
        }
    }
}

/// Render a run of blocks into rows of segments at `width`.
///
/// Recursive, because a list item and a quote are containers: whatever they
/// hold is rendered by this same function at a reduced width and then prefixed.
/// Render a block's `Text` as `Text.__rich_console__` would: its own justify,
/// overflow and no-wrap win, then the inherited options', then the defaults.
/// A paragraph in a narrow table cell therefore truncates with the cell's
/// `ellipsis` rather than folding.
fn render_text(
    text: &Text,
    console: &Console,
    options: &ConsoleOptions,
    width: usize,
) -> Vec<Vec<Segment>> {
    let justify = text.get_justify_option().unwrap_or(options.justify);
    let mut lines = text.render_lines_wrapped_tabs(
        console.theme(),
        console.base_style(),
        Some(width),
        justify,
        text.get_overflow()
            .or(options.overflow)
            .unwrap_or(Overflow::Fold),
        text.get_no_wrap().or(options.no_wrap).unwrap_or(false),
        text.console_tab_size(console),
    );
    // Upstream's `Text.render` yields `Segment("")` for an empty line, so an
    // empty paragraph is still a row: `render_lines` pads it, and a list item
    // keeps its bullet on it. Under `justify="full"` the ragged last line is
    // not padded here, and an empty row would read as the blank gap the item
    // and quote handlers skip (`* []()` lost its bullet). At width 0
    // `render_lines` crops every row away, so there it stays empty.
    for line in &mut lines {
        if line.is_empty() && width > 0 {
            line.push(Segment::new("", None));
        }
    }
    lines
}

fn render_blocks(
    blocks: &[Block],
    console: &Console,
    options: &ConsoleOptions,
    styles: &MarkdownStyles,
    width: usize,
    top_level: bool,
    root: Option<&Style>,
) -> Vec<Vec<Segment>> {
    let mut lines: Vec<Vec<Segment>> = Vec::new();
    // Set by an image whose marker must stay on the same row as the block that
    // follows it (see [`Block::Image`]).
    let mut join_previous = false;

    for (index, block) in blocks.iter().enumerate() {
        let mut merge = std::mem::take(&mut join_previous);
        // Consecutive images share their open row even when hoisted from a
        // container. A closed cell/item sets leading_break and ends that row.
        if matches!(
            block,
            Block::Image {
                leading_break: false,
                ..
            }
        ) && index > 0
            && matches!(blocks[index - 1], Block::Image { .. })
        {
            merge = true;
        }
        // `new_line` before an image is a single line break, not the blank-row
        // separator used between ordinary blocks. In particular, images
        // hoisted from consecutive table rows must occupy consecutive output
        // rows. It also cancels the preceding image's open-row join.
        if matches!(
            block,
            Block::Image {
                leading_break: true,
                ..
            }
        ) {
            merge = false;
        }
        // A blank line precedes every non-first block, and every
        // list/quote/table (which upstream renders with a leading gap).
        // Blank lines between blocks are a *document* convention. Upstream puts
        // none inside a list item or a quote — neither before a nested list nor
        // between two paragraphs of one item — so applying the rule there added
        // a stray row per block, and one per level of nesting.
        // A rule brings its own trailing blank, so the usual gap after it would
        // double up (upstream sets `HorizontalRule.new_line = False` for exactly
        // this reason).
        let after_rule = index > 0 && matches!(blocks[index - 1], Block::Rule);
        // A list, quote or table carries its own leading gap, which survives even
        // after a rule; only the generic inter-block separator is suppressed.
        let own_gap = matches!(block, Block::List { .. } | Block::Table { .. });
        // An image emits no line break after itself, so the block that follows
        // one gets no separator at all — not even the leading gap a list, quote
        // or table would otherwise bring.
        let after_image = index > 0 && matches!(blocks[index - 1], Block::Image { .. });
        let separator = match block {
            Block::Quote { leading_break, .. } => top_level && *leading_break && !after_image,
            // After an ordinary element this is the usual blank-row gap;
            // after an image (whose text has `end=""`) it is only a line break,
            // represented above by declining to merge the two image rows.
            Block::Image { leading_break, .. } => top_level && *leading_break && !after_image,
            _ if after_image => false,
            _ => top_level && (own_gap || (index > 0 && !after_rule)),
        };
        if separator {
            lines.push(Vec::new());
        }
        let start = lines.len();
        match block {
            Block::Text(text, None) => lines.extend(render_text(text, console, options, width)),
            Block::Text(text, Some(level)) => {
                // Not upstream: a heading's semantic region, only when a sink
                // is installed.
                let region = crate::protocol::enter_region(console, || {
                    crate::protocol::RegionInfo::new(crate::protocol::RegionRole::Heading {
                        level: *level,
                    })
                    .label(text.plain())
                });
                let mut rendered = render_text(text, console, options, width);
                if let Some(region) = region {
                    for line in rendered.iter_mut() {
                        region.tag(line);
                    }
                }
                lines.extend(rendered);
            }
            Block::Image {
                text, joins_next, ..
            } => {
                // No justify of its own — upstream assembles a bare `Text` for
                // it — so the marker takes the options' justify.
                lines.extend(render_text(text, console, options, width));
                join_previous = *joins_next;
            }
            Block::List { items } => {
                // `render_lines(self.elements, …, style=self.style)`: the item
                // style (`markdown.item` over the enclosing style) sits under
                // its content and padding, and under every block inside it.
                let item_root = push_style(root, &styles.item);
                for item in items {
                    let (prefix, prefix_style) = match item.number {
                        Some(number) => (format!(" {number} "), styles.item_number.clone()),
                        None => (BULLET.to_string(), styles.item_bullet.clone()),
                    };
                    let prefix_width = cell_len(&prefix);
                    // The item's own blocks, rendered in the space left beside
                    // its marker. A nested list is just one of those blocks, so
                    // indentation compounds naturally.
                    let item_lines = render_blocks(
                        &item.blocks,
                        console,
                        options,
                        styles,
                        width.saturating_sub(prefix_width),
                        false,
                        item_root.as_ref(),
                    );
                    // A leading blank row would push the marker off its content.
                    let mut item_lines: Vec<Vec<Segment>> = item_lines
                        .into_iter()
                        .skip_while(|line| line.is_empty())
                        .collect();
                    pad_lines(&mut item_lines, width.saturating_sub(prefix_width));
                    for (line_index, line) in item_lines.into_iter().enumerate() {
                        let mut row = Vec::new();
                        // `render_bullet`/`render_number`: continuation rows are
                        // padded in the marker's own style.
                        if line_index == 0 {
                            row.push(Segment::new(prefix.clone(), Some(prefix_style.clone())));
                        } else {
                            row.push(Segment::new(
                                " ".repeat(prefix_width),
                                Some(prefix_style.clone()),
                            ));
                        }
                        match &item_root {
                            Some(root) => row.extend(Segment::apply_style(&line, root)),
                            None => row.extend(line),
                        }
                        lines.push(row);
                    }
                }
            }
            Block::Html => {}
            Block::Quote { blocks: quoted, .. } => {
                // `context.enter_style("markdown.block_quote")`: the quote style
                // over the enclosing style.
                let prefix_style = push_style(root, &styles.block_quote).unwrap_or_default();
                // Upstream renders quote content at `max_width - 4`.
                let content_width = width.saturating_sub(4);
                let quoted_lines = render_blocks(
                    quoted,
                    console,
                    options,
                    styles,
                    content_width,
                    false,
                    Some(&prefix_style),
                );
                let mut quoted_lines: Vec<Vec<Segment>> = quoted_lines
                    .into_iter()
                    .skip_while(|line| line.is_empty())
                    .collect();
                pad_lines(&mut quoted_lines, content_width);
                for line in quoted_lines {
                    let mut row = vec![Segment::new(
                        QUOTE_PREFIX.to_string(),
                        Some(prefix_style.clone()),
                    )];
                    // Upstream passes `style=self.style` to `render_lines`, so
                    // the quote colour reaches *every* child — including a list
                    // or table, which set their own styles and so previously
                    // rendered inside a quote with no magenta at all.
                    row.extend(Segment::apply_style(&line, &prefix_style));
                    lines.push(row);
                }
            }
            Block::Code {
                language,
                code,
                theme,
                highlighter,
                fences,
            } => {
                let inner = options.update_width(width);
                // An indented block has no language, so it never reaches a
                // fence renderer.
                // Not upstream: the code block's semantic region, only when a
                // sink is installed.
                let region = crate::protocol::enter_region(console, || {
                    crate::protocol::RegionInfo::new(crate::protocol::RegionRole::Code)
                        .label(language)
                });
                let drawn = if language.is_empty() {
                    None
                } else {
                    fences
                        .iter()
                        .find_map(|fence| fence.render_fence(language, code, console, &inner))
                };
                let segments = match drawn {
                    Some(segments) => segments,
                    None => {
                        // Render the code block via the Syntax renderable (functional,
                        // not byte-parity — see DIVERGENCES). Split its segment stream
                        // back into per-line rows for the shared join below.
                        // Upstream: `Syntax(code, lexer, theme=..., word_wrap=True, padding=1)`.
                        // Without word_wrap a long line was cropped dead at the console
                        // width and its tail discarded entirely — a README's install
                        // command lost half its flags, with no marker that anything went.
                        let mut syntax = Syntax::new(code.as_str(), language.as_str())
                            .word_wrap(true)
                            .padding(1);
                        if let Some(theme) = theme {
                            syntax = syntax.theme(theme.as_str());
                        }
                        if let Some(highlighter) = highlighter {
                            syntax = syntax.highlighter(highlighter.clone());
                        }
                        syntax.rich_render(console, &inner)
                    }
                };
                let mut segments = segments;
                if let Some(region) = region {
                    region.tag(&mut segments);
                }
                lines.extend(Segment::split_lines(&segments));
            }
            Block::Rule => {
                // `Rule(style=console.get_style("markdown.hr"), characters="-")`.
                lines.push(vec![Segment::new(
                    "-".repeat(width),
                    Some(styles.hr.clone()),
                )]);
                // Upstream's rule carries a trailing blank row of its own, in
                // place of the usual inter-block gap (`HorizontalRule.new_line
                // = False`). Inside a quote that row picks up the quote prefix,
                // which is why upstream shows a bare `▌` line under a quoted
                // rule and we showed none.
                //
                // At the very end of a document the trailing break already
                // arrives from the join below — the `markdown_hr_end` golden
                // pins it — so adding one here would double it.
                if index + 1 < blocks.len() || !top_level {
                    lines.push(Vec::new());
                }
            }
            Block::Table {
                alignments,
                headers,
                rows,
            } => {
                // Build the Table exactly as upstream's TableElement does:
                // box=SIMPLE, pad_edge=False, collapse_padding=True, and the
                // markdown.table.border/header styles. Per-column justify comes
                // from the alignment row.
                let mut table = Table::new()
                    .box_set(SIMPLE)
                    .pad_edge(false)
                    .collapse_padding(true)
                    .style(styles.table_border.clone());
                let header_style = styles.table_header.clone();
                for (col, header) in headers.iter().enumerate() {
                    let justify = alignments.get(col).copied().unwrap_or(Justify::Left);
                    // `heading.stylize("markdown.table.header")`: a span over the
                    // header's own inline spans, applied at render.
                    table.add_column_text(header.clone(), justify);
                    table.column_header_style(header_style.clone());
                }
                for row in rows {
                    table.add_row_text(row.clone());
                }
                let inner = options.update_width(width);
                lines.extend(Segment::split_lines(&table.rich_render(console, &inner)));
            }
        }
        // Fold this block's first row onto the row the image left open. `merge`
        // is only ever set by a preceding image, which always pushed at least
        // one row, so `start` is never zero here.
        if merge && lines.len() > start {
            let first = lines.remove(start);
            lines[start - 1].extend(first);
        }
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::ColorSystem;

    fn render(source: &str) -> String {
        let console = Console::builder()
            .force_terminal(true)
            .color_system(Some(ColorSystem::Truecolor))
            .width(20)
            .build();
        console.render_to_string(&Markdown::new(source))
    }

    fn render_with(markdown: &Markdown) -> String {
        let console = Console::builder()
            .force_terminal(true)
            .color_system(Some(ColorSystem::Truecolor))
            .width(30)
            .build();
        console.render_to_string(markdown)
    }

    // Asserts syntect's colours or its themes' padded background.
    #[cfg(feature = "syntax")]
    #[test]
    fn code_theme_changes_the_code_block_colours() {
        let source = "```rust\nfn main() {}\n```";
        let default = render_with(&Markdown::new(source));
        let themed = render_with(&Markdown::new(source).code_theme("InspiredGitHub"));
        assert_ne!(default, themed);
        // An unknown theme falls back to the default, as `Syntax::theme` does.
        assert_eq!(
            default,
            render_with(&Markdown::new(source).code_theme("no-such-theme"))
        );
    }

    /// A fence renderer draws the fences it accepts, including ones nested in a
    /// list or quote; it declines others (and indented code never reaches it),
    /// which then render exactly as without it.
    #[test]
    fn fence_renderers_draw_accepted_fences_and_decline_the_rest() {
        use crate::protocol::FenceRenderer;
        struct Boxed;
        impl FenceRenderer for Boxed {
            fn render_fence(
                &self,
                language: &str,
                code: &str,
                _console: &Console,
                options: &ConsoleOptions,
            ) -> Option<Vec<Segment>> {
                (language == "shout").then(|| {
                    let line = format!("<{}>", code.to_uppercase());
                    assert!(options.max_width >= line.len());
                    vec![Segment::new(line, None), Segment::line()]
                })
            }
        }
        let fences = Arc::new(Boxed);
        let source = "# T\n\n```shout\nhi\n```\n\n- item\n\n  ```shout\n  nested\n  ```\n\n```rust\nfn x() {}\n```\n\n    indented\n";
        let plain = render_with(&Markdown::new(source));
        let drawn = render_with(&Markdown::new(source).fence_renderer(fences.clone()));
        assert!(
            drawn.contains("<HI>") && drawn.contains("<NESTED>"),
            "{drawn}"
        );
        assert!(!plain.contains("<HI>"));
        // Declined fences and indented code are untouched.
        let rust = "```rust\nfn x() {}\n```\n\n    indented\n";
        assert_eq!(
            render_with(&Markdown::new(rust)),
            render_with(&Markdown::new(rust).fence_renderer(fences))
        );
    }

    /// `Markdown::highlighter` reaches fenced code blocks and, with an inline
    /// lexer, inline code: here every highlighted byte is underlined.
    #[test]
    fn a_custom_highlighter_reaches_code_blocks_and_inline_code() {
        use crate::protocol::{
            CodeHighlighter, HighlightError, HighlightSpan, HighlightedCode, HighlightedLine,
        };
        struct Underline;
        impl CodeHighlighter for Underline {
            fn highlight(
                &self,
                code: &str,
                _language: Option<&str>,
                _theme: &str,
            ) -> Result<HighlightedCode, HighlightError> {
                let underline = Style::parse("underline").unwrap();
                let lines = code
                    .split('\n')
                    .map(|line| HighlightedLine {
                        spans: (!line.is_empty())
                            .then(|| HighlightSpan {
                                range: 0..line.len(),
                                style: underline.clone(),
                            })
                            .into_iter()
                            .collect(),
                        newline_style: None,
                    })
                    .collect();
                Ok(HighlightedCode {
                    lines,
                    ..Default::default()
                })
            }
            fn default_theme(&self) -> &str {
                "underline"
            }
            fn themes(&self) -> Vec<String> {
                vec!["underline".into()]
            }
            fn languages(&self) -> Vec<String> {
                Vec::new()
            }
        }
        let block = render_with(
            &Markdown::new("```rust\nfn main() {}\n```").highlighter(Arc::new(Underline)),
        );
        assert!(block.contains("\x1b[4mfn main() {}"), "{block:?}");
        let inline = render_with(
            &Markdown::new("Call `go()` now.")
                .inline_code_lexer("rust")
                .highlighter(Arc::new(Underline)),
        );
        assert!(inline.contains("\x1b[4mgo()"), "{inline:?}");
    }

    // Asserts syntect's colours or its themes' padded background.
    #[cfg(feature = "syntax")]
    #[test]
    fn inline_code_lexer_highlights_instead_of_the_code_style() {
        let source = "Call `fn main() {}` now.";
        let plain = render_with(&Markdown::new(source));
        // `markdown.code` (bold cyan on black) without a lexer.
        assert!(plain.contains("\x1b[1;36;40m"), "{plain:?}");
        let highlighted = render_with(&Markdown::new(source).inline_code_lexer("rust"));
        assert!(!highlighted.contains("\x1b[1;36;40m"), "{highlighted:?}");
        assert_ne!(plain, highlighted);
        let text = Console::builder().width(30).color_system(None).build();
        assert_eq!(
            text.render_to_string(&Markdown::new(source).inline_code_lexer("rust")),
            text.render_to_string(&Markdown::new(source)),
            "highlighting changes colours only, never the text"
        );
        // `inline_code_theme` defaults to `code_theme`, and overrides it.
        let by_code_theme = render_with(
            &Markdown::new(source)
                .inline_code_lexer("rust")
                .code_theme("InspiredGitHub"),
        );
        let by_inline_theme = render_with(
            &Markdown::new(source)
                .inline_code_lexer("rust")
                .inline_code_theme("InspiredGitHub"),
        );
        assert_ne!(highlighted, by_code_theme);
        assert_eq!(by_code_theme, by_inline_theme);
    }

    #[test]
    fn a_code_only_list_item_keeps_the_bullet_on_its_padding_row() {
        let console = Console::builder().width(30).color_system(None).build();
        assert_eq!(
            console.render_export(&Markdown::new("- ```\n  code\n  ```")),
            "\n •                            \n    code                      \n                              \n"
        );
    }

    #[test]
    fn table_cell_images_share_a_row_until_the_cell_closes() {
        let console = Console::builder().width(30).color_system(None).build();
        let output = console.render_to_string(&Markdown::new(
            "| h |\n|---|\n| ![a](x) ![b](y) |\n| ![c](z) |",
        ));
        assert!(output.starts_with("\n🌆 a 🌆 b \n🌆 c \n"), "{output:?}");
    }

    #[test]
    fn quoted_rule_spacing_uses_the_last_closed_child() {
        let console = Console::builder().width(30).color_system(None).build();
        assert_eq!(
            console.render_to_string(&Markdown::new("> ---")),
            "▌ --------------------------\n▌                           "
        );
        let output = console.render_to_string(&Markdown::new("> ---\n>\n> text"));
        assert!(
            output.starts_with("\n▌ --------------------------\n"),
            "{output:?}"
        );
    }

    #[test]
    fn ignored_html_blocks_keep_upstream_paragraph_spacing() {
        let console = Console::builder().width(30).color_system(None).build();
        for (source, expected) in [
            (
                "<div>hidden</div>\n\nParagraph",
                "\nParagraph                     ",
            ),
            ("<div>hidden</div>", ""),
            (
                "A\n\n<div>x</div>\n\nB",
                "A                             \n\n\nB                             ",
            ),
        ] {
            assert_eq!(console.render_to_string(&Markdown::new(source)), expected);
        }
    }

    #[test]
    fn paragraph_inline_styles() {
        assert_eq!(
            render("a `x` b"),
            "a \x1b[1;36;40mx\x1b[0m b               "
        );
    }

    #[test]
    fn link_renders_osc8_hyperlink() {
        // Matches real rich 15.0.0 exactly except upstream's random `id=` field,
        // which we omit for determinism (DIVERGENCES). markdown.link_url styling
        // is "underline blue" (4;34).
        let out = render("See [the site](https://example.com) now.");
        assert!(
            out.contains(
                "\x1b]8;;https://example.com\x1b\\\x1b[4;34mthe site\x1b[0m\x1b]8;;\x1b\\"
            ),
            "got {out:?}"
        );
        assert!(!out.contains("id="), "we omit the random link id");
    }

    // Asserts syntect's colours or its themes' padded background.
    #[cfg(feature = "syntax")]
    #[test]
    fn fenced_code_block_is_highlighted() {
        // Functional (not byte-parity): the fenced code renders via Syntax, so
        // its text survives and it's colored.
        let console = Console::builder()
            .force_terminal(true)
            .color_system(Some(ColorSystem::Truecolor))
            .width(24)
            .no_color(false)
            .build();
        let out = console.render_to_string(&Markdown::new("```rust\nfn main() {}\n```"));
        assert!(out.contains("fn"), "got {out:?}");
        assert!(out.contains("main"));
        assert!(out.contains('\x1b'), "code block should be colored");
    }

    #[test]
    fn headings() {
        assert_eq!(render("# Head"), "        \x1b[1;4mHead\x1b[0m        ");
        assert_eq!(render("## Sub"), "\x1b[4;35mSub\x1b[0m                 ");
    }

    #[test]
    fn two_paragraphs_separated_by_blank_line() {
        assert_eq!(
            render("First para.\n\nSecond para."),
            "First para.         \n\nSecond para.        "
        );
    }

    #[test]
    fn bullet_list() {
        assert_eq!(
            render("- one\n- two"),
            "\n\x1b[1m \u{2022} \x1b[0mone              \n\x1b[1m \u{2022} \x1b[0mtwo              "
        );
    }

    #[test]
    fn ordered_list() {
        assert_eq!(
            render("1. first\n2. second"),
            "\n\x1b[36m 1 \x1b[0mfirst            \n\x1b[36m 2 \x1b[0msecond           "
        );
    }

    #[test]
    fn block_quote() {
        assert_eq!(
            render("> quoted text"),
            "\n\x1b[35m\u{258c} \x1b[0m\x1b[35mquoted text\x1b[0m\x1b[35m     \x1b[0m"
        );
    }

    #[test]
    fn gfm_table() {
        // Byte-parity is guaranteed by the `markdown_table` golden; this guards
        // the parser wiring (tables enabled, cells + alignment collected).
        let console = Console::builder()
            .force_terminal(true)
            .color_system(Some(ColorSystem::Truecolor))
            .width(40)
            .no_color(false)
            .build();
        let md = "| Name | Age |\n| :--- | ---: |\n| Alice | 30 |\n| Bob | 7 |\n";
        let out = console.render_to_string(&Markdown::new(md));
        assert!(out.contains("Name"), "header present: {out:?}");
        assert!(out.contains("Alice"), "body cell present");
        assert!(out.contains('\u{2500}'), "SIMPLE box head rule present");
        // Right-justified Age column: "30" padded on the left, "7" further.
        assert!(out.contains(" 30"), "right-justified 30");
        assert!(out.contains("  7"), "right-justified 7");
    }

    #[test]
    fn thematic_break() {
        assert_eq!(
            render("a\n\n---\n\nb"),
            "a                   \n\n\x1b[2m--------------------\x1b[0m\n\nb                   "
        );
    }

    #[test]
    fn thematic_break_at_end_adds_trailing_blank() {
        // A document ending with a rule emits one extra trailing blank line
        // (upstream's hr element yields a trailing break). Byte-parity is
        // guaranteed by the `markdown_hr_end` golden; here we assert the shape.
        assert_eq!(
            render("a\n\n---"),
            "a                   \n\n\x1b[2m--------------------\x1b[0m\n"
        );
    }
}

#[cfg(test)]
mod container_tests {
    use super::*;

    fn plain(source: &str, width: usize) -> String {
        let console = Console::builder().width(width).color_system(None).build();
        console.render_to_string(&Markdown::new(source))
    }

    /// Every case here lost content before parsing used a container stack: the
    /// open list, quote and paragraph lived in flat `Option`s, so a nested block
    /// overwrote its parent's pending text and the parent emitted nothing.
    fn assert_all_present(source: &str, expected: &[&str]) {
        let out = plain(source, 44);
        for item in expected {
            assert!(out.contains(item), "{item:?} missing from:\n{out}");
        }
    }

    #[test]
    fn a_nested_list_keeps_every_item() {
        assert_all_present("- one\n- two\n  - nested\n", &["one", "two", "nested"]);
    }

    #[test]
    fn nesting_three_deep_keeps_every_item() {
        assert_all_present("- top\n  - mid\n    - deep\n", &["top", "mid", "deep"]);
    }

    #[test]
    fn an_item_following_a_sublist_keeps_its_place() {
        let out = plain("- one\n  - nested\n- two\n", 44);
        let (a, b, c) = (
            out.find("one").expect("one"),
            out.find("nested").expect("nested"),
            out.find("two").expect("two"),
        );
        assert!(a < b && b < c, "order was wrong:\n{out}");
    }

    #[test]
    fn each_level_of_an_ordered_list_numbers_independently() {
        let out = plain("1. first\n2. second\n   1. sub\n", 44);
        for expected in ["1 first", "2 second", "1 sub"] {
            assert!(out.contains(expected), "expected {expected:?} in:\n{out}");
        }
    }

    #[test]
    fn nested_items_are_indented_under_their_parent() {
        let out = plain("- top\n  - child\n", 44);
        let indent = |needle: &str| {
            let line = out.lines().find(|l| l.contains(needle)).expect(needle);
            line.len() - line.trim_start().len()
        };
        assert!(indent("child") > indent("top"), "not indented:\n{out}");
    }

    /// A heading inside a list item used to delete the item's own text and take
    /// its place in the list.
    #[test]
    fn a_heading_inside_an_item_keeps_the_item_text() {
        assert_all_present(
            "- ITEMTEXT\n\n  ## HEADTEXT\n\n- NEXTTEXT\n",
            &["ITEMTEXT", "HEADTEXT", "NEXTTEXT"],
        );
    }

    /// A code block inside an item used to be hoisted above the whole list, so
    /// the code appeared before the text introducing it.
    #[test]
    fn a_code_block_inside_an_item_stays_in_the_item() {
        let out = plain("- FIRSTITEM\n\n  ```\n  CODETEXT\n  ```\n", 44);
        let (item, code) = (
            out.find("FIRSTITEM").expect("item"),
            out.find("CODETEXT").expect("code"),
        );
        assert!(item < code, "the code was hoisted above its item:\n{out}");
    }

    /// A second paragraph used to be fused onto the first with no separator.
    #[test]
    fn two_paragraphs_in_one_item_stay_separate() {
        let out = plain("- AAA\n\n  BBB\n", 44);
        assert!(!out.contains("AAABBB"), "paragraphs were fused:\n{out}");
        assert!(out.contains("AAA") && out.contains("BBB"), "{out}");
    }

    /// A nested quote used to delete the outer quote's text entirely.
    #[test]
    fn a_nested_quote_keeps_the_outer_text() {
        assert_all_present(
            "> OUTERTEXT\n>\n> > INNERTEXT\n",
            &["OUTERTEXT", "INNERTEXT"],
        );
    }

    /// A list inside a quote used to be reordered ahead of the quote's own text
    /// and to lose the quote bar.
    #[test]
    fn a_list_inside_a_quote_stays_quoted_and_in_order() {
        let out = plain("> intro\n>\n> - item one\n> - item two\n", 44);
        for line in out
            .lines()
            .filter(|l| l.contains("item one") || l.contains("intro"))
        {
            assert!(
                line.trim_start().starts_with(QUOTE_PREFIX.trim_end()),
                "lost the quote bar: {line:?}\n{out}"
            );
        }
        let (intro, one) = (
            out.find("intro").expect("intro"),
            out.find("item one").expect("item one"),
        );
        assert!(intro < one, "quote content was reordered:\n{out}");
    }

    #[test]
    fn a_quote_inside_an_item_stays_inside_it() {
        let out = plain("- alpha\n\n  > quoted\n", 44);
        assert!(!out.contains("alphaquoted"), "fused:\n{out}");
        let quoted = out.lines().find(|l| l.contains("quoted")).expect("quoted");
        assert!(
            quoted.contains(QUOTE_PREFIX.trim_end()),
            "lost the quote bar:\n{out}"
        );
    }

    /// In a *tight* list the item's text arrives as bare `Text` events, so any
    /// block-level start used to overwrite it: the item's own content vanished
    /// and the block took its place.
    #[test]
    fn a_tight_item_keeps_its_text_before_a_heading() {
        assert_all_present(
            "- P1_text\n  ## H1_head\n- P2_text\n",
            &["P1_text", "H1_head", "P2_text"],
        );
    }

    #[test]
    fn a_tight_item_keeps_its_text_before_a_quote() {
        assert_all_present("- Q1_text\n  > Q1_quote\n", &["Q1_text", "Q1_quote"]);
    }

    #[test]
    fn a_tight_ordered_item_keeps_its_text_before_a_quote() {
        assert_all_present("1. C_num_text\n   > C_quote\n", &["C_num_text", "C_quote"]);
    }

    #[test]
    fn a_nested_tight_item_keeps_its_text_before_a_heading() {
        assert_all_present(
            "- A\n  - B_inner\n    ## B_head\n",
            &["A", "B_inner", "B_head"],
        );
    }

    /// A fenced block tight after the item's text used to render *before* it —
    /// #69 stopped hoisting it above the whole list, but it still overtook the
    /// paragraph that introduced it.
    #[test]
    fn a_tight_code_block_renders_after_the_text_that_introduces_it() {
        let out = plain("- F1_text\n  ```\n  F1_code\n  ```\n- F2_text\n", 55);
        let (text, code) = (
            out.find("F1_text").expect("F1_text"),
            out.find("F1_code").expect("F1_code"),
        );
        assert!(text < code, "the code block overtook its paragraph:\n{out}");
    }

    /// Rendering recurses once per nesting level, so an unbounded document
    /// overflowed the stack and killed the process: 400 nested quotes aborted
    /// with STATUS_STACK_OVERFLOW after four seconds, no output at all.
    #[test]
    fn deeply_nested_input_does_not_overflow_the_stack() {
        for depth in [50usize, 400, 2000] {
            let quotes = ">".repeat(depth) + " x\n";
            let _ = plain(&quotes, 80);

            let list: String = (0..depth)
                .map(|i| format!("{}- L{i}\n", "  ".repeat(i)))
                .collect();
            let _ = plain(&list, 80);
        }
        // Reaching here without aborting is the assertion.
    }

    /// Text after a nested block inside a tight item arrives as a bare `Text`
    /// event with no buffer open — the previous one having been flushed by that
    /// block's start — and was silently dropped at exit 0.
    #[test]
    fn a_tight_item_keeps_text_that_follows_a_nested_block() {
        assert_all_present(
            "- ITEM\n  ```\n  FIRST code\n  ```\n  SECOND para\n",
            &["ITEM", "FIRST code", "SECOND para"],
        );
        assert_all_present(
            "- ITEM\n  ## HEAD\n  TAIL para\n",
            &["ITEM", "HEAD", "TAIL para"],
        );
        assert_all_present("- ITEM\n  ---\n  TAIL para\n", &["ITEM", "TAIL para"]);
    }

    /// A heading inside a quote was flattened to body text: it lost its own
    /// style and its centring, keeping only the quote's magenta.
    #[test]
    fn a_heading_inside_a_quote_keeps_its_alignment() {
        let out = plain("> # Heading in quote\n", 50);
        let line = out
            .lines()
            .find(|l| l.contains("Heading in quote"))
            .expect("heading line");
        // Centred: the text does not start immediately after the quote bar.
        let after_bar = line.split(QUOTE_PREFIX.trim_end()).nth(1).expect("bar");
        assert!(
            after_bar.starts_with("  "),
            "heading was left-aligned inside the quote: {line:?}"
        );
    }

    /// Upstream enables strikethrough explicitly; without the parser option the
    /// tilde markers leaked into the output and widened table columns.
    #[test]
    fn strikethrough_is_rendered_rather_than_leaked() {
        let out = plain("~~Deprecated~~ text\n", 50);
        assert!(!out.contains("~~"), "tildes leaked into output: {out:?}");
        assert!(out.contains("Deprecated"), "content lost: {out:?}");
    }

    /// Blank lines between blocks are a document convention. Applying them
    /// inside a container added a stray row per block and per nesting level —
    /// upstream emits none there.
    #[test]
    fn nested_blocks_gain_no_phantom_blank_row() {
        let out = plain("- a\n  - b\n  - c\n- d\n", 50);
        let rows: Vec<&str> = out
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.is_empty())
            .collect();
        assert_eq!(
            rows.len(),
            4,
            "expected exactly four content rows, got {rows:?}"
        );
    }

    /// Upstream's `render_lines` pads a child back to the width it was handed
    /// (`pad=True`). We never padded, so every nesting level inherited the
    /// shortfall: quote rows measured 68, 66, 64, 62 at depths 1–4 where
    /// upstream holds a flat 68.
    #[test]
    fn nesting_does_not_narrow_each_level() {
        let source = "> d1\n\n>> d2\n\n>>> d3\n\n>>>> d4\n";
        let out = plain(source, 70);
        let widths: Vec<usize> = out
            .lines()
            .filter(|l| {
                l.contains("d1") || l.contains("d2") || l.contains("d3") || l.contains("d4")
            })
            .map(|l| l.chars().count())
            .collect();
        assert_eq!(widths.len(), 4, "expected one row per depth: {widths:?}");
        assert!(
            widths.iter().all(|w| *w == widths[0]),
            "each nesting level lost width: {widths:?}"
        );
    }

    /// pulldown-cmark accepts a single tilde as a strikethrough delimiter;
    /// upstream's markdown-it requires two, so `~struck~` had its tildes deleted
    /// and its content restyled where upstream leaves the text alone.
    #[test]
    fn a_single_tilde_is_literal_text() {
        let out = plain("a ~struck~ b and ~~gone~~ here", 60);
        assert!(
            out.contains("~struck~"),
            "single tildes were eaten: {out:?}"
        );
        assert!(!out.contains("~~gone~~"), "double tildes leaked: {out:?}");
        assert!(out.contains("gone"), "struck content lost: {out:?}");
    }

    /// Upstream renders a fenced block as `Syntax(..., padding=1)`: a blank
    /// inset row above and below and a one-column gutter. Without it the code
    /// sat flush against the surrounding text.
    #[test]
    fn a_code_block_is_inset_by_one_cell() {
        let out = plain("intro para\n\n```\nCODEWORD\n```\n", 40);
        let rows: Vec<&str> = out.lines().collect();
        let index = rows
            .iter()
            .position(|r| r.contains("CODEWORD"))
            .expect("code row present");
        assert!(
            rows[index].starts_with(' '),
            "no left gutter on the code row: {:?}",
            rows[index]
        );
        assert!(
            rows[index - 1].trim().is_empty(),
            "no blank inset row above the code: {:?}",
            rows[index - 1]
        );
        assert!(
            rows.get(index + 1).is_some_and(|r| r.trim().is_empty()),
            "no blank inset row below the code"
        );
    }

    /// A rule carries its own trailing blank in place of the usual inter-block
    /// gap, so a block after it is separated by exactly one blank row — not two,
    /// and not none.
    #[test]
    fn a_rule_is_followed_by_exactly_one_blank_row() {
        let out = plain("before\n\n---\n\nafter\n", 40);
        let rows: Vec<&str> = out.lines().collect();
        let rule = rows
            .iter()
            .position(|r| r.trim_end().ends_with('-') && r.trim().len() > 3)
            .expect("rule row present");
        let after = rows
            .iter()
            .position(|r| r.contains("after"))
            .expect("following row present");
        assert_eq!(
            after - rule,
            2,
            "expected one blank row between rule and next block: {rows:?}"
        );
    }

    /// Upstream's `ImageItem` renders `🌆 <title> ` and yields it *before* the
    /// element it was lifted out of, with no line break of its own. We rendered
    /// the alt text inline with no marker at all, and `![](url)` — a badge row,
    /// which is what most READMEs open with — came out as a blank line.
    ///
    /// Every expectation captured verbatim from real rich 15.0.0 at width 40:
    ///
    /// ```text
    /// ![alt text](https://example.com/pic.png)  -> '🌆 alt text'
    /// ![](https://example.com/pic.png)          -> '🌆 pic.png'   <- filename
    /// ![](img/)                                 -> '🌆 img'
    /// Before ![alt text](img/pic.png) after.    -> '🌆 alt text Before  after.'
    /// ![alt *em*](u/v.png)                      -> '🌆 alt *em*'  <- raw alt
    /// ```
    #[test]
    fn an_image_is_marked_and_hoisted() {
        let row = |source: &str| {
            plain(source, 40)
                .lines()
                .next()
                .expect("a row")
                .trim_end()
                .to_string()
        };
        assert_eq!(
            row("![alt text](https://example.com/pic.png)"),
            "🌆 alt text"
        );
        assert_eq!(row("![](https://example.com/pic.png)"), "🌆 pic.png");
        assert_eq!(row("![](img/)"), "🌆 img");
        // Hoisted to the front of the paragraph it sat inside, on the same row.
        assert_eq!(
            row("Before ![alt text](img/pic.png) after."),
            "🌆 alt text Before  after."
        );
        // The alt is the raw markdown source, markers included: upstream reads
        // markdown-it's `token.content`, which is never inline-parsed.
        assert_eq!(row("![alt *em*](u/v.png)"), "🌆 alt *em*");
    }

    /// An image inside a container is lifted clear of it: upstream renders the
    /// element the moment its token is reached, while the list or quote holding
    /// it is still open and will not render until it closes.
    ///
    /// Real rich 15.0.0 at width 40 (trailing padding trimmed):
    ///
    /// ```text
    /// '- item with ![pic](a/b.png) inside'
    ///     -> ['🌆 pic', ' • item with  inside']
    /// '> quoted ![pic](a/b.png) end'
    ///     -> ['🌆 pic', '▌ quoted  end']
    /// ```
    ///
    /// Note the absence of the blank row a list or quote normally brings with
    /// it: the image asks for no line break after itself.
    #[test]
    fn an_image_is_lifted_out_of_a_list_or_quote() {
        let rows = |source: &str| -> Vec<String> {
            plain(source, 40)
                .lines()
                .map(|line| line.trim_end().to_string())
                .collect()
        };
        assert_eq!(
            rows("- item with ![pic](a/b.png) inside"),
            vec!["🌆 pic", " • item with  inside"]
        );
        assert_eq!(
            rows("> quoted ![pic](a/b.png) end"),
            vec!["🌆 pic", "▌ quoted  end"]
        );
    }

    /// Markdown code blocks are `Syntax(..., word_wrap=True)` upstream. Without
    /// it a long line was cropped dead at the console width and its tail
    /// discarded — a README's install command lost half its flags, silently.
    #[test]
    fn a_long_code_line_keeps_its_tail() {
        let source = "```bash\npip install some-package another-package \
yet-another-package --upgrade --no-cache-dir\n```\n";
        let out = plain(source, 80);
        assert!(
            out.contains("no-cache-dir"),
            "the tail of the code line was discarded: {out:?}"
        );
    }

    /// A tab in a fenced block reaches the terminal as U+0009, which jumps to
    /// the next 8-cell stop while we had counted it as one cell — so the block
    /// overran the width it was given. Upstream expands tabs before
    /// highlighting; the fenced block inherits that through `Syntax`.
    #[test]
    fn a_fenced_block_expands_its_tabs() {
        // Rows captured from rich 15.0.0 at width 30.
        let out = plain("```python\ndef f():\n\tif x:\n\t\treturn 1\n```", 30);
        assert_eq!(
            out.split('\n').collect::<Vec<_>>(),
            [
                "                              ",
                " def f():                     ",
                "     if x:                    ",
                "         return 1             ",
                "                              ",
            ]
        );
    }
}

/// `Markdown(hyperlinks=…)`. Every expectation here was captured verbatim from
/// real rich 15.0.0 (with its random OSC 8 `id=` field removed, which we
/// deliberately do not reproduce — see [docs/DIVERGENCES.md](https://buchochelliq-labs.github.io/rs-rich-cli/DIVERGENCES/)).
#[cfg(test)]
mod hyperlink_tests {
    use super::*;
    use crate::color::ColorSystem;

    fn plain(source: &str, width: usize, hyperlinks: bool) -> String {
        Console::builder()
            .width(width)
            .color_system(None)
            .build()
            .render_to_string(&Markdown::new(source).hyperlinks(hyperlinks))
    }

    fn ansi(source: &str, width: usize, hyperlinks: bool) -> String {
        Console::builder()
            .force_terminal(true)
            .color_system(Some(ColorSystem::Truecolor))
            .width(width)
            .no_color(false)
            .build()
            .render_to_string(&Markdown::new(source).hyperlinks(hyperlinks))
    }

    /// THE defect: an OSC 8 escape is only written when the console has a colour
    /// system, so with hyperlinks on a piped or `NO_COLOR` render dropped every
    /// destination and left nothing to recover it from. `rich -m` passes
    /// `hyperlinks=False` precisely so the URL is written out as text.
    #[test]
    fn hyperlinks_off_writes_the_url_out_after_the_label() {
        assert_eq!(
            plain("A [link](https://example.com) here.", 40, false),
            "A link (https://example.com) here.      "
        );
    }

    #[test]
    fn hyperlinks_on_keeps_the_label_alone() {
        assert_eq!(
            plain("A [link](https://example.com) here.", 40, true),
            "A link here.                            "
        );
    }

    /// The knock-on: the URL is part of the cell's *text*, so it drives the
    /// column width. Laying the table out against the bare label made it far too
    /// narrow and the URL was then wrapped or cropped away.
    #[test]
    fn hyperlinks_off_widens_a_table_column_to_fit_the_url() {
        let source = "| T | W |\n| :-- | --: |\n| r | [repo](https://ex.org/a) |\n";
        assert_eq!(
            plain(source, 60, false).split('\n').collect::<Vec<_>>(),
            [
                "",
                "                            ",
                " T                        W ",
                " ────────────────────────── ",
                " r  repo (https://ex.org/a) ",
                "                            ",
            ]
        );
        // ...and with hyperlinks on the column stays at the label's width.
        assert_eq!(
            plain(source, 60, true).split('\n').collect::<Vec<_>>(),
            [
                "",
                "         ",
                " T     W ",
                " ─────── ",
                " r  repo ",
                "         "
            ]
        );
    }

    /// Upstream buffers the label in a `Link` element and re-emits only
    /// `element.text.plain`, so emphasis *inside* the label is lost.
    #[test]
    fn hyperlinks_off_flattens_the_labels_own_emphasis() {
        assert_eq!(
            plain("A [**b** and *i* l](https://e.org) t.", 60, false),
            "A b and i l (https://e.org) t.                              "
        );
    }

    /// `markdown.link` (bright_blue) paints the label, `markdown.link_url`
    /// (underline blue) the URL, and both compose over the heading's own style —
    /// h2's magenta loses to each in turn.
    #[test]
    fn hyperlinks_off_styles_the_label_and_the_url_under_a_heading() {
        assert_eq!(
            ansi("## H [x](https://e.org)", 40, false),
            "\x1b[4;35mH \x1b[0m\x1b[4;94mx\x1b[0m\x1b[4;35m (\x1b[0m\
             \x1b[4;34mhttps://e.org\x1b[0m\x1b[4;35m)\x1b[0m                     "
        );
        assert_eq!(
            ansi("## H [x](https://e.org)", 40, true),
            "\x1b[4;35mH \x1b[0m\x1b]8;;https://e.org\x1b\\\x1b[4;34mx\x1b[0m\
             \x1b]8;;\x1b\\                                     "
        );
    }

    /// Upstream pushes `markdown.link_url` *onto* the open style stack, so a
    /// link inside `**bold**` is bold as well. Replacing the stack with the link
    /// style alone dropped the bold.
    #[test]
    fn a_link_inside_bold_stays_bold() {
        assert_eq!(
            ansi("x **b [l](https://e.org) b** y", 60, true),
            "x \x1b[1mb \x1b[0m\x1b]8;;https://e.org\x1b\\\x1b[1;4;34ml\x1b[0m\
             \x1b]8;;\x1b\\\x1b[1m b\x1b[0m y                                                   "
        );
    }

    /// `markdown.code` is pushed on top of the link, so a label that is entirely
    /// inline code keeps its destination. Applying the code style alone threw the
    /// URL away even with hyperlinks *on*.
    #[test]
    fn a_link_labelled_with_inline_code_keeps_its_destination() {
        assert_eq!(
            ansi("A [`code`](https://e.org/x) tail.", 60, true),
            "A \x1b]8;;https://e.org/x\x1b\\\x1b[1;4;36;40mcode\x1b[0m\x1b]8;;\x1b\\ \
             tail.                                                "
        );
    }

    /// CommonMark gives an email autolink a `mailto:` destination, but
    /// pulldown-cmark leaves the scheme to the renderer and hands over the bare
    /// address — so the URL we printed was not a URL.
    #[test]
    fn an_email_autolink_keeps_its_mailto_scheme() {
        assert_eq!(
            plain("Mail <who@where.net> now.", 50, false),
            "Mail who@where.net (mailto:who@where.net) now.    "
        );
        assert_eq!(
            ansi("Mail <who@where.net> now.", 50, true),
            "Mail \x1b]8;;mailto:who@where.net\x1b\\\x1b[4;34mwho@where.net\x1b[0m\
             \x1b]8;;\x1b\\ now.                           "
        );
    }

    /// A badge wrapped in a link: `ImageItem` appends its title with the style
    /// open around it, so the alt text carries the link's `markdown.link_url`
    /// too, not just the OSC 8 target.
    #[test]
    fn an_image_inside_a_link_carries_the_links_style() {
        assert_eq!(
            ansi("[![badge](b.svg)](https://e.org)", 40, true),
            "\u{1f306} \x1b]8;;https://e.org\x1b\\\x1b[4;34mbadge\x1b[0m\
             \x1b]8;;\x1b\\                                "
        );
    }

    /// A single-tilde span inside a link label put BOTH tildes in front of the
    /// label, because the tilde went to the paragraph buffer while the label
    /// text accumulated in its own — characters reordered, not restyled.
    #[test]
    fn a_single_tilde_inside_a_link_label_keeps_its_place() {
        let out = plain("A [~a~ label](https://e.com) here.\n", 60, false);
        assert!(
            out.contains("~a~ label"),
            "tilde moved out of the label: {out:?}"
        );
        assert!(!out.contains("~~a"), "tildes were reordered: {out:?}");
    }

    /// Outside a link there may be no open buffer yet; routing the tilde
    /// through `as_mut()` dropped it and 11 of 102 sweep cases regressed.
    #[test]
    fn a_single_tilde_survives_with_no_buffer_open() {
        let out = plain("~5~10 and ~x~\n", 40, false);
        assert!(out.contains("~5~10"), "tilde dropped: {out:?}");
        assert!(out.contains("~x~"), "tilde dropped: {out:?}");
    }

    /// Table cells render unstyled (#9), but their tildes still pair by
    /// markdown-it's rules: upstream shows `~c~` with the `c` struck.
    #[test]
    fn table_cell_tildes_pair_like_markdown_it() {
        let out = plain("| h |\n|---|\n| ~~~c~~~ |\n", 20, false);
        assert!(out.contains("~c~"), "{out:?}");
        assert!(!out.contains("~~"), "{out:?}");
    }

    /// Tildes in a fenced block are code, not delimiters.
    #[test]
    fn code_block_tildes_are_untouched() {
        let out = plain("```\na ~~~x~~~ b\n```\n", 30, false);
        assert!(out.contains("a ~~~x~~~ b"), "{out:?}");
    }

    /// [DIVERGENCES §21](https://buchochelliq-labs.github.io/rs-rich-cli/DIVERGENCES/#21-strikethrough-across-emphasis-narrowed-in-0010): when a tilde pair would cross an emphasis span whose
    /// opener comes after the tilde opener, upstream dissolves the emphasis
    /// (`~~a *b~~ c*` strikes `a *b`); this port keeps pulldown-cmark's emphasis
    /// and leaves the tildes literal. Pinned so a fix shows up here.
    #[test]
    fn tildes_crossing_a_later_emphasis_stay_literal() {
        let out = plain("~~a *b~~ c*", 30, false);
        assert!(out.contains("~~a b~~ c"), "{out:?}");
    }
}
