//! Stylesheets: a CSS subset that styles and lays out nodes.
//!
//! ```css
//! /* A comment. */
//! table { color: $muted; }
//! #preview { size: 3fr; padding: 0 1; border: round $accent; }
//! .danger:focus { background: red; text-style: bold; }
//! panel label:hover { text-style: underline; }
//! ```
//!
//! A selector names a node's kind (`label`, `table`, `panel`, `column`:
//! what the inspector shows), its [name](crate::Node::name) (`#preview`),
//! its [classes](crate::Node::class) (`.danger`) and its states (`:focus`,
//! `:focus-within`, `:hover`, `:selected`, `:disabled`, `:error`, `:blur`,
//! `:enabled`, `:can-focus`; where it is among its siblings,
//! `:first-child`, `:last-child`, `:first-of-type`, `:last-of-type` (among
//! the siblings of its kind), `:odd`, `:even`, and `:empty`; the theme's
//! `:dark` and `:light`; `:ansi` while the theme's colours are the
//! terminal's own, `:nocolor` while the console shows no colour
//! (`NO_COLOR`), and `:inline` in an [inline](crate::App::inline) app), with
//! descendants separated by spaces and children by `>`; `*` is any node.
//! The more specific rule wins, then the later one. A rule may nest rules
//! (`&:hover { … }`, `& .title { … }`, `.title { … }`), read as their
//! flattened forms, and `$name: value;` at the top level declares a
//! variable later values use (a `$name` not declared is a theme style).
//!
//! Besides colours, text styles and layout, a rule may set `margin` (room
//! round the border), `visibility: hidden` (room kept, nothing drawn),
//! `scrollbar-color`, `scrollbar-background`, `scrollbar-color-hover` and
//! `scrollbar-size`, `offset` (drawn moved, its neighbours staying put),
//! `opacity` and `tint` (its colours faded into the ground, or moved
//! towards a colour), `text-opacity` (its text faded into its ground),
//! `outline` (a box over its edge, taking no room), `hatch` (its blank
//! cells filled with a character) and `keyline` (lines round and between
//! its children).
//!
//! Colours and text styles follow the states and
//! [`class_when`](crate::Node::class_when); layout (sizes, padding, the
//! border, `display`, `dock`, gaps and grid tracks) is decided by the kind,
//! name and fixed classes, again whenever the terminal's size crosses an
//! `@media` rule's bounds. What code sets wins over the sheet: `.fixed(3)`
//! beats `size: 5`.
//!
//! ```css
//! /* Rules that hold while the app is at most 80 columns wide. */
//! @media (max-width: 80) {
//!     #sidebar { display: none; }
//!     #main { grid-columns: 1fr; }
//! }
//! ```
//!
//! An `@media` condition is `(min-width: N)`, `(max-width: N)`,
//! `(min-height: N)` or `(max-height: N)`, in cells, inclusive as in CSS,
//! and several are joined with `and`. Width and height are the app's
//! [`viewport`](crate::viewport()).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use rich::{Color, Overflow, Style};

use crate::border::{Border, Edge, Sides, Title};
use crate::reactive::NodeId;
use crate::sizing::{Align, AlignContent, Justify, Size, TextAlign};

/// A parsed stylesheet: give it to [`App::stylesheet`](crate::App::stylesheet).
///
/// `Send + Sync`: a sheet can be parsed off the app's thread, or kept in a
/// `static`.
///
/// ```
/// use intuituive::Stylesheet;
/// use intuituive::prelude::*;
///
/// let sheet = Stylesheet::parse("#status { dock: bottom; size: 1; }").unwrap();
/// assert!(sheet.warnings().is_empty());
/// let app = App::new(|| column([label("status").name("status"), label("body")]))
///     .stylesheet("#status { dock: bottom; size: 1; }");
/// let mut driver = app.driver(10, 3);
/// driver.settle();
/// assert_eq!(driver.screen().plain()[2].trim_end(), "status");
/// ```
#[derive(Clone, Debug, Default)]
pub struct Stylesheet {
    /// One per selector, most specific (then latest) last.
    rules: Vec<Rule>,
    /// What was skipped: unknown properties, states, media features and
    /// at-rules.
    warnings: Vec<SheetError>,
}

/// Where a stylesheet stopped parsing, and why; or, in
/// [`Stylesheet::warnings`], something it skipped.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct SheetError {
    line: usize,
    column: usize,
    message: String,
}

impl SheetError {
    /// The line it is on, from 1.
    pub fn line(&self) -> usize {
        self.line
    }

    /// The column (in characters) it starts at, from 1.
    pub fn column(&self) -> usize {
        self.column
    }

    /// What is wrong, without the place.
    pub fn message(&self) -> &str {
        &self.message
    }
}

impl fmt::Display for SheetError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "line {}:{}: {}", self.line, self.column, self.message)
    }
}

impl std::error::Error for SheetError {}

#[derive(Clone, Debug)]
struct Rule {
    selector: Selector,
    decls: Arc<Decls>,
    /// The `@media` block it is in, if any.
    media: Option<Arc<Media>>,
}

/// An `@media` block's conditions, in cells, inclusive; all must hold.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Media {
    min_width: Option<u16>,
    max_width: Option<u16>,
    min_height: Option<u16>,
    max_height: Option<u16>,
}

impl Media {
    fn holds(&self, (width, height): (u16, u16)) -> bool {
        self.min_width.is_none_or(|n| width >= n)
            && self.max_width.is_none_or(|n| width <= n)
            && self.min_height.is_none_or(|n| height >= n)
            && self.max_height.is_none_or(|n| height <= n)
    }
}

impl Rule {
    /// Whether its `@media` conditions, if any, hold at `viewport`.
    fn applies(&self, viewport: (u16, u16)) -> bool {
        self.media
            .as_ref()
            .is_none_or(|media| media.holds(viewport))
    }
}

/// Compounds from the outermost ancestor to the node itself.
#[derive(Clone, Debug)]
struct Selector {
    parts: Vec<Compound>,
    /// How each part after the first relates to the one before it.
    joins: Vec<Combinator>,
    /// The theme states of an ancestor compound that names nothing else
    /// (`:dark #logo`): about the app, not a node, so they hold at the
    /// top as well.
    theme: Vec<State>,
}

/// How a compound relates to the one before it in a selector.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Combinator {
    /// A space: anywhere inside it.
    Descendant,
    /// `>`: directly inside it.
    Child,
}

#[derive(Clone, Debug, Default)]
struct Compound {
    kind: Option<String>,
    name: Option<String>,
    classes: Vec<String>,
    states: Vec<State>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum State {
    Focus,
    FocusWithin,
    Hover,
    Selected,
    Disabled,
    /// `:error`, or CSS's `:invalid`.
    Error,
    /// Not focused.
    Blur,
    /// Not disabled.
    Enabled,
    /// Takes the focus.
    CanFocus,
    /// Its parent's first or last child.
    FirstChild,
    LastChild,
    /// The first or last of its parent's children of its kind.
    FirstOfType,
    LastOfType,
    /// At an odd place among its siblings (the first, the third, …), or
    /// an even one, as CSS's `:nth-child(odd)` counts.
    Odd,
    Even,
    /// With no children.
    Empty,
    /// While the theme is dark, or light.
    Dark,
    Light,
    /// While the theme's colours are the terminal's (no truecolour).
    Ansi,
    /// While the console shows no colour.
    NoColor,
    /// In an inline app.
    Inline,
}

/// A colour, or a theme style's colour by name (`$accent`).
#[derive(Clone, Debug, PartialEq)]
enum Paint {
    Color(Color),
    Var(String),
}

/// Which edge a node keeps to in a [`column`](crate::column) (`top`,
/// `bottom`) or [`row`](crate::row) (`left`, `right`):
/// [`Node::dock`](crate::Node::dock), or a stylesheet's `dock`.
///
/// Closed: no variant is added in 1.x, so a `match` on it may be
/// exhaustive.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Dock {
    /// Along the top.
    Top,
    /// Along the bottom.
    Bottom,
    /// Down the left.
    Left,
    /// Down the right.
    Right,
}

#[derive(Clone, Debug, Default)]
struct Decls {
    color: Option<Paint>,
    background: Option<Paint>,
    text_style: Option<Style>,
    /// `Some(None)`: `border: none`.
    border: Option<Option<(Border, Option<Paint>)>>,
    border_title: Option<String>,
    title_align: Option<Align>,
    subtitle: Option<String>,
    subtitle_align: Option<Align>,
    sides: Option<Sides>,
    collapse: Option<bool>,
    text_align: Option<TextAlign>,
    text_wrap: Option<bool>,
    text_overflow: Option<Overflow>,
    size: Option<Size>,
    min: Option<u16>,
    max: Option<u16>,
    padding: Option<[u16; 4]>,
    margin: Option<[u16; 4]>,
    /// `visibility`: `Some(false)` is `hidden`.
    visible: Option<bool>,
    scrollbar_color: Option<Paint>,
    scrollbar_background: Option<Paint>,
    scrollbar_color_hover: Option<Paint>,
    /// `scrollbar-size-horizontal` and `scrollbar-size-vertical`.
    scrollbar_across: Option<u16>,
    scrollbar_down: Option<u16>,
    offset_x: Option<i16>,
    offset_y: Option<i16>,
    /// From 0 (gone) to 1.
    opacity: Option<f64>,
    text_opacity: Option<f64>,
    tint: Option<(Paint, f64)>,
    /// `Some(None)`: `outline: none`.
    outline: Option<Option<(Border, Option<Paint>)>>,
    hatch: Option<Option<(char, Paint, f64)>>,
    keyline: Option<Option<(Border, Option<Paint>)>>,
    gap: Option<u16>,
    grid_columns: Option<Vec<Size>>,
    grid_rows: Option<Vec<Size>>,
    hidden: Option<bool>,
    dock: Option<Dock>,
    align_items: Option<Align>,
    /// `Some(None)` is `align-self: auto`, which undoes an earlier rule's.
    align_self: Option<Option<Align>>,
    justify: Option<Justify>,
    wrap: Option<bool>,
    align_content: Option<AlignContent>,
}

/// What a sheet decides about a node's layout.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Layout {
    pub size: Option<Size>,
    pub min: Option<u16>,
    pub max: Option<u16>,
    /// Top, right, bottom, left.
    pub padding: [u16; 4],
    /// Whether a rule set the padding (`padding: 0` too).
    pub padding_set: bool,
    /// Room kept round the node's border, the same way round.
    pub margin: [u16; 4],
    /// `visibility: hidden`: its room is kept, and nothing in it drawn.
    pub invisible: bool,
    /// `offset`: where it draws, moved this far from where it is laid
    /// out (across, down), its neighbours staying where they are.
    pub offset: (i16, i16),
    /// `opacity`, from 0 to 1: its colours this far from the ground
    /// behind it to their own.
    pub opacity: Option<f64>,
    /// `text-opacity`, from 0 to 1: its text's colour this far from the
    /// ground under it to its own, the ground staying as it is.
    pub text_opacity: Option<f64>,
    /// `tint`: its colours moved this far towards a colour.
    pub tint: Option<(Color, f64)>,
    /// `outline`: a line drawn over its edge, taking no room.
    pub outline: Option<(Border, Style)>,
    /// `hatch`: a character filling its blank cells, in a colour this far
    /// from the ground.
    pub hatch: Option<(char, Color, f64)>,
    /// `keyline`: lines round and between its children.
    pub keyline: Option<(Border, Style)>,
    /// `scrollbar-size`: how many cells its bars across and down take.
    pub scrollbar_size: (Option<u16>, Option<u16>),
    /// Theme styles the sheet gives the node, as
    /// [`theme_styles`](crate::Node::theme_styles) does (the scrollbar's).
    pub theme_styles: Vec<(String, String)>,
    pub border: Option<(Border, Style)>,
    /// `border: none` was said, which takes a panel's own border away.
    pub no_border: bool,
    pub border_title: Option<String>,
    /// `border-title-align`, `border-subtitle` (the bottom edge's title)
    /// and `border-subtitle-align`.
    pub title_align: Option<Align>,
    pub subtitle: Option<String>,
    pub subtitle_align: Option<Align>,
    /// `border-sides`.
    pub sides: Option<Sides>,
    /// `border-collapse: collapse`.
    pub collapse: Option<bool>,
    /// `text-align`, `text-wrap` and `text-overflow`.
    pub text_align: Option<TextAlign>,
    pub text_wrap: Option<bool>,
    pub text_overflow: Option<Overflow>,
    pub hidden: bool,
    pub dock: Option<Dock>,
    pub gap: Option<u16>,
    pub grid_columns: Option<Vec<Size>>,
    pub grid_rows: Option<Vec<Size>>,
    pub align_items: Option<Align>,
    pub align_self: Option<Align>,
    pub justify: Option<Justify>,
    pub wrap: Option<bool>,
    pub align_content: Option<AlignContent>,
}

impl Layout {
    /// Cells the border and padding take: top, right, bottom, left. Only a
    /// node with a border has a box (and titles on it), each side of it a
    /// cell when it is drawn or holds a title.
    pub(crate) fn insets(&self) -> [u16; 4] {
        let frame = match &self.border {
            Some((kind, _)) => crate::border::insets(*kind, self.sides(), &self.titles()),
            None => [0; 4],
        };
        let mut out = self.padding;
        for ((side, edge), margin) in out.iter_mut().zip(frame).zip(self.margin) {
            *side = side.saturating_add(edge).saturating_add(margin);
        }
        out
    }

    /// `rect` less the margin: where the node's box (its border and
    /// colours) goes.
    pub(crate) fn boxed(&self, rect: crate::screen::Rect) -> crate::screen::Rect {
        let [top, right, bottom, left] = self.margin;
        crate::screen::Rect::new(
            rect.x.saturating_add(left),
            rect.y.saturating_add(top),
            rect.width.saturating_sub(left.saturating_add(right)),
            rect.height.saturating_sub(top.saturating_add(bottom)),
        )
    }

    /// The sides its border draws: all, unless `border-sides` says.
    pub(crate) fn sides(&self) -> Sides {
        self.sides.unwrap_or_default()
    }

    /// Its `border-title` and `border-subtitle`, on the top and bottom
    /// edges.
    pub(crate) fn titles(&self) -> Vec<Title> {
        let title = |text: &Option<String>, edge, align: Option<Align>| {
            text.as_ref()
                .filter(|text| !text.is_empty())
                .map(|text| Title::new(edge, align.unwrap_or(Align::Start), text.clone()))
        };
        title(&self.border_title, Edge::Top, self.title_align)
            .into_iter()
            .chain(title(&self.subtitle, Edge::Bottom, self.subtitle_align))
            .collect()
    }
}

/// A node as selectors see it.
pub(crate) struct Element {
    pub id: NodeId,
    pub kind: &'static str,
    pub name: Option<String>,
    /// Fixed classes, then the [`class_when`](crate::Node::class_when)
    /// classes that hold now.
    pub classes: Vec<String>,
    pub fixed: usize,
    /// Every class it may have while a condition holds.
    pub maybe: Vec<String>,
    pub selected: bool,
    pub disabled: bool,
    pub error: bool,
    pub focusable: bool,
    /// Its place among its parent's children, and how many there are.
    pub index: usize,
    pub siblings: usize,
    /// Its place among its parent's children of its kind, and how many
    /// there are.
    pub kind_index: usize,
    pub kind_siblings: usize,
    /// How many children it has.
    pub children: usize,
}

/// What a node's colours and text style may follow, found once per sheet.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Watch {
    /// The rules with colours or a text style that could ever match it
    /// (states and conditional classes as if they held), in the sheet's
    /// order; `None` when none could.
    pub rules: Option<std::rc::Rc<[u32]>>,
    /// Whether one of them asks about the focus, or the pointer.
    pub focus: bool,
    pub hover: bool,
}

/// How strictly a selector is matched.
#[derive(Clone, Copy)]
enum Mode<'a> {
    /// For layout: no states, fixed classes only.
    Fixed,
    /// Could it ever match: states and conditional classes as if they held.
    Loose,
    /// Now.
    Exact(&'a States<'a>),
}

/// The states selectors ask about, as the app has them now.
pub(crate) struct States<'a> {
    pub focus: &'a [NodeId],
    pub hover: &'a [NodeId],
    /// The theme is dark.
    pub dark: bool,
    /// The theme's colours are the terminal's own (`:ansi`).
    pub ansi: bool,
    /// The console shows no colour (`:nocolor`).
    pub nocolor: bool,
    /// The app is inline (`:inline`).
    pub inline: bool,
}

/// Fetch a theme style by name, for `$name`.
pub(crate) type Vars<'a> = &'a dyn Fn(&str) -> Option<Style>;

impl Stylesheet {
    /// Parse `css`, or say where and why it does not parse.
    ///
    /// What a newer version may add is skipped, not refused: a property,
    /// a state, an `@media` feature or an at-rule this version does not
    /// know leaves out its declaration, its selector, its `@media` block or
    /// its at-rule, and the rest of the sheet applies. Each is in
    /// [`warnings`](Self::warnings). A mistake in what this version knows
    /// (a bad value, an unclosed block, a malformed selector) is an error.
    /// The grammar is written down in [`docs/formats/stylesheet.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/stylesheet/).
    ///
    /// Nesting and variables are bounded, so a stylesheet parses in time
    /// linear in its length: rules nest at most 32 deep, and the text they
    /// expand to (each nested selector, read with its parents' as `&`
    /// repeats them, and each value with its variables put in) is at most
    /// four times the stylesheet's length, or 64 KiB for a shorter one.
    /// Past either, it does not parse.
    ///
    /// ```
    /// use intuituive::Stylesheet;
    ///
    /// assert!(Stylesheet::parse("label { color: red; }").is_ok());
    /// let sheet = Stylesheet::parse("label {\n  colour: red;\n  color: blue;\n}").unwrap();
    /// let warning = &sheet.warnings()[0];
    /// assert_eq!((warning.line(), warning.message()), (2, "unknown property `colour`: skipped"));
    /// let error = Stylesheet::parse("label {\n  color: nope;\n}").unwrap_err();
    /// assert_eq!((error.line(), error.message()), (2, "`nope` is not a colour"));
    /// ```
    pub fn parse(css: &str) -> Result<Stylesheet, SheetError> {
        let plain = without_comments(css)
            .map_err(|at| Parser::new(css).error(at, "a comment that never ends"))?;
        Parser::new(&plain).sheet()
    }

    /// Whether it has no rules.
    pub fn is_empty(&self) -> bool {
        self.rules.is_empty()
    }

    /// What parsing skipped, in the order met: each unknown property,
    /// state, `@media` feature or at-rule, with where it is.
    /// [`App::stylesheet`](crate::App::stylesheet) shows them in a toast,
    /// and the inspector lists them.
    pub fn warnings(&self) -> &[SheetError] {
        &self.warnings
    }

    /// Whether each of its `@media` blocks holds at `viewport`, in order:
    /// what the layout depends on beyond the nodes. Empty when it has none.
    pub(crate) fn media_key(&self, viewport: (u16, u16)) -> Vec<bool> {
        let mut seen: Vec<&Arc<Media>> = Vec::new();
        for media in self.rules.iter().filter_map(|rule| rule.media.as_ref()) {
            if !seen.iter().any(|m| Arc::ptr_eq(m, media)) {
                seen.push(media);
            }
        }
        seen.iter().map(|media| media.holds(viewport)).collect()
    }

    /// Whether it has `@media` rules.
    pub(crate) fn has_media(&self) -> bool {
        self.rules.iter().any(|rule| rule.media.is_some())
    }

    /// Which rules with colours or a text style could ever match the last
    /// node of `chain`, and whether any of them asks about the focus and
    /// the pointer: what the node must draw again for, and the only rules
    /// [`style`](Self::style) need look at while the sheet's generation
    /// holds.
    pub(crate) fn watches(&self, chain: &[Element], viewport: (u16, u16)) -> Watch {
        let mut out = Watch::default();
        let mut rules = Vec::new();
        for (index, rule) in self.rules.iter().enumerate() {
            let d = &rule.decls;
            if d.color.is_none() && d.background.is_none() && d.text_style.is_none() {
                continue;
            }
            if !rule.applies(viewport) || !rule.selector.matches(chain, Mode::Loose) {
                continue;
            }
            rules.push(index as u32);
            for part in &rule.selector.parts {
                for state in &part.states {
                    match state {
                        State::Hover => out.hover = true,
                        State::Focus | State::FocusWithin | State::Blur => out.focus = true,
                        _ => {}
                    }
                }
            }
        }
        if !rules.is_empty() {
            out.rules = Some(rules.into());
        }
        out
    }

    /// The layout the rules without states or conditional classes give
    /// the last node of `chain`, at `viewport`.
    pub(crate) fn layout(&self, chain: &[Element], vars: Vars, viewport: (u16, u16)) -> Layout {
        let mut out = Layout::default();
        let mut border: Option<Option<(Border, Option<Paint>)>> = None;
        let (mut scrollbar_color, mut scrollbar_background) = (None, None);
        let mut scrollbar_hover = None;
        let mut outline: Option<Option<(Border, Option<Paint>)>> = None;
        let mut keyline: Option<Option<(Border, Option<Paint>)>> = None;
        let mut hatch: Option<Option<(char, Paint, f64)>> = None;
        let mut tint: Option<(Paint, f64)> = None;
        for rule in self.rules.iter().filter(|rule| rule.applies(viewport)) {
            if !rule.selector.matches(chain, Mode::Fixed) {
                continue;
            }
            let d = &rule.decls;
            out.size = d.size.or(out.size);
            out.min = d.min.or(out.min);
            out.max = d.max.or(out.max);
            out.padding = d.padding.unwrap_or(out.padding);
            out.padding_set |= d.padding.is_some();
            out.margin = d.margin.unwrap_or(out.margin);
            out.invisible = d.visible.map_or(out.invisible, |visible| !visible);
            if let Some(paint) = &d.scrollbar_color {
                scrollbar_color = Some(paint.clone());
            }
            if let Some(paint) = &d.scrollbar_background {
                scrollbar_background = Some(paint.clone());
            }
            if let Some(paint) = &d.scrollbar_color_hover {
                scrollbar_hover = Some(paint.clone());
            }
            out.scrollbar_size.0 = d.scrollbar_across.or(out.scrollbar_size.0);
            out.scrollbar_size.1 = d.scrollbar_down.or(out.scrollbar_size.1);
            out.offset.0 = d.offset_x.unwrap_or(out.offset.0);
            out.offset.1 = d.offset_y.unwrap_or(out.offset.1);
            out.opacity = d.opacity.or(out.opacity);
            out.text_opacity = d.text_opacity.or(out.text_opacity);
            if d.tint.is_some() {
                tint = d.tint.clone();
            }
            if d.outline.is_some() {
                outline = d.outline.clone();
            }
            if d.keyline.is_some() {
                keyline = d.keyline.clone();
            }
            if d.hatch.is_some() {
                hatch = d.hatch.clone();
            }
            if d.border.is_some() {
                border = d.border.clone();
            }
            if d.border_title.is_some() {
                out.border_title = d.border_title.clone();
            }
            if d.subtitle.is_some() {
                out.subtitle = d.subtitle.clone();
            }
            out.title_align = d.title_align.or(out.title_align);
            out.subtitle_align = d.subtitle_align.or(out.subtitle_align);
            out.sides = d.sides.or(out.sides);
            out.collapse = d.collapse.or(out.collapse);
            out.text_align = d.text_align.or(out.text_align);
            out.text_wrap = d.text_wrap.or(out.text_wrap);
            out.text_overflow = d.text_overflow.or(out.text_overflow);
            out.hidden = d.hidden.unwrap_or(out.hidden);
            out.dock = d.dock.or(out.dock);
            out.gap = d.gap.or(out.gap);
            out.align_items = d.align_items.or(out.align_items);
            if let Some(align_self) = d.align_self {
                out.align_self = align_self;
            }
            out.justify = d.justify.or(out.justify);
            out.wrap = d.wrap.or(out.wrap);
            out.align_content = d.align_content.or(out.align_content);
            if d.grid_columns.is_some() {
                out.grid_columns = d.grid_columns.clone();
            }
            if d.grid_rows.is_some() {
                out.grid_rows = d.grid_rows.clone();
            }
        }
        // The scrollbar draws in theme styles: the thumb's colour, and the
        // track's ground under its usual line.
        let named = |paint: Option<Paint>| {
            paint
                .and_then(|paint| paint_style(&paint, vars))
                .map(|(color, _)| color.name.to_string())
        };
        if let Some(color) = named(scrollbar_color) {
            out.theme_styles
                .push(("scrollbar.thumb".to_string(), color));
        }
        if let Some(color) = named(scrollbar_hover) {
            out.theme_styles
                .push(("scrollbar.thumb.hover".to_string(), color));
        }
        if let Some(ground) = named(scrollbar_background) {
            out.theme_styles
                .push(("scrollbar".to_string(), format!("bright_black on {ground}")));
            out.theme_styles.push((
                "scrollbar.arrow".to_string(),
                format!("bright_black on {ground}"),
            ));
        }
        out.no_border = matches!(border, Some(None));
        let line = |line: Option<Option<(Border, Option<Paint>)>>| {
            line.flatten().map(|(kind, paint)| {
                let style = paint
                    .and_then(|paint| paint_style(&paint, vars))
                    .map(|(color, style)| {
                        style.unwrap_or_else(|| Style::from_color(Some(color), None))
                    })
                    .unwrap_or_default();
                (kind, style)
            })
        };
        out.border = line(border);
        out.outline = line(outline);
        out.keyline = line(keyline);
        out.hatch = hatch
            .flatten()
            .and_then(|(c, paint, alpha)| Some((c, paint_style(&paint, vars)?.0, alpha)));
        out.tint = tint.and_then(|(paint, alpha)| Some((paint_style(&paint, vars)?.0, alpha)));
        out
    }

    /// The colours and text style the rules give the last node of `chain`
    /// in `states`, at `viewport`, if any do. Only `candidates` are
    /// looked at: the rules [`watches`](Self::watches) found could match
    /// it, in the sheet's order.
    pub(crate) fn style_among(
        &self,
        candidates: &[u32],
        chain: &[Element],
        states: &States,
        vars: Vars,
        viewport: (u16, u16),
    ) -> Option<Style> {
        let mut color = None;
        let mut background = None;
        let mut text: Option<Style> = None;
        let mut any = false;
        let rules = candidates
            .iter()
            .filter_map(|&index| self.rules.get(index as usize));
        for rule in rules.filter(|rule| rule.applies(viewport)) {
            if !rule.selector.matches(chain, Mode::Exact(states)) {
                continue;
            }
            let d = &rule.decls;
            if let Some(paint) = &d.color {
                color = paint_style(paint, vars).map(|(c, _)| c).or(color);
                any = true;
            }
            if let Some(paint) = &d.background {
                background = paint_style(paint, vars).map(|(c, _)| c).or(background);
                any = true;
            }
            // A later rule's text style replaces an earlier one's.
            if let Some(style) = &d.text_style {
                text = Some(style.clone());
                any = true;
            }
        }
        any.then(|| {
            let colors = Style::from_color(color, background);
            match text {
                Some(text) => text.combine(&colors),
                None => colors,
            }
        })
    }
}

#[cfg(test)]
impl Stylesheet {
    /// [`style_among`](Self::style_among) the rules
    /// [`watches`](Self::watches) finds, as a node draws with them.
    fn style(
        &self,
        chain: &[Element],
        states: &States,
        vars: Vars,
        viewport: (u16, u16),
    ) -> Option<Style> {
        let rules = self.watches(chain, viewport).rules?;
        self.style_among(&rules, chain, states, vars, viewport)
    }
}

/// A paint's colour, and with `$name`, the theme style it named.
fn paint_style(paint: &Paint, vars: Vars) -> Option<(Color, Option<Style>)> {
    match paint {
        Paint::Color(color) => Some((color.clone(), None)),
        Paint::Var(name) => {
            let style = vars(name)?;
            let color = style.color().or(style.bgcolor()).cloned()?;
            Some((color, Some(style)))
        }
    }
}

impl Selector {
    fn specificity(&self) -> (usize, usize, usize) {
        self.parts
            .iter()
            .fold((0, self.theme.len(), 0), |(a, b, c), part| {
                (
                    a + usize::from(part.name.is_some()),
                    b + part.classes.len() + part.states.len(),
                    c + usize::from(part.kind.is_some()),
                )
            })
    }

    /// Whether this matches the last node of `chain`.
    fn matches(&self, chain: &[Element], states: Mode) -> bool {
        let theme = self.theme.is_empty()
            || match states {
                Mode::Fixed => false,
                Mode::Loose => true,
                Mode::Exact(now) => self.theme.iter().all(|state| match state {
                    State::Dark => now.dark,
                    _ => !now.dark,
                }),
            };
        if !theme {
            return false;
        }
        match (self.parts.len(), chain.len()) {
            (0, _) | (_, 0) => false,
            (parts, nodes) => self.matches_at(parts - 1, nodes - 1, chain, states),
        }
    }

    /// Whether part `part` matches node `at` of `chain`, and the parts
    /// before it the nodes above, as their combinators say: right to left,
    /// trying each ancestor a descendant combinator could mean.
    fn matches_at(&self, part: usize, at: usize, chain: &[Element], states: Mode) -> bool {
        if !self.parts[part].matches(&chain[at], states) {
            return false;
        }
        if part == 0 {
            return true;
        }
        match self.joins[part - 1] {
            Combinator::Child => at > 0 && self.matches_at(part - 1, at - 1, chain, states),
            Combinator::Descendant => (0..at)
                .rev()
                .any(|up| self.matches_at(part - 1, up, chain, states)),
        }
    }
}

impl Compound {
    fn matches(&self, element: &Element, mode: Mode) -> bool {
        if self
            .kind
            .as_deref()
            .is_some_and(|kind| kind != element.kind)
        {
            return false;
        }
        if self.name.is_some() && self.name != element.name {
            return false;
        }
        let has = |class: &String| match mode {
            Mode::Fixed => element.classes[..element.fixed].contains(class),
            Mode::Loose => element.classes.contains(class) || element.maybe.contains(class),
            Mode::Exact(_) => element.classes.contains(class),
        };
        if !self.classes.iter().all(has) {
            return false;
        }
        let states = match mode {
            Mode::Fixed => return self.states.is_empty(),
            Mode::Loose => return true,
            Mode::Exact(states) => states,
        };
        self.states.iter().all(|state| match state {
            State::Focus => states.focus.last() == Some(&element.id),
            State::FocusWithin => states.focus.contains(&element.id),
            State::Hover => states.hover.contains(&element.id),
            State::Selected => element.selected,
            State::Disabled => element.disabled,
            State::Error => element.error,
            State::Blur => states.focus.last() != Some(&element.id),
            State::Enabled => !element.disabled,
            State::CanFocus => element.focusable,
            State::FirstChild => element.index == 0,
            State::LastChild => element.index + 1 >= element.siblings,
            State::FirstOfType => element.kind_index == 0,
            State::LastOfType => element.kind_index + 1 >= element.kind_siblings,
            State::Odd => element.index.is_multiple_of(2),
            State::Even => !element.index.is_multiple_of(2),
            State::Empty => element.children == 0,
            State::Dark => states.dark,
            State::Light => !states.dark,
            State::Ansi => states.ansi,
            State::NoColor => states.nocolor,
            State::Inline => states.inline,
        })
    }
}

/// How deep rules nest, at most.
const MAX_NESTING: usize = 32;

/// How many bytes of text nesting and variables may expand a stylesheet to,
/// at least; a longer stylesheet may expand to four times its length.
const MIN_EXPANSION: usize = 64 * 1024;

struct Parser<'a> {
    text: &'a str,
    at: usize,
    /// The variables declared so far (`$name: value;`), each name's latest.
    vars: HashMap<String, String>,
    /// How many bytes nested selectors and substituted values may take.
    budget: usize,
    /// How many of them they have taken so far.
    spent: Cell<usize>,
    /// What was skipped (see [`Stylesheet::warnings`]).
    warnings: RefCell<Vec<SheetError>>,
}

/// Whether a parse error is about something this version does not know
/// (a property, a state, a media feature): a warning, not an error.
fn unknown(message: &str) -> bool {
    message.starts_with("unknown ")
}

/// The rules parsed so far, each with its specificity and its order.
type Parsed = Vec<(Rule, (usize, usize, usize), usize)>;

impl<'a> Parser<'a> {
    fn new(text: &'a str) -> Parser<'a> {
        Parser {
            text,
            at: 0,
            // The spacing scale, which a sheet's own `$name: value;` of
            // the same name replaces.
            vars: crate::design::space::TOKENS
                .iter()
                .map(|(name, value)| (name.to_string(), value.to_string()))
                .collect(),
            budget: text.len().saturating_mul(4).max(MIN_EXPANSION),
            spent: Cell::new(0),
            warnings: RefCell::new(Vec::new()),
        }
    }

    /// Note that something at `at` was skipped; the same note at the same
    /// place (a nested rule under a skipped selector) once.
    fn warn(&self, at: usize, message: impl Into<String>) {
        let warning = self.error(at, message);
        let mut warnings = self.warnings.borrow_mut();
        if !warnings.contains(&warning) {
            warnings.push(warning);
        }
    }

    fn error(&self, at: usize, message: impl Into<String>) -> SheetError {
        let before = &self.text[..at.min(self.text.len())];
        let line = before.matches('\n').count() + 1;
        let column = before.rsplit('\n').next().map_or(0, |l| l.chars().count()) + 1;
        SheetError {
            line,
            column,
            message: message.into(),
        }
    }

    /// Take `bytes` of the expansion budget, or say there is not enough.
    fn spend(&self, bytes: usize) -> bool {
        let spent = self.spent.get().saturating_add(bytes);
        self.spent.set(spent);
        spent <= self.budget
    }

    fn rest(&self) -> &'a str {
        &self.text[self.at..]
    }

    /// Skip spaces (comments are spaces by now).
    fn skip(&mut self) {
        let rest = self.rest();
        self.at += rest.len() - rest.trim_start().len();
    }

    fn sheet(mut self) -> Result<Stylesheet, SheetError> {
        let mut rules: Vec<(Rule, (usize, usize, usize), usize)> = Vec::new();
        self.rules(&mut rules, None)?;
        rules.sort_by_key(|(_, specificity, order)| (*specificity, *order));
        Ok(Stylesheet {
            rules: rules.into_iter().map(|(rule, _, _)| rule).collect(),
            warnings: self.warnings.into_inner(),
        })
    }

    /// Rules up to the end of the text, or, inside an `@media` block
    /// (`media`, with where it starts), up to the `}` that closes it.
    fn rules(
        &mut self,
        rules: &mut Parsed,
        media: Option<(Arc<Media>, usize)>,
    ) -> Result<(), SheetError> {
        loop {
            self.skip();
            if self.rest().is_empty() {
                return match media {
                    Some((_, at)) => Err(self.error(at, "an `@media` block with no `}`")),
                    None => Ok(()),
                };
            }
            let start = self.at;
            if media.is_some() && self.rest().starts_with('}') {
                self.at += 1;
                return Ok(());
            }
            if self.rest().starts_with('$') {
                self.variable()?;
                continue;
            }
            if self.rest().starts_with('@') {
                let mark = find_unquoted_either(self.rest(), '{', ';');
                let word_end = self.rest()[1..]
                    .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
                    .map_or(self.rest().len(), |end| end + 1);
                let word = &self.rest()[..word_end];
                if word != "@media" {
                    // An at-rule this version does not know: skipped,
                    // statement (`@name …;`) or block (`@name … { … }`).
                    match mark {
                        Some((semi, ';')) => self.at += semi + 1,
                        Some((open, _)) => {
                            let inner = self.at + open + 1;
                            let Some(close) = find_close(&self.text[inner..]) else {
                                return Err(
                                    self.error(start, format!("a `{word}` block with no `}}`"))
                                );
                            };
                            self.at = inner + close + 1;
                        }
                        None => {
                            return Err(
                                self.error(start, format!("a `{word}` rule with no `;` or `{{`"))
                            );
                        }
                    }
                    self.warn(start, format!("unknown at-rule `{word}`: skipped"));
                    continue;
                }
                if media.is_some() {
                    return Err(self.error(start, "an `@media` block inside another"));
                }
                let Some(open) = find_unquoted(self.rest(), '{') else {
                    return Err(self.error(start, "an `@media` rule with no `{`"));
                };
                let head = self.rest()[..open].trim_end();
                // `@media (max-width: 80)`, or `@media(max-width: 80)`.
                let query = match head.strip_prefix("@media") {
                    Some(query)
                        if query.is_empty()
                            || query.starts_with(char::is_whitespace)
                            || query.starts_with('(') =>
                    {
                        query
                    }
                    _ => {
                        let word = head.split_whitespace().next().unwrap_or(head);
                        return Err(self.error(
                            start,
                            format!("`{word}`: only `@media` rules are supported"),
                        ));
                    }
                };
                self.at += open + 1;
                match parse_media(query.trim()) {
                    Ok(conditions) => {
                        self.rules(rules, Some((Arc::new(conditions), start)))?;
                    }
                    Err(e) if unknown(&e) => {
                        // Read (its syntax still checked) and left out.
                        self.warn(start, format!("{e}: the block is skipped"));
                        let mut skipped = Vec::new();
                        self.rules(&mut skipped, Some((Arc::new(Media::default()), start)))?;
                    }
                    Err(e) => return Err(self.error(start, e)),
                }
                continue;
            }
            let Some(open) = find_unquoted(self.rest(), '{') else {
                return Err(self.error(start, "a selector with no `{`"));
            };
            let head = &self.rest()[..open];
            if head.contains('}') {
                return Err(self.error(start + head.find('}').unwrap_or(0), "a `}` with no rule"));
            }
            let selectors: Vec<String> = head.split(',').map(|s| s.trim().to_string()).collect();
            let body_start = self.at + open + 1;
            let Some(close) = find_close(&self.text[body_start..]) else {
                return Err(self.error(start, "a rule with no `}`"));
            };
            let media_now = media.as_ref().map(|(media, _)| Arc::clone(media));
            self.rule(
                rules,
                start,
                &selectors,
                body_start,
                body_start + close,
                &media_now,
                0,
            )?;
            self.at = body_start + close + 1;
        }
    }

    /// `$name: value;` at the top level: a variable later values use.
    fn variable(&mut self) -> Result<(), SheetError> {
        let start = self.at;
        let end = find_unquoted(self.rest(), ';').unwrap_or(self.rest().len());
        let line = &self.rest()[..end];
        let Some((name, value)) = line.split_once(':') else {
            return Err(self.error(start, format!("`{}` is not `$name: value;`", line.trim())));
        };
        let name = name.trim().trim_start_matches('$');
        if !is_ident(name) {
            return Err(self.error(start, format!("`${name}` is not a variable name")));
        }
        let value = self
            .substitute(value.trim())
            .map_err(|e| self.error(start, e))?;
        if value.is_empty() {
            return Err(self.error(start, format!("`${name}` has no value")));
        }
        self.vars.insert(name.to_string(), value);
        self.at += (end + 1).min(self.rest().len());
        Ok(())
    }

    /// `value` with each declared `$variable` in it replaced by its value;
    /// a name not declared stays, for a theme style (`$accent`). The error
    /// is that the values put in run past the expansion budget.
    fn substitute(&self, value: &str) -> Result<String, String> {
        if !value.contains('$') {
            return Ok(value.to_string());
        }
        let mut out = String::with_capacity(value.len());
        let mut rest = value;
        while let Some(at) = rest.find('$') {
            out.push_str(&rest[..at]);
            let after = &rest[at + 1..];
            let len = after
                .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
                .unwrap_or(after.len());
            let name = &after[..len];
            match self.vars.get(name) {
                Some(known) => {
                    if !self.spend(known.len()) {
                        return Err(self.too_long("variables"));
                    }
                    out.push_str(known);
                }
                None => {
                    out.push('$');
                    out.push_str(name);
                }
            }
            rest = &after[len..];
        }
        out.push_str(rest);
        Ok(out)
    }

    /// The error for expanding past the budget, by `what`.
    fn too_long(&self, what: &str) -> String {
        format!("{what} expand this stylesheet past {} bytes", self.budget)
    }

    /// The rule for `selectors` (as written, before nesting is flattened)
    /// whose body is `body_start..body_end`: its declarations, then the
    /// rules nested in it (`&:hover { … }`, `.title { … }`), each read as
    /// its flattened form and ordered after it. `depth` is how many rules
    /// it is nested in.
    #[allow(clippy::too_many_arguments)]
    fn rule(
        &self,
        rules: &mut Parsed,
        start: usize,
        selectors: &[String],
        body_start: usize,
        body_end: usize,
        media: &Option<Arc<Media>>,
        depth: usize,
    ) -> Result<(), SheetError> {
        let mut parsed = Vec::new();
        for selector in selectors {
            match parse_selector(selector) {
                Ok(selector) => parsed.push(selector),
                // A selector with a state this version does not know
                // matches nothing: left out.
                Err(e) if unknown(&e) => self.warn(start, format!("{e}: `{selector}` is skipped")),
                Err(e) => return Err(self.error(start, e)),
            }
        }
        // This rule's place comes before its nested rules'.
        let first = rules.len();
        let count = parsed.len();
        for selector in parsed {
            let specificity = selector.specificity();
            let order = rules.len();
            rules.push((
                Rule {
                    selector,
                    decls: Arc::new(Decls::default()),
                    media: media.clone(),
                },
                specificity,
                order,
            ));
        }
        let mut decls = Decls::default();
        let mut at = body_start;
        while at < body_end {
            let body = &self.text[at..body_end];
            let skipped = body.len() - body.trim_start().len();
            at += skipped;
            if at >= body_end {
                break;
            }
            let body = &self.text[at..body_end];
            // A `{` before the first `;` opens a nested rule; found in one
            // pass, so a long body is not scanned again for each item.
            let mark = find_unquoted_either(body, '{', ';');
            match mark.filter(|&(_, c)| c == '{') {
                Some((open, _)) => {
                    // A nested rule.
                    if depth + 1 >= MAX_NESTING {
                        return Err(
                            self.error(at, format!("rules nested more than {MAX_NESTING} deep"))
                        );
                    }
                    let head = &body[..open];
                    let inner = at + open + 1;
                    let Some(close) = find_close(&self.text[inner..body_end]) else {
                        return Err(self.error(at, "a nested rule with no `}`"));
                    };
                    let mut nested = Vec::new();
                    for child in head.split(',').map(str::trim) {
                        for parent in selectors {
                            // Count the selector before building it: `&`
                            // and lists multiply as rules nest.
                            if !self.spend(flattened_len(parent, child) + 1) {
                                return Err(self.error(at, self.too_long("nested selectors")));
                            }
                            nested.push(flatten(parent, child));
                        }
                    }
                    self.rule(rules, at, &nested, inner, inner + close, media, depth + 1)?;
                    at = inner + close + 1;
                }
                None => {
                    let semi = mark.map_or(body.len(), |(semi, _)| semi);
                    let part = &body[..semi];
                    let line = part.trim();
                    if line.starts_with('$') {
                        return Err(self.error(at, "variables are declared at the top level"));
                    }
                    let Some((property, value)) = line.split_once(':') else {
                        return Err(self.error(at, format!("`{line}` is not `property: value`")));
                    };
                    let value = self
                        .substitute(value.trim())
                        .map_err(|e| self.error(at, e))?;
                    match declare(&mut decls, property.trim(), &value) {
                        Ok(()) => {}
                        Err(e) if unknown(&e) => self.warn(at, format!("{e}: skipped")),
                        Err(e) => return Err(self.error(at, e)),
                    }
                    at += semi + 1;
                }
            }
        }
        let decls = Arc::new(decls);
        for (rule, _, _) in &mut rules[first..first + count] {
            rule.decls = Arc::clone(&decls);
        }
        Ok(())
    }
}

/// A nested selector read with its parent's: `&` is the parent (`&:hover`,
/// `& .title`); without one it is a descendant (`.title`) or, with a
/// leading `>`, a child.
fn flatten(parent: &str, child: &str) -> String {
    if child.contains('&') {
        child.replace('&', parent)
    } else {
        format!("{parent} {child}")
    }
}

/// How long `flatten(parent, child)` is, without building it.
fn flattened_len(parent: &str, child: &str) -> usize {
    match child.matches('&').count() {
        0 => parent.len() + 1 + child.len(),
        amps => (child.len() - amps).saturating_add(amps.saturating_mul(parent.len())),
    }
}

/// Where the `}` that closes a block opened just before `text` is, past
/// any blocks nested in it, outside quoted strings.
fn find_close(text: &str) -> Option<usize> {
    let mut depth = 0usize;
    let mut quote = None;
    for (i, ch) in text.char_indices() {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == '{' => depth += 1,
            None if ch == '}' => match depth.checked_sub(1) {
                Some(d) => depth = d,
                None => return Some(i),
            },
            None => {}
        }
    }
    None
}

/// `css` with each comment blanked to spaces (its line breaks kept), so
/// offsets, lines and columns still point into the text as written, and a
/// brace or a semicolon in a comment means nothing. A comment is only one
/// outside a quoted string. The error is where a comment never ends.
fn without_comments(css: &str) -> Result<String, usize> {
    let bytes = css.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut quote = None;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if bytes[i..].starts_with(b"/*") => {
                let end = css[i + 2..].find("*/").ok_or(i)? + i + 4;
                out.extend(
                    bytes[i..end]
                        .iter()
                        .map(|&c| if c == b'\n' { c } else { b' ' }),
                );
                i = end;
                continue;
            }
            None => {}
        }
        out.push(b);
        i += 1;
    }
    // Only whole comments were replaced, by ASCII: still UTF-8.
    Ok(String::from_utf8(out).expect("comments blanked whole"))
}

/// Where `c` first appears in `text` outside a quoted string.
fn find_unquoted(text: &str, c: char) -> Option<usize> {
    let mut quote = None;
    text.char_indices().find_map(|(i, ch)| {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == c => return Some(i),
            None => {}
        }
        None
    })
}

/// Where `a` or `b` first appears in `text` outside a quoted string, and
/// which.
fn find_unquoted_either(text: &str, a: char, b: char) -> Option<(usize, char)> {
    let mut quote = None;
    text.char_indices().find_map(|(i, ch)| {
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => {}
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch == a || ch == b => return Some((i, ch)),
            None => {}
        }
        None
    })
}

fn is_ident(s: &str) -> bool {
    !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// An `@media` query: conditions such as `(max-width: 80)`, joined by
/// `and`.
fn parse_media(query: &str) -> Result<Media, String> {
    let usage = "`@media` takes conditions such as `(max-width: 80)`, joined by `and`";
    let mut media = Media::default();
    let mut rest = query;
    loop {
        let Some(inner) = rest.strip_prefix('(') else {
            return Err(usage.into());
        };
        let Some(close) = inner.find(')') else {
            return Err(format!("`{query}`: a condition with no `)`"));
        };
        let condition = &inner[..close];
        let Some((feature, value)) = condition.split_once(':') else {
            return Err(format!(
                "`({condition})`: a condition is `(feature: cells)`, such as `(max-width: 80)`"
            ));
        };
        let value = value.trim();
        let cells: u16 = value
            .parse()
            .map_err(|_| format!("`{value}` is not a number of cells"))?;
        let slot = match feature.trim() {
            "min-width" => &mut media.min_width,
            "max-width" => &mut media.max_width,
            "min-height" => &mut media.min_height,
            "max-height" => &mut media.max_height,
            other => {
                return Err(format!(
                    "unknown media feature `{other}`: min-width, max-width, min-height or max-height"
                ));
            }
        };
        *slot = Some(cells);
        rest = inner[close + 1..].trim_start();
        if rest.is_empty() {
            return Ok(media);
        }
        match rest.strip_prefix("and") {
            Some(after) if after.starts_with(char::is_whitespace) || after.starts_with('(') => {
                rest = after.trim_start();
            }
            _ => return Err(usage.into()),
        }
    }
}

fn parse_selector(text: &str) -> Result<Selector, String> {
    if text.is_empty() {
        return Err("an empty selector".into());
    }
    let mut parts = Vec::new();
    let mut joins = Vec::new();
    let mut join = None;
    for word in text.replace('>', " > ").split_whitespace() {
        if word == ">" {
            if parts.is_empty() || join.is_some() {
                return Err(format!("`{text}`: a `>` needs a selector on each side"));
            }
            join = Some(Combinator::Child);
            continue;
        }
        if let Some(c) = word.chars().find(|c| matches!(c, '+' | '~')) {
            return Err(format!(
                "`{word}`: `{c}` (a sibling combinator) is not supported; descendants (spaces) and children (`>`) are"
            ));
        }
        if !parts.is_empty() {
            joins.push(join.take().unwrap_or(Combinator::Descendant));
        }
        parts.push(parse_compound(word)?);
    }
    if join.is_some() {
        return Err(format!("`{text}`: a `>` needs a selector on each side"));
    }
    // An ancestor that is only `:dark` or `:light` is the app's theme.
    let mut theme = Vec::new();
    let mut i = 0;
    while i + 1 < parts.len() {
        let part: &Compound = &parts[i];
        let only_theme = part.kind.is_none()
            && part.name.is_none()
            && part.classes.is_empty()
            && !part.states.is_empty()
            && part
                .states
                .iter()
                .all(|state| matches!(state, State::Dark | State::Light));
        if only_theme {
            theme.extend(parts.remove(i).states);
            joins.remove(i);
        } else {
            i += 1;
        }
    }
    Ok(Selector {
        parts,
        joins,
        theme,
    })
}

fn parse_compound(word: &str) -> Result<Compound, String> {
    let mut compound = Compound::default();
    // Split before each `#`, `.` and `:`, keeping the mark.
    let mut pieces = Vec::new();
    let mut start = 0;
    for (i, c) in word.char_indices() {
        if i > 0 && matches!(c, '#' | '.' | ':') && !word[..i].ends_with(':') {
            pieces.push(&word[start..i]);
            start = i;
        }
    }
    pieces.push(&word[start..]);
    for piece in pieces {
        if let Some(name) = piece.strip_prefix('#') {
            if !is_ident(name) {
                return Err(format!("`{piece}` is not a name"));
            }
            compound.name = Some(name.to_string());
        } else if let Some(class) = piece.strip_prefix('.') {
            if !is_ident(class) {
                return Err(format!("`{piece}` is not a class"));
            }
            compound.classes.push(class.to_string());
        } else if let Some(state) = piece.strip_prefix(':') {
            compound.states.push(match state {
                "focus" => State::Focus,
                "focus-within" => State::FocusWithin,
                "hover" => State::Hover,
                "selected" => State::Selected,
                "disabled" => State::Disabled,
                "error" | "invalid" => State::Error,
                "blur" => State::Blur,
                "enabled" => State::Enabled,
                "can-focus" => State::CanFocus,
                "first-child" => State::FirstChild,
                "last-child" => State::LastChild,
                "first-of-type" => State::FirstOfType,
                "last-of-type" => State::LastOfType,
                "odd" => State::Odd,
                "even" => State::Even,
                "empty" => State::Empty,
                "dark" => State::Dark,
                "light" => State::Light,
                "ansi" => State::Ansi,
                "nocolor" => State::NoColor,
                "inline" => State::Inline,
                _ => return Err(format!("unknown state `:{state}`")),
            });
        } else if piece == "*" {
        } else if is_ident(piece) {
            compound.kind = Some(piece.to_string());
        } else {
            return Err(format!("`{piece}` is not a selector"));
        }
    }
    Ok(compound)
}

fn paint(value: &str) -> Result<Paint, String> {
    if let Some(name) = value.strip_prefix('$') {
        return if is_ident(name) {
            Ok(Paint::Var(name.to_string()))
        } else {
            Err(format!("`{value}` is not a theme variable"))
        };
    }
    Color::parse(value)
        .map(Paint::Color)
        .map_err(|_| format!("`{value}` is not a colour"))
}

fn size(value: &str) -> Result<Size, String> {
    let bad = || format!("`{value}` is not a size (3, 50%, 1/3, 2fr or auto)");
    if value == "auto" {
        Ok(Size::Auto)
    } else if let Some((a, b)) = value.split_once('/') {
        match (a.trim().parse(), b.trim().parse()) {
            (Ok(a), Ok(b)) => Ok(Size::Ratio(a, b)),
            _ => Err(bad()),
        }
    } else if let Some(n) = value.strip_suffix('%') {
        n.parse().map(Size::Percent).map_err(|_| bad())
    } else if let Some(n) = value.strip_suffix("fr") {
        n.parse().map(Size::Flex).map_err(|_| bad())
    } else {
        value.parse().map(Size::Fixed).map_err(|_| bad())
    }
}

fn cells(value: &str) -> Result<u16, String> {
    value
        .parse()
        .map_err(|_| format!("`{value}` is not a number of cells"))
}

fn declare(decls: &mut Decls, property: &str, value: &str) -> Result<(), String> {
    match property {
        "color" => decls.color = Some(paint(value)?),
        "background" => decls.background = Some(paint(value)?),
        "text-style" => {
            let words: Vec<&str> = value.split_whitespace().collect();
            for word in &words {
                if !matches!(
                    *word,
                    "bold"
                        | "dim"
                        | "italic"
                        | "underline"
                        | "reverse"
                        | "strike"
                        | "blink"
                        | "none"
                ) {
                    return Err(format!("`{word}` is not a text style"));
                }
            }
            // `none` turns every attribute off, so it clears what the
            // node would otherwise take from around it.
            let words: Vec<&str> = words.into_iter().filter(|w| *w != "none").collect();
            decls.text_style = Some(if words.is_empty() {
                Style::parse(
                    "not bold not dim not italic not underline not reverse not strike not blink",
                )
                .map_err(|e| e.to_string())?
            } else {
                Style::parse(&words.join(" ")).map_err(|e| e.to_string())?
            });
        }
        "border" => decls.border = Some(line(value, "a border")?),
        "outline" => decls.outline = Some(line(value, "an outline")?),
        "keyline" => {
            let mut words = value.split_whitespace();
            let kind = match words.next() {
                Some("none") => None,
                Some("thin") => Some(Border::Plain),
                Some("heavy") => Some(Border::Thick),
                Some("double") => Some(Border::Double),
                _ => {
                    return Err(format!(
                        "`{value}`: a keyline is none, thin, heavy or double, then a colour"
                    ));
                }
            };
            let color = words.next().map(paint).transpose()?;
            if let Some(extra) = words.next() {
                return Err(format!("`{extra}`: a keyline takes a kind and one colour"));
            }
            decls.keyline = Some(kind.map(|kind| (kind, color)));
        }
        "border-title" | "border-subtitle" => {
            let title = value.trim_matches(|c| c == '"' || c == '\'').to_string();
            if property == "border-title" {
                decls.border_title = Some(title);
            } else {
                decls.subtitle = Some(title);
            }
        }
        "border-title-align" | "border-subtitle-align" => {
            let align = match value {
                "left" | "start" => Align::Start,
                "center" => Align::Center,
                "right" | "end" => Align::End,
                _ => return Err(format!("`{value}`: {property} is left, center or right")),
            };
            if property == "border-title-align" {
                decls.title_align = Some(align);
            } else {
                decls.subtitle_align = Some(align);
            }
        }
        "border-sides" => {
            let mut sides = Sides::NONE;
            for word in value.split_whitespace() {
                sides |= match word {
                    "top" => Sides::TOP,
                    "right" => Sides::RIGHT,
                    "bottom" => Sides::BOTTOM,
                    "left" => Sides::LEFT,
                    "all" => Sides::ALL,
                    "none" => Sides::NONE,
                    _ => {
                        return Err(format!(
                            "`{word}`: border-sides names top, right, bottom and left (or all, or none)"
                        ));
                    }
                };
            }
            decls.sides = Some(sides);
        }
        "border-collapse" => {
            decls.collapse = Some(match value {
                "collapse" => true,
                "separate" => false,
                _ => {
                    return Err(format!(
                        "`{value}`: border-collapse is collapse or separate"
                    ));
                }
            })
        }
        "text-align" => {
            decls.text_align = Some(match value {
                "left" | "start" => TextAlign::Left,
                "center" => TextAlign::Center,
                "right" | "end" => TextAlign::Right,
                "justify" => TextAlign::Justify,
                _ => {
                    return Err(format!(
                        "`{value}`: text-align is left, center, right or justify"
                    ));
                }
            })
        }
        "text-wrap" => {
            decls.text_wrap = Some(match value {
                "wrap" => true,
                "nowrap" => false,
                _ => return Err(format!("`{value}`: text-wrap is wrap or nowrap")),
            })
        }
        "text-overflow" => {
            decls.text_overflow = Some(match value {
                "clip" => Overflow::Crop,
                "ellipsis" => Overflow::Ellipsis,
                "fold" => Overflow::Fold,
                _ => {
                    return Err(format!(
                        "`{value}`: text-overflow is clip, ellipsis or fold"
                    ));
                }
            })
        }
        "size" => decls.size = Some(size(value)?),
        "min-size" => decls.min = Some(cells(value)?),
        "max-size" => decls.max = Some(cells(value)?),
        "padding" => {
            let n = value
                .split_whitespace()
                .map(cells)
                .collect::<Result<Vec<_>, _>>()?;
            decls.padding = Some(match n[..] {
                [all] => [all; 4],
                [v, h] => [v, h, v, h],
                [t, h, b] => [t, h, b, h],
                [t, r, b, l] => [t, r, b, l],
                _ => return Err(format!("`{value}`: padding takes one to four numbers")),
            });
        }
        "margin" => {
            let n = value
                .split_whitespace()
                .map(cells)
                .collect::<Result<Vec<_>, _>>()?;
            decls.margin = Some(match n[..] {
                [all] => [all; 4],
                [v, h] => [v, h, v, h],
                [t, h, b] => [t, h, b, h],
                [t, r, b, l] => [t, r, b, l],
                _ => return Err(format!("`{value}`: margin takes one to four numbers")),
            });
        }
        "visibility" => {
            decls.visible = Some(match value {
                "visible" => true,
                "hidden" => false,
                _ => return Err(format!("`{value}`: visibility is visible or hidden")),
            })
        }
        "scrollbar-color" => decls.scrollbar_color = Some(paint(value)?),
        "scrollbar-background" => decls.scrollbar_background = Some(paint(value)?),
        "scrollbar-color-hover" => decls.scrollbar_color_hover = Some(paint(value)?),
        "scrollbar-size" => {
            let n = value
                .split_whitespace()
                .map(cells)
                .collect::<Result<Vec<_>, _>>()?;
            let [across, down] = n[..] else {
                return Err(format!(
                    "`{value}`: scrollbar-size takes two numbers, across then down"
                ));
            };
            decls.scrollbar_across = Some(across);
            decls.scrollbar_down = Some(down);
        }
        "scrollbar-size-horizontal" => decls.scrollbar_across = Some(cells(value)?),
        "scrollbar-size-vertical" => decls.scrollbar_down = Some(cells(value)?),
        "offset" => {
            let n = value
                .split_whitespace()
                .map(offset)
                .collect::<Result<Vec<_>, _>>()?;
            let [x, y] = n[..] else {
                return Err(format!(
                    "`{value}`: offset takes two numbers, across then down"
                ));
            };
            decls.offset_x = Some(x);
            decls.offset_y = Some(y);
        }
        "offset-x" => decls.offset_x = Some(offset(value)?),
        "offset-y" => decls.offset_y = Some(offset(value)?),
        "opacity" => decls.opacity = Some(fraction(value)?),
        "text-opacity" => decls.text_opacity = Some(fraction(value)?),
        "tint" => {
            let (color, alpha) = color_and_alpha(value, "a tint")?;
            decls.tint = Some((color, alpha));
        }
        "hatch" => {
            if value == "none" {
                decls.hatch = Some(None);
                return Ok(());
            }
            let (pattern, rest) = match value.chars().next() {
                Some(q @ ('"' | '\'')) => {
                    let inner = &value[1..];
                    let end = inner
                        .find(q)
                        .ok_or_else(|| format!("`{value}`: a quoted hatch never ends"))?;
                    let mut chars = inner[..end].chars();
                    let (Some(c), None) = (chars.next(), chars.next()) else {
                        return Err(format!("`{value}`: a quoted hatch is one character"));
                    };
                    (c, &inner[end + 1..])
                }
                _ => {
                    let (word, rest) = value.split_once(char::is_whitespace).unwrap_or((value, ""));
                    let c = match word {
                        "left" => '╲',
                        "right" => '╱',
                        "cross" => '╳',
                        "horizontal" => '─',
                        "vertical" => '│',
                        _ => {
                            return Err(format!(
                                "`{value}`: a hatch is none, left, right, cross, horizontal, \
                                 vertical or a quoted character, then a colour"
                            ));
                        }
                    };
                    (c, rest)
                }
            };
            let (color, alpha) = color_and_alpha(rest.trim(), "a hatch")?;
            decls.hatch = Some(Some((pattern, color, alpha)));
        }
        "gap" => decls.gap = Some(cells(value)?),
        "grid-columns" | "grid-rows" => {
            let sizes = value
                .split_whitespace()
                .map(size)
                .collect::<Result<Vec<_>, _>>()?;
            if sizes.is_empty() {
                return Err(format!("`{property}` needs at least one size"));
            }
            if property == "grid-columns" {
                decls.grid_columns = Some(sizes);
            } else {
                decls.grid_rows = Some(sizes);
            }
        }
        "display" => {
            decls.hidden = Some(match value {
                "none" => true,
                "block" | "flex" => false,
                _ => return Err(format!("`{value}`: display is none or block")),
            })
        }
        "dock" => {
            decls.dock = Some(match value {
                "top" => Dock::Top,
                "bottom" => Dock::Bottom,
                "left" => Dock::Left,
                "right" => Dock::Right,
                _ => return Err(format!("`{value}`: dock is top, bottom, left or right")),
            })
        }
        "align-items" => decls.align_items = Some(align(value, false)?.expect("not auto")),
        "align-self" => decls.align_self = Some(align(value, true)?),
        "justify-content" => {
            decls.justify = Some(match value {
                "start" | "flex-start" | "normal" => Justify::Start,
                "center" => Justify::Center,
                "end" | "flex-end" => Justify::End,
                "space-between" => Justify::SpaceBetween,
                "space-around" => Justify::SpaceAround,
                "space-evenly" => Justify::SpaceEvenly,
                _ => {
                    return Err(format!(
                        "`{value}`: justify-content is flex-start, center, flex-end, \
                         space-between, space-around or space-evenly"
                    ));
                }
            })
        }
        "flex-wrap" => {
            decls.wrap = Some(match value {
                "nowrap" => false,
                "wrap" => true,
                _ => return Err(format!("`{value}`: flex-wrap is nowrap or wrap")),
            })
        }
        "align-content" => {
            decls.align_content = Some(match value {
                "start" | "flex-start" => AlignContent::Start,
                "center" => AlignContent::Center,
                "end" | "flex-end" => AlignContent::End,
                "space-between" => AlignContent::SpaceBetween,
                "space-around" => AlignContent::SpaceAround,
                "space-evenly" => AlignContent::SpaceEvenly,
                "stretch" | "normal" => AlignContent::Stretch,
                _ => {
                    return Err(format!(
                        "`{value}`: align-content is flex-start, center, flex-end, \
                         space-between, space-around, space-evenly or stretch"
                    ));
                }
            })
        }
        _ => return Err(format!("unknown property `{property}`")),
    }
    Ok(())
}

/// A `border` or `outline` value: `none`, or a kind and a colour.
fn line(value: &str, what: &str) -> Result<Option<(Border, Option<Paint>)>, String> {
    let mut words = value.split_whitespace();
    let kind = match words.next() {
        Some("none") => return Ok(None),
        Some(word) if Border::parse(word).is_some() => Border::parse(word).expect("checked"),
        _ => {
            return Err(format!(
                "`{value}`: {what} is none, round, square, heavy, double, ascii, a dashed \
                 kind (dashed, light-triple-dashed, ...) or quadrant-inside or \
                 quadrant-outside, then a colour"
            ));
        }
    };
    let color = words.next().map(paint).transpose()?;
    if let Some(extra) = words.next() {
        return Err(format!("`{extra}`: {what} takes a box and one colour"));
    }
    Ok(Some((kind, color)))
}

/// A number of cells, which may be less than 0.
fn offset(value: &str) -> Result<i16, String> {
    value
        .parse()
        .map_err(|_| format!("`{value}` is not a number of cells"))
}

/// `50%` or `0.5`: from 0 to 1.
fn fraction(value: &str) -> Result<f64, String> {
    let bad = || format!("`{value}` is not a percentage (50%) or a number from 0 to 1");
    let n: f64 = match value.strip_suffix('%') {
        Some(n) => n.trim().parse::<f64>().map_err(|_| bad())? / 100.0,
        None => value.parse().map_err(|_| bad())?,
    };
    if n.is_finite() && (0.0..=1.0).contains(&n) {
        Ok(n)
    } else {
        Err(bad())
    }
}

/// A colour and how much of it (`red 20%`), all of it when that is not
/// said.
fn color_and_alpha(value: &str, what: &str) -> Result<(Paint, f64), String> {
    let mut words = value.split_whitespace();
    let Some(color) = words.next() else {
        return Err(format!("{what} takes a colour"));
    };
    let alpha = words.next().map(fraction).transpose()?.unwrap_or(1.0);
    if let Some(extra) = words.next() {
        return Err(format!("`{extra}`: {what} takes a colour and a percentage"));
    }
    Ok((paint(color)?, alpha))
}

/// An `align-items` or `align-self` value; `auto` (`align-self` only) is
/// `None`: the parent's `align-items`.
fn align(value: &str, auto: bool) -> Result<Option<Align>, String> {
    Ok(Some(match value {
        "auto" if auto => return Ok(None),
        "start" | "flex-start" | "self-start" => Align::Start,
        "center" => Align::Center,
        "end" | "flex-end" | "self-end" => Align::End,
        "stretch" | "normal" => Align::Stretch,
        _ => {
            return Err(format!(
                "`{value}`: {} is flex-start, center, flex-end or stretch{}",
                if auto { "align-self" } else { "align-items" },
                if auto { " (or auto)" } else { "" }
            ));
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reactive::next_node;

    fn element(kind: &'static str, name: Option<&str>, classes: &[&str]) -> Element {
        Element {
            id: next_node(),
            kind,
            name: name.map(str::to_string),
            classes: classes.iter().map(|c| c.to_string()).collect(),
            fixed: classes.len(),
            maybe: Vec::new(),
            selected: false,
            disabled: false,
            error: false,
            focusable: false,
            index: 0,
            siblings: 1,
            kind_index: 0,
            kind_siblings: 1,
            children: 0,
        }
    }

    const WIDE: (u16, u16) = (120, 40);

    fn no_vars(_: &str) -> Option<Style> {
        None
    }

    #[test]
    fn specificity_then_order_decide() {
        let sheet = Stylesheet::parse(
            "#a { color: red; } .b { color: green; } label { color: blue; } label { color: yellow; }",
        )
        .unwrap();
        let states = States {
            focus: &[],
            hover: &[],
            dark: true,
            ansi: false,
            nocolor: false,
            inline: false,
        };
        let style = |chain: &[Element]| sheet.style(chain, &states, &no_vars, WIDE).unwrap();
        let red = Style::parse("red").unwrap();
        assert_eq!(style(&[element("label", Some("a"), &["b"])]), red);
        let green = Style::parse("green").unwrap();
        assert_eq!(style(&[element("label", None, &["b"])]), green);
        let yellow = Style::parse("yellow").unwrap();
        assert_eq!(style(&[element("label", None, &[])]), yellow);
    }

    #[test]
    fn descendants_states_and_fixed_classes() {
        let sheet = Stylesheet::parse(
            "panel label { size: 3; } panel:focus-within label { color: red; } .x { size: 4; }",
        )
        .unwrap();
        let panel = element("panel", None, &[]);
        let mut label = element("label", None, &["x"]);
        let chain = [panel, element("column", None, &[])];
        let mut full: Vec<Element> = chain.into_iter().collect();
        // A class that holds now, not a fixed one: no layout from it.
        label.fixed = 0;
        full.push(label);
        let layout = sheet.layout(&full, &no_vars, WIDE);
        assert_eq!(layout.size, Some(Size::Fixed(3)));
        let focus = [full[0].id, full[2].id];
        let states = States {
            focus: &focus,
            hover: &[],
            dark: true,
            ansi: false,
            nocolor: false,
            inline: false,
        };
        assert!(sheet.style(&full, &states, &no_vars, WIDE).is_some());
        let states = States {
            focus: &[],
            hover: &[],
            dark: true,
            ansi: false,
            nocolor: false,
            inline: false,
        };
        assert!(sheet.style(&full, &states, &no_vars, WIDE).is_none());
    }

    #[test]
    fn flexbox_properties_take_css_names_and_values() {
        let sheet = Stylesheet::parse(
            "row { align-items: center; justify-content: space-between; flex-wrap: wrap; align-content: flex-end; } \
             .pin { align-self: flex-end; } .free { align-self: auto; }",
        )
        .unwrap();
        let row = sheet.layout(&[element("row", None, &[])], &|_| None, WIDE);
        assert_eq!(row.align_items, Some(Align::Center));
        assert_eq!(row.justify, Some(Justify::SpaceBetween));
        assert_eq!(row.wrap, Some(true));
        assert_eq!(row.align_content, Some(AlignContent::End));
        let pin = sheet.layout(&[element("text", None, &["pin"])], &|_| None, WIDE);
        assert_eq!(pin.align_self, Some(Align::End));
        let free = sheet.layout(&[element("text", None, &["free"])], &|_| None, WIDE);
        assert_eq!(free.align_self, None, "auto: the parent decides");
        // A later `auto` undoes an earlier rule's alignment.
        let both = sheet.layout(&[element("text", None, &["pin", "free"])], &|_| None, WIDE);
        assert_eq!(both.align_self, None, "auto after flex-end");
        for (css, message) in [
            (
                "row { align-items: baseline; }",
                "align-items is flex-start",
            ),
            (
                "row { flex-wrap: wrap-reverse; }",
                "flex-wrap is nowrap or wrap",
            ),
            (
                "row { justify-content: left; }",
                "justify-content is flex-start",
            ),
        ] {
            let error = Stylesheet::parse(css).unwrap_err().to_string();
            assert!(error.contains(message), "{css}: {error}");
        }
    }

    #[test]
    fn borders_titles_text_and_ratios_take_css_names() {
        let sheet = Stylesheet::parse(
            "panel { border: thick red; border-title: Files; border-title-align: center; \
             border-subtitle: \"q quits\"; border-subtitle-align: right; border-sides: top bottom; } \
             row { border-collapse: collapse; size: 1/3; } \
             label { text-align: justify; text-wrap: nowrap; text-overflow: ellipsis; } \
             .dashed { border: light-triple-dashed; } .plain { border: plain; } \
             grid { grid-columns: 1/3 2/3; }",
        )
        .unwrap();
        let panel = sheet.layout(&[element("panel", None, &[])], &no_vars, WIDE);
        assert_eq!(panel.border.as_ref().map(|b| b.0), Some(Border::Thick));
        assert_eq!(panel.title_align, Some(Align::Center));
        assert_eq!(panel.subtitle.as_deref(), Some("q quits"));
        assert_eq!(panel.subtitle_align, Some(Align::End));
        assert_eq!(panel.sides, Some(Sides::TOP | Sides::BOTTOM));
        // Top and bottom each hold a line and a title; no sides.
        assert_eq!(panel.insets(), [1, 0, 1, 0]);
        let row = sheet.layout(&[element("row", None, &[])], &no_vars, WIDE);
        assert_eq!(
            (row.collapse, row.size),
            (Some(true), Some(Size::Ratio(1, 3)))
        );
        let label = sheet.layout(&[element("label", None, &[])], &no_vars, WIDE);
        assert_eq!(label.text_align, Some(TextAlign::Justify));
        assert_eq!(label.text_wrap, Some(false));
        assert_eq!(label.text_overflow, Some(Overflow::Ellipsis));
        let dashed = sheet.layout(&[element("text", None, &["dashed"])], &no_vars, WIDE);
        assert_eq!(dashed.border.map(|b| b.0), Some(Border::LightTripleDashed));
        let plain = sheet.layout(&[element("text", None, &["plain"])], &no_vars, WIDE);
        assert_eq!(plain.border.map(|b| b.0), Some(Border::Plain));
        let grid = sheet.layout(&[element("grid", None, &[])], &no_vars, WIDE);
        assert_eq!(
            grid.grid_columns,
            Some(vec![Size::Ratio(1, 3), Size::Ratio(2, 3)])
        );
        for (css, message) in [
            ("panel { border-sides: up; }", "border-sides names top"),
            ("label { text-align: middle; }", "text-align is left"),
            (
                "label { text-wrap: balance; }",
                "text-wrap is wrap or nowrap",
            ),
            ("label { text-overflow: cut; }", "text-overflow is clip"),
            (
                "row { border-collapse: yes; }",
                "border-collapse is collapse",
            ),
            (
                "panel { border-title-align: top; }",
                "is left, center or right",
            ),
            ("panel { border: wavy; }", "a border is none, round"),
            ("row { size: 1/x; }", "is not a size"),
        ] {
            let error = Stylesheet::parse(css).unwrap_err().to_string();
            assert!(error.contains(message), "{css}: {error}");
        }
    }

    #[test]
    fn values_parse_and_errors_say_where() {
        let sheet = Stylesheet::parse(
            "/* top */ grid { grid-columns: 1fr 20 50%; gap: 1; padding: 1 2; border: heavy $accent; dock: top; display: none; }",
        )
        .unwrap();
        let accent = |name: &str| (name == "accent").then(|| Style::parse("bold magenta").unwrap());
        let layout = sheet.layout(&[element("grid", None, &[])], &accent, WIDE);
        assert_eq!(
            layout.grid_columns,
            Some(vec![Size::Flex(1), Size::Fixed(20), Size::Percent(50)])
        );
        assert_eq!(layout.padding, [1, 2, 1, 2]);
        assert_eq!(layout.insets(), [2, 3, 2, 3]);
        assert_eq!(
            layout.border,
            Some((Border::Thick, Style::parse("bold magenta").unwrap()))
        );
        assert!(layout.hidden);
        assert_eq!(layout.dock, Some(Dock::Top));
        for (css, message) in [
            (
                "label { size: big; }",
                "`big` is not a size (3, 50%, 1/3, 2fr or auto)",
            ),
            (
                "label + text { color: red; }",
                "`+`: `+` (a sibling combinator) is not supported; descendants (spaces) and children (`>`) are",
            ),
            ("label { color: nope; }", "`nope` is not a colour"),
            ("label { color: red; ", "a rule with no `}`"),
            ("/* open", "a comment that never ends"),
        ] {
            let error = Stylesheet::parse(css).unwrap_err();
            assert_eq!(error.message, message, "{css}");
        }
        let error =
            Stylesheet::parse("a { color: red; }\n\nb {\n  text-style: shiny;\n}").unwrap_err();
        assert_eq!((error.line, error.column), (4, 3));
    }
    fn plain_states() -> States<'static> {
        States {
            focus: &[],
            hover: &[],
            dark: true,
            ansi: false,
            nocolor: false,
            inline: false,
        }
    }

    #[test]
    fn child_combinators_and_the_universal_selector() {
        let sheet = Stylesheet::parse(
            "#side > list { color: red; } #side list { size: 4; } .b { color: green; } \
             #a > .b { color: blue; } row>*{ size: 2; }",
        )
        .unwrap();
        let side = || element("column", Some("side"), &[]);
        let list = || element("list", None, &[]);
        let direct = [side(), list()];
        let deep = [side(), element("panel", None, &[]), list()];
        let red = Style::parse("red").unwrap();
        let states = plain_states();
        assert_eq!(sheet.style(&direct, &states, &no_vars, WIDE), Some(red));
        assert_eq!(sheet.style(&deep, &states, &no_vars, WIDE), None);
        // The descendant rule holds either way.
        assert_eq!(
            sheet.layout(&deep, &no_vars, WIDE).size,
            Some(Size::Fixed(4))
        );
        // Specificity: `#a > .b` beats `.b`, wherever it is written.
        let b = [
            element("column", Some("a"), &[]),
            element("text", None, &["b"]),
        ];
        let blue = Style::parse("blue").unwrap();
        assert_eq!(sheet.style(&b, &states, &no_vars, WIDE), Some(blue));
        let alone = [element("column", None, &[]), element("text", None, &["b"])];
        let green = Style::parse("green").unwrap();
        assert_eq!(sheet.style(&alone, &states, &no_vars, WIDE), Some(green));
        // `*` is any node; with no spaces round `>`.
        let any = [element("row", None, &[]), element("label", None, &[])];
        assert_eq!(
            sheet.layout(&any, &no_vars, WIDE).size,
            Some(Size::Fixed(2))
        );
        // A child combinator after a descendant one backtracks: `a b > c`
        // with an `a`, two `b`s and the `c` under the inner one.
        let sheet = Stylesheet::parse("x y > z { size: 9; }").unwrap();
        let chain = [
            element("x", None, &[]),
            element("y", None, &[]),
            element("w", None, &[]),
            element("y", None, &[]),
            element("z", None, &[]),
        ];
        assert_eq!(
            sheet.layout(&chain, &no_vars, WIDE).size,
            Some(Size::Fixed(9))
        );
        for (css, message) in [
            ("> a { color: red; }", "a `>` needs a selector on each side"),
            ("a > { color: red; }", "a `>` needs a selector on each side"),
            (
                "a > > b { color: red; }",
                "a `>` needs a selector on each side",
            ),
            ("a ~ b { color: red; }", "a sibling combinator"),
        ] {
            let error = Stylesheet::parse(css).unwrap_err().to_string();
            assert!(error.contains(message), "{css}: {error}");
        }
    }

    #[test]
    fn nested_rules_resolve_as_their_flattened_form() {
        let nested = Stylesheet::parse(
            ".card {\n    padding: 0 1;\n    &:hover { background: blue; }\n    & .title { text-style: bold; }\n    > .foot { size: 1; }\n    .deep { .deeper { size: 7; } }\n}\n",
        )
        .unwrap();
        let flat = Stylesheet::parse(
            ".card { padding: 0 1; } .card:hover { background: blue; } .card .title { text-style: bold; } \
             .card > .foot { size: 1; } .card .deep .deeper { size: 7; }",
        )
        .unwrap();
        let card = || element("column", None, &["card"]);
        let states = plain_states();
        for chain in [
            vec![card()],
            vec![card(), element("label", None, &["title"])],
            vec![card(), element("label", None, &["foot"])],
            vec![
                card(),
                element("row", None, &[]),
                element("label", None, &["foot"]),
            ],
            vec![
                card(),
                element("row", None, &["deep"]),
                element("label", None, &["deeper"]),
            ],
        ] {
            assert_eq!(
                nested.layout(&chain, &no_vars, WIDE),
                flat.layout(&chain, &no_vars, WIDE)
            );
            assert_eq!(
                nested.style(&chain, &states, &no_vars, WIDE),
                flat.style(&chain, &states, &no_vars, WIDE)
            );
        }
        let deeper = [
            card(),
            element("row", None, &["deep"]),
            element("label", None, &["deeper"]),
        ];
        assert_eq!(
            nested.layout(&deeper, &no_vars, WIDE).size,
            Some(Size::Fixed(7))
        );
        let hover_card = card();
        let hovered = [hover_card.id];
        let states = States {
            focus: &[],
            hover: &hovered,
            dark: true,
            ansi: false,
            nocolor: false,
            inline: false,
        };
        let style = nested
            .style(&[hover_card], &states, &no_vars, WIDE)
            .unwrap();
        assert_eq!(style, Style::parse("on blue").unwrap());
        // A nested rule's unknown state says where it is, and the rest
        // applies.
        let sheet =
            Stylesheet::parse(".a {\n  color: red;\n  &:active { color: blue; }\n}").unwrap();
        let warning = &sheet.warnings()[0];
        assert_eq!((warning.line, warning.column), (3, 3), "{warning}");
        assert_eq!(
            warning.message,
            "unknown state `:active`: `.a:active` is skipped"
        );
        assert_eq!(sheet.rules.len(), 1);
        let error = Stylesheet::parse(".a { &:hover { color: red; }").unwrap_err();
        assert_eq!(error.message, "a rule with no `}`");
    }

    #[test]
    fn declared_variables_stand_for_their_values() {
        let sheet = Stylesheet::parse(
            "$panel-bg: #101830;\n$gap: 2;\n$edge: round $panel-bg;\n\
             .card { background: $panel-bg; padding: $gap 1; border: $edge; color: $accent; }",
        )
        .unwrap();
        let card = [element("column", None, &["card"])];
        let accent = |name: &str| (name == "accent").then(|| Style::parse("magenta").unwrap());
        let style = sheet.style(&card, &plain_states(), &accent, WIDE).unwrap();
        assert_eq!(style, Style::parse("magenta on #101830").unwrap());
        let layout = sheet.layout(&card, &accent, WIDE);
        assert_eq!(layout.padding, [2, 1, 2, 1]);
        assert_eq!(
            layout.border,
            Some((Border::Rounded, Style::parse("#101830").unwrap()))
        );
        for (css, message) in [
            ("$: red;", "`$` is not a variable name"),
            ("$x red;", "`$x red` is not `$name: value;`"),
            ("$x: ;", "`$x` has no value"),
            (".a { $x: red; }", "variables are declared at the top level"),
        ] {
            let error = Stylesheet::parse(css).unwrap_err();
            assert_eq!(error.message, message, "{css}");
        }
    }

    #[test]
    fn structural_focus_and_theme_states() {
        let sheet = Stylesheet::parse(
            "row > *:odd { color: red; } row > *:even { color: blue; } \
             :first-child { text-style: bold; } :last-child { text-style: italic; } \
             column:empty { background: grey11; } :dark #logo { color: white; } \
             :light #logo { color: black; } input:blur { background: grey15; } \
             input:can-focus:enabled { text-style: underline; }",
        )
        .unwrap();
        let at = |index: usize, siblings: usize| {
            let mut e = element("label", None, &[]);
            (e.index, e.siblings) = (index, siblings);
            e
        };
        let states = plain_states();
        let style = |chain: &[Element], states: &States| sheet.style(chain, states, &no_vars, WIDE);
        let row = || element("row", None, &[]);
        // The first of three: odd, and the first.
        assert_eq!(
            style(&[row(), at(0, 3)], &states),
            Some(Style::parse("bold red").unwrap())
        );
        assert_eq!(
            style(&[row(), at(1, 3)], &states),
            Some(Style::parse("blue").unwrap())
        );
        assert_eq!(
            style(&[row(), at(2, 3)], &states),
            Some(Style::parse("italic red").unwrap())
        );
        let mut empty = element("column", None, &[]);
        empty.index = 1;
        empty.siblings = 3;
        assert_eq!(
            style(&[empty], &states),
            Some(Style::parse("on grey11").unwrap())
        );
        let mut full = element("column", None, &[]);
        (full.index, full.siblings, full.children) = (1, 3, 2);
        assert_eq!(style(&[full], &states), None);
        // The theme decides `:dark` and `:light`.
        let logo = || {
            [
                element("column", None, &[]),
                element("label", Some("logo"), &[]),
            ]
        };
        let light = States {
            focus: &[],
            hover: &[],
            dark: false,
            ansi: false,
            nocolor: false,
            inline: false,
        };
        assert_eq!(
            style(&logo(), &states).unwrap().color(),
            Style::parse("white").unwrap().color()
        );
        assert_eq!(
            style(&logo(), &light).unwrap().color(),
            Style::parse("black").unwrap().color()
        );
        // `:blur` until focused; `:can-focus` and `:enabled`.
        let mut input = element("input", None, &[]);
        input.focusable = true;
        input.siblings = 3;
        input.index = 1;
        let id = [input.id];
        let focused = States {
            focus: &id,
            hover: &[],
            dark: true,
            ansi: false,
            nocolor: false,
            inline: false,
        };
        assert_eq!(
            style(std::slice::from_ref(&input), &states),
            Some(Style::parse("underline on grey15").unwrap())
        );
        assert_eq!(
            style(std::slice::from_ref(&input), &focused),
            Some(Style::parse("underline").unwrap())
        );
        input.disabled = true;
        assert_eq!(style(std::slice::from_ref(&input), &focused), None);
        // Structural states, like the others, do not lay out.
        let sheet = Stylesheet::parse(":first-child { size: 3; }").unwrap();
        assert_eq!(sheet.layout(&[at(0, 2)], &no_vars, WIDE).size, None);
    }

    #[test]
    fn margin_visibility_and_scrollbar_properties() {
        let sheet = Stylesheet::parse(
            "#help { visibility: hidden; margin: 1 2; padding: 1; border: round; \
             scrollbar-color: $accent; scrollbar-background: grey15; } \
             #help.shown { visibility: visible; }",
        )
        .unwrap();
        let accent = |name: &str| (name == "accent").then(|| Style::parse("magenta").unwrap());
        let help = sheet.layout(&[element("scroll", Some("help"), &[])], &accent, WIDE);
        assert!(help.invisible && !help.hidden);
        assert_eq!(help.margin, [1, 2, 1, 2]);
        // Margin, border and padding, each side.
        assert_eq!(help.insets(), [3, 4, 3, 4]);
        assert_eq!(
            help.theme_styles,
            [
                ("scrollbar.thumb".to_string(), "magenta".to_string()),
                (
                    "scrollbar".to_string(),
                    "bright_black on grey15".to_string()
                ),
                (
                    "scrollbar.arrow".to_string(),
                    "bright_black on grey15".to_string()
                ),
            ]
        );
        let shown = sheet.layout(
            &[element("scroll", Some("help"), &["shown"])],
            &accent,
            WIDE,
        );
        assert!(!shown.invisible);
        for (css, message) in [
            ("a { visibility: gone; }", "visibility is visible or hidden"),
            (
                "a { margin: 1 2 3 4 5; }",
                "margin takes one to four numbers",
            ),
            ("a { scrollbar-color: nope; }", "`nope` is not a colour"),
        ] {
            let error = Stylesheet::parse(css).unwrap_err().to_string();
            assert!(error.contains(message), "{css}: {error}");
        }
    }

    #[test]
    fn offset_opacity_tint_outline_hatch_keyline_and_scrollbar_size() {
        let sheet = Stylesheet::parse(
            "#a { offset: 2 -1; opacity: 50%; tint: $accent 20%; outline: heavy red; \
             hatch: cross $accent 40%; keyline: double $accent; scrollbar-size: 2 3; \
             scrollbar-color-hover: $accent; } \
             #a.moved { offset-x: -3; scrollbar-size-vertical: 0; opacity: 0.25; } \
             #b { hatch: \"x\" red; keyline: thin; outline: round; } \
             #b.off { hatch: none; keyline: none; outline: none; }",
        )
        .unwrap();
        let accent = |name: &str| (name == "accent").then(|| Style::parse("magenta").unwrap());
        let magenta = Color::parse("magenta").unwrap();
        let a = sheet.layout(&[element("label", Some("a"), &[])], &accent, WIDE);
        assert_eq!(a.offset, (2, -1));
        assert_eq!(a.opacity, Some(0.5));
        assert_eq!(a.tint, Some((magenta.clone(), 0.2)));
        assert_eq!(
            a.outline,
            Some((Border::Thick, Style::parse("red").unwrap()))
        );
        assert_eq!(a.hatch, Some(('╳', magenta.clone(), 0.4)));
        assert_eq!(
            a.keyline,
            Some((Border::Double, Style::parse("magenta").unwrap()))
        );
        assert_eq!(a.scrollbar_size, (Some(2), Some(3)));
        assert!(
            a.theme_styles
                .contains(&("scrollbar.thumb.hover".to_string(), "magenta".to_string()))
        );
        let moved = sheet.layout(&[element("label", Some("a"), &["moved"])], &accent, WIDE);
        assert_eq!(moved.offset, (-3, -1));
        assert_eq!(moved.scrollbar_size, (Some(2), Some(0)));
        assert_eq!(moved.opacity, Some(0.25));
        let b = sheet.layout(&[element("label", Some("b"), &[])], &accent, WIDE);
        assert_eq!(b.hatch, Some(('x', Color::parse("red").unwrap(), 1.0)));
        assert_eq!(b.keyline, Some((Border::Plain, Style::default())));
        assert_eq!(b.outline, Some((Border::Rounded, Style::default())));
        let off = sheet.layout(&[element("label", Some("b"), &["off"])], &accent, WIDE);
        assert_eq!((off.hatch, off.keyline, off.outline), (None, None, None));
        for (css, message) in [
            ("a { offset: 1; }", "offset takes two numbers"),
            ("a { offset-y: down; }", "`down` is not a number of cells"),
            ("a { opacity: 150%; }", "is not a percentage"),
            ("a { opacity: half; }", "is not a percentage"),
            (
                "a { tint: red 20% 3; }",
                "a tint takes a colour and a percentage",
            ),
            ("a { tint: nope; }", "`nope` is not a colour"),
            ("a { outline: wavy; }", "an outline is none, round"),
            ("a { hatch: zigzag red; }", "a hatch is none, left, right"),
            (
                "a { hatch: \"ab\" red; }",
                "a quoted hatch is one character",
            ),
            (
                "a { keyline: round; }",
                "a keyline is none, thin, heavy or double",
            ),
            (
                "a { scrollbar-size: 1; }",
                "scrollbar-size takes two numbers",
            ),
            (
                "a { scrollbar-color-hover: nope; }",
                "`nope` is not a colour",
            ),
        ] {
            let error = Stylesheet::parse(css).unwrap_err().to_string();
            assert!(error.contains(message), "{css}: {error}");
        }
    }

    #[test]
    fn text_opacity_parses_and_a_bad_one_says_where() {
        let sheet =
            Stylesheet::parse("#a { text-opacity: 40%; } #a.half { text-opacity: 0.5; }").unwrap();
        let a = sheet.layout(&[element("label", Some("a"), &[])], &no_vars, WIDE);
        assert_eq!((a.text_opacity, a.opacity), (Some(0.4), None));
        let half = sheet.layout(&[element("label", Some("a"), &["half"])], &no_vars, WIDE);
        assert_eq!(half.text_opacity, Some(0.5));
        let error = Stylesheet::parse("#a {\n  text-opacity: 150%;\n}").unwrap_err();
        assert_eq!((error.line, error.column), (2, 3));
        assert!(error.message.contains("percentage"), "{}", error.message);
    }

    #[test]
    fn media_rules_hold_within_their_bounds() {
        let sheet = Stylesheet::parse(
            "#side { size: 20; } \
             @media (max-width: 80) { #side { display: none; } #main { size: 2fr; } } \
             @media (min-width: 60) and (max-height: 10) { #main { color: red; } }",
        )
        .unwrap();
        assert!(sheet.has_media());
        let side = [element("text", Some("side"), &[])];
        assert!(!sheet.layout(&side, &no_vars, (81, 24)).hidden);
        assert!(sheet.layout(&side, &no_vars, (80, 24)).hidden, "inclusive");
        assert_eq!(
            sheet.layout(&side, &no_vars, (80, 24)).size,
            Some(Size::Fixed(20))
        );
        let main = [element("text", Some("main"), &[])];
        assert_eq!(
            sheet.layout(&main, &no_vars, (40, 24)).size,
            Some(Size::Flex(2))
        );
        let states = States {
            focus: &[],
            hover: &[],
            dark: true,
            ansi: false,
            nocolor: false,
            inline: false,
        };
        assert!(sheet.style(&main, &states, &no_vars, (70, 10)).is_some());
        assert!(sheet.style(&main, &states, &no_vars, (70, 11)).is_none());
        assert!(sheet.style(&main, &states, &no_vars, (59, 10)).is_none());
        // One entry a block: what changes when a bound is crossed.
        assert_eq!(sheet.media_key((120, 40)), [false, false]);
        assert_eq!(sheet.media_key((80, 40)), [true, false]);
        assert_eq!(sheet.media_key((70, 10)), [true, true]);
        assert!(!Stylesheet::parse("a { color: red; }").unwrap().has_media());
    }

    #[test]
    fn media_and_error_mistakes_say_where() {
        for (css, message) in [
            ("@media { a { color: red; } }", "`@media` takes conditions"),
            (
                "@media screen { a { color: red; } }",
                "`@media` takes conditions",
            ),
            (
                "@media (max-width: wide) { }",
                "`wide` is not a number of cells",
            ),
            (
                "@media (max-width: 80) or (min-width: 9) { }",
                "`@media` takes conditions",
            ),
            (
                "@media (max-width: 80) { a { color: red; }",
                "an `@media` block with no `}`",
            ),
            (
                "@media (max-width: 80) { @media (min-width: 9) { } }",
                "an `@media` block inside another",
            ),
        ] {
            let error = Stylesheet::parse(css).unwrap_err().to_string();
            assert!(error.contains(message), "{css}: {error}");
        }
        let error = Stylesheet::parse("a { color: red; }\n@media (max-width: x) { }").unwrap_err();
        assert_eq!((error.line, error.column), (2, 1));
        // `:error` and CSS's `:invalid` are the same state.
        let sheet =
            Stylesheet::parse(":error { color: red; } .x:invalid { text-style: bold; }").unwrap();
        let mut field = element("text", None, &["x"]);
        let states = States {
            focus: &[],
            hover: &[],
            dark: true,
            ansi: false,
            nocolor: false,
            inline: false,
        };
        assert!(
            sheet
                .style(std::slice::from_ref(&field), &states, &no_vars, WIDE)
                .is_none()
        );
        field.error = true;
        let style = sheet.style(&[field], &states, &no_vars, WIDE).unwrap();
        assert_eq!(style, Style::parse("bold red").unwrap());
    }

    #[test]
    fn of_type_and_the_app_wide_states() {
        let sheet = Stylesheet::parse(
            "label:first-of-type { color: red; } label:last-of-type { color: blue; } \
             :ansi .a { color: green; } :nocolor .n { background: grey11; } \
             .i:inline { text-style: underline; }",
        )
        .unwrap();
        let at = |kind_index: usize, kind_siblings: usize, classes: &[&str]| {
            let mut e = element("label", None, classes);
            // Among four children, the labels are two of them.
            (e.index, e.siblings) = (kind_index + 1, 4);
            (e.kind_index, e.kind_siblings) = (kind_index, kind_siblings);
            e
        };
        let states = plain_states();
        let style = |chain: &[Element], states: &States| sheet.style(chain, states, &no_vars, WIDE);
        assert_eq!(
            style(&[at(0, 2, &[])], &states),
            Some(Style::parse("red").unwrap())
        );
        assert_eq!(
            style(&[at(1, 2, &[])], &states),
            Some(Style::parse("blue").unwrap())
        );
        assert_eq!(
            style(&[at(0, 3, &["a"])], &states),
            Some(Style::parse("red").unwrap())
        );
        let all = States {
            ansi: true,
            nocolor: true,
            inline: true,
            ..plain_states()
        };
        let row = || element("row", None, &[]);
        assert_eq!(
            style(&[row(), at(1, 3, &["a", "n", "i"])], &all),
            Some(Style::parse("underline green on grey11").unwrap())
        );
        assert_eq!(style(&[row(), at(1, 3, &["a", "n", "i"])], &states), None);
    }

    #[test]
    fn what_this_version_does_not_know_is_skipped_with_a_warning() {
        let css = "$c: red;\n\
                   @import \"x.css\";\n\
                   @layer base { label { color: blue; } }\n\
                   label { colour: green; color: $c; }\n\
                   label:active, text { color: yellow; }\n\
                   @media (width: 80) { label { color: white; } }\n\
                   @media (max-width: 80) { text { text-style: bold; } }\n";
        let sheet = Stylesheet::parse(css).unwrap();
        let messages: Vec<(usize, &str)> = sheet
            .warnings()
            .iter()
            .map(|w| (w.line(), w.message()))
            .collect();
        assert_eq!(
            messages,
            [
                (2, "unknown at-rule `@import`: skipped"),
                (3, "unknown at-rule `@layer`: skipped"),
                (4, "unknown property `colour`: skipped"),
                (5, "unknown state `:active`: `label:active` is skipped"),
                (
                    6,
                    "unknown media feature `width`: min-width, max-width, min-height or max-height: the block is skipped"
                ),
            ]
        );
        // `label { color: red }`, `text { color: yellow }` and the
        // `@media` block that is known.
        assert_eq!(sheet.rules.len(), 3);
        // A mistake inside a skipped block is still an error.
        assert!(Stylesheet::parse("@layer x { label { color: nope; }").is_err());
        assert!(Stylesheet::parse("@media (width: 3) { a { color: red; }").is_err());
        assert!(Stylesheet::parse("@charset").is_err());
    }

    #[test]
    fn a_stylesheet_is_send_and_sync() {
        fn send_sync<T: Send + Sync>() {}
        send_sync::<Stylesheet>();
        send_sync::<SheetError>();
    }
}
