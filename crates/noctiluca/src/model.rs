//! The page model: one per tab, built from each [`PageSnapshot`] (a
//! `DOMSnapshot.captureSnapshot` and an `Accessibility.getFullAXTree`).
//!
//! - **Blocks**: headings, paragraphs, list items, quotes, code, tables,
//!   media and controls, in reading order, each with runs of styled text
//!   and Chrome's rectangles. Only what Chrome laid out is read: a node
//!   with no layout box (in `display: none`), hidden text and transparent
//!   text are left out, with no rules of our own.
//! - **Controls**: every node whose accessibility role is interactive
//!   (button, link, text box, check box, radio, combo box, slider, …),
//!   with its role, name, value and state as Chrome computes them for a
//!   screen reader, joined to the snapshot by `backendDOMNodeId`.
//!
//! What carries over from the proof of concept's `dom.js`, in Rust against
//! snapshot and AX data:
//!
//! - **Option identity**: a select's options are keyed by their own node,
//!   not their value, so two options with one value stay apart and a
//!   reorder keeps the choice.
//! - **Revision guards**: each control has a *meaning* (role, name, type,
//!   destination, options, form, range) and a *state* (value, checked,
//!   choice), each with a revision that moves when it changes, kept across
//!   snapshots of one document by [`Revisions`]. An action is bound to a
//!   document, a node and a meaning revision, and is refused if any moved.
//! - **The password rule**: a password field's value is never read into
//!   the model, whatever the snapshot holds.
//! - **Cleaning**: every string is cleaned (the crate's `clean`) here, so
//!   nothing in the model can carry a control character to the terminal.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use serde_json::Value;

pub(crate) mod source;
#[doc(hidden)]
pub use source::SourcePage;
use source::{Extraction, Origins, RunLocation};

use crate::clean::{clean, clean_inline, clean_pre, truncate};
use crate::engine::{NodeId, PageSnapshot, Rect};

/// At most this many blocks are read from one page.
#[doc(hidden)]
pub const MAX_BLOCKS: usize = 20_000;
/// At most this many controls are read from one page.
pub(crate) const MAX_CONTROLS: usize = 20_000;
/// At most this many pictures, videos and audio are read from one page.
pub(crate) const MAX_MEDIA: usize = 2_000;
/// At most this many characters of one text.
const MAX_TEXT: usize = 8192;
/// The gap, in CSS pixels, between two text boxes on one line that keeps
/// a space between their texts: half a cell.
const GAP: f64 = 4.0;
/// At most this many options of one select.
const MAX_OPTIONS: usize = 500;

/// Where `overflow-x` is in [`SNAPSHOT_STYLES`](crate::cdp::SNAPSHOT_STYLES).
const SNAPSHOT_OVERFLOW_X: usize = 15;
/// Optional appended fact; older snapshots have no clip-margin proof.
const SNAPSHOT_OVERFLOW_CLIP_MARGIN: usize = 16;
/// `float`'s place in [`SNAPSHOT_STYLES`](crate::cdp::SNAPSHOT_STYLES).
/// A snapshot saved before it was read has no such style: no float.
const SNAPSHOT_FLOAT: usize = 17;
/// `background-position`'s and `background-size`'s places: a snapshot
/// saved before they were read has neither, and no sprite.
const SNAPSHOT_BACKGROUND_POSITION: usize = 18;
const SNAPSHOT_BACKGROUND_SIZE: usize = 19;
/// The most floats a page's text is run beside.
const MAX_FLOATS: usize = 200;

/// A run of text with one style.
#[derive(Clone, Debug, Default, PartialEq)]
#[doc(hidden)]
pub struct Run {
    /// Cleaned text; `\n` is a line break of the page's.
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    /// The control (a link, mostly) this text belongs to: an index into
    /// [`Page::controls`].
    pub control: Option<usize>,
    /// The page's colour for it, as CSS (`rgb(255, 0, 0)`): the
    /// [page colours](crate::adapt::Rule::PageColors) rule decides how it
    /// shows (adapted, a link is drawn as a link; off, in its own colour).
    pub color: Option<String>,
    /// A small picture in the line (an emote, a badge): the text is its
    /// alt text, which stands in where pictures are not drawn.
    pub picture: Option<Picture>,
    /// Which of a pair of [screen-reader twins](Twin) it is, if either:
    /// the [screen-reader twins](crate::adapt::Rule::ScreenReaderTwins)
    /// rule draws one of the two.
    pub twin: Option<Twin>,
}

/// One of two sibling runs saying the same thing two ways: the visually
/// hidden text a page writes for screen readers (`$29.99`) and the parts
/// it shows instead, hidden from assistive technology (`$`, `29`, `99`
/// drawn apart, read together as `$2999`). Only a pair whose digits agree
/// is a pair, so a hidden hint ("Use the Right Arrow Key…") never is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[doc(hidden)]
pub enum Twin {
    /// The visually hidden text, for screen readers.
    Spoken,
    /// The `aria-hidden` parts shown in its place.
    Shown,
}

/// A small picture inside a line of text.
#[derive(Clone, Debug, Default, PartialEq)]
#[doc(hidden)]
pub struct Picture {
    /// Its source address, cleaned.
    pub src: String,
    pub alt: String,
    /// Its size in CSS pixels.
    pub width: f64,
    pub height: f64,
    /// An empty `alt`, or hidden from assistive technology.
    pub decorative: bool,
}

impl Run {
    pub fn plain(text: impl Into<String>) -> Run {
        Run {
            text: text.into(),
            ..Run::default()
        }
    }
}

/// A table cell.
#[derive(Clone, Debug, Default, PartialEq)]
#[doc(hidden)]
pub struct Cell {
    pub runs: Vec<Run>,
    pub header: bool,
    pub rect: Rect,
    /// The ground the page paints under it, where it differs from the
    /// table's (a diff's added and removed lines): its own background,
    /// or its row's, laid over what is under the table when translucent,
    /// as red, green and blue. `None` where it stands on the table's.
    pub ground: Option<[u8; 3]>,
}

impl Cell {
    pub fn text(&self) -> String {
        plain(&self.runs)
    }
}

/// A table: its caption and rows of cells.
#[derive(Clone, Debug, Default, PartialEq)]
#[doc(hidden)]
pub struct Table {
    pub caption: String,
    pub rows: Vec<Vec<Cell>>,
}

/// What a block is.
#[derive(Clone, Debug, PartialEq)]
#[doc(hidden)]
pub enum BlockKind {
    /// `<h1>` to `<h6>`, or a `heading` role: the level.
    Heading(u8),
    Paragraph,
    /// A list item, `depth` lists deep (from 1), with its marker (`•`,
    /// `1.`); a continuation of an item after a nested list has none.
    ListItem {
        depth: u8,
        marker: String,
    },
    /// Preformatted text: its runs keep their line breaks.
    Code,
    Table(Table),
    /// A media region: an index into [`Page::media`].
    Media(usize),
    /// A form control: an index into [`Page::controls`].
    Control(usize),
    /// A live log: an index into [`Page::logs`].
    Log(usize),
    /// A value in a range the page states: an index into
    /// [`Page::indicators`].
    Indicator(usize),
}

/// A block of the page, in reading order.
#[derive(Clone, Debug, PartialEq)]
#[doc(hidden)]
pub struct Block {
    pub kind: BlockKind,
    pub runs: Vec<Run>,
    /// How many quotes deep it is.
    pub quote: u8,
    /// Where its text is, in CSS pixels of the document.
    pub rect: Rect,
    /// The box of the element that holds it (the paragraph's, the cell's).
    pub frame: Rect,
    /// The node that made it.
    pub node: NodeId,
    /// The landmark it is in: an index into [`Page::regions`].
    pub region: Option<usize>,
    /// Where it is in the page's stack of boxes: its fixed or sticky
    /// layer, whether a box painted above it hides it, the picture it lies
    /// on.
    pub stack: Stack,
}

/// A block's place in the page's stack of boxes, from computed `position`
/// and the snapshot's paint orders.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[doc(hidden)]
pub struct Stack {
    /// The fixed or sticky box it is in: an index into [`Page::layers`].
    pub layer: Option<usize>,
    /// An opaque box or a picture painted above it covers its whole box:
    /// Chrome does not show it (a player's hidden error panel under an
    /// interstitial).
    pub covered: bool,
    /// It lies inside a picture's box and is painted above it (a duration
    /// badge on a thumbnail, art over a player): an index into
    /// [`Page::media`].
    pub over: Option<usize>,
    /// The sideways-scrolling shelf it is in (its innermost): an index
    /// into [`Page::shelves`]. Only that shelf's box clips it.
    pub shelf: Option<usize>,
}

/// Where a fixed or sticky layer is drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum Place {
    /// In the page's flow, at [`Layer::top`]: a sticky box at its static
    /// place, a fixed box too tall to pin where it is on screen.
    Flow,
    /// On the strip above the page (a top bar), at [`Layer::top`] in it.
    Pinned,
    /// On the strip under the page, above the status bar (a cookie
    /// banner, a sign-up bar), at [`Layer::top`] in the viewport.
    Docked,
    /// Wholly outside the viewport (a fixed menu slid away): not drawn.
    Off,
}

/// A box the page takes out of its flow with `position: fixed` or
/// `sticky`, and every block in it.
#[derive(Clone, Copy, Debug, PartialEq)]
#[doc(hidden)]
pub struct Layer {
    pub node: NodeId,
    /// `position: fixed`, or an app shell's bar, kept on screen as if.
    pub fixed: bool,
    /// `position: sticky`. A layer that is neither is a dialog the source
    /// declares, in the page's flow: it scrolls with the page.
    pub sticky: bool,
    /// Its box as the snapshot reports it: where it is on screen now, in
    /// the document's pixels.
    pub rect: Rect,
    /// Where it is drawn: its top in the document ([`Place::Flow`]) or in
    /// the viewport (pinned and docked).
    pub top: f64,
    pub place: Place,
}

/// A source-declared dialog or an opaque, large fixed visual layer.
/// `dialog` and `modal` reflect source semantics, never geometry alone.
#[derive(Clone, Debug, PartialEq)]
#[doc(hidden)]
pub struct SourceOverlay {
    pub node: NodeId,
    pub layer: usize,
    pub dialog: bool,
    pub modal: bool,
    pub name: String,
    /// Source surface background when it is proven fully opaque.
    pub background: Option<String>,
    /// Chrome paint order for compositing sibling dialogs.
    pub paint_order: i64,
    /// Ordinary source blocks painted above this surface, in paint order.
    pub foreground: Vec<NodeId>,
}

impl Block {
    /// Its text, without styles.
    pub fn text(&self) -> String {
        plain(&self.runs)
    }
}

/// The text of `runs`: of a pair of [twins](Twin), the spoken one.
#[doc(hidden)]
pub fn plain(runs: &[Run]) -> String {
    runs.iter()
        .filter(|r| r.twin != Some(Twin::Shown))
        .map(|r| r.text.as_str())
        .collect()
}

/// A control's role, as the accessibility tree names it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[doc(hidden)]
pub enum Role {
    Button,
    Link,
    TextBox,
    SearchBox,
    /// A text box whose value is never read.
    Password,
    CheckBox,
    Switch,
    Radio,
    /// A `<select>`. A combo box the user types in is a [`Role::TextBox`]
    /// or a [`Role::SearchBox`], and one the page draws itself a
    /// [`Role::Button`] ([`settle_role`]).
    ComboBox,
    ListBox,
    Slider,
    SpinButton,
    Tab,
    MenuItem,
}

impl Role {
    /// The role from its accessibility name, if it is an interactive one.
    pub fn from_ax(name: &str) -> Option<Role> {
        Some(match name {
            "button" | "toggleButton" | "popUpButton" => Role::Button,
            "link" => Role::Link,
            "textbox" | "textField" => Role::TextBox,
            "searchbox" => Role::SearchBox,
            "checkbox" | "menuitemcheckbox" => Role::CheckBox,
            "switch" => Role::Switch,
            "radio" | "menuitemradio" => Role::Radio,
            "combobox" | "comboBoxMenuButton" | "comboBoxSelect" => Role::ComboBox,
            "listbox" => Role::ListBox,
            // A suggestion under an editable combo box, an item of a
            // page-made list: chosen with a click, as a menu's item is.
            // (A `<select>`'s own options are never walked.)
            "option" => Role::MenuItem,
            "slider" => Role::Slider,
            "spinbutton" => Role::SpinButton,
            "tab" => Role::Tab,
            "menuitem" => Role::MenuItem,
            _ => return None,
        })
    }

    /// Its accessibility name, as config files and the overlay say it.
    pub fn name(&self) -> &'static str {
        match self {
            Role::Button => "button",
            Role::Link => "link",
            Role::TextBox => "textbox",
            Role::SearchBox => "searchbox",
            Role::Password => "textbox",
            Role::CheckBox => "checkbox",
            Role::Switch => "switch",
            Role::Radio => "radio",
            Role::ComboBox => "combobox",
            Role::ListBox => "listbox",
            Role::Slider => "slider",
            Role::SpinButton => "spinbutton",
            Role::Tab => "tab",
            Role::MenuItem => "menuitem",
        }
    }

    /// Whether the user edits it as text.
    pub fn is_text(&self) -> bool {
        matches!(
            self,
            Role::TextBox | Role::SearchBox | Role::Password | Role::SpinButton
        )
    }
}

/// A check box's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Check {
    /// Not checked.
    Off,
    /// Checked.
    On,
    /// Neither: a tri-state box in between.
    Mixed,
}

/// One option of a select, keyed by its own node.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Choice {
    #[doc(hidden)]
    pub key: NodeId,
    /// Its label, cleaned.
    pub label: String,
    /// Whether it cannot be chosen.
    pub disabled: bool,
    /// Whether it is the one chosen.
    pub selected: bool,
}

/// A control of the page: a link, a button, a field, a check box, a select.
///
/// Its [`role`](Control::role), name, value, state and link, as the
/// accessibility tree (else the DOM) has them, cleaned.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct Control {
    #[doc(hidden)]
    pub node: NodeId,
    #[doc(hidden)]
    pub role: Role,
    /// Its accessible name, cleaned.
    pub name: String,
    /// Its value; always `None` for a password.
    pub value: Option<String>,
    /// A check box's or a radio button's state.
    pub checked: Option<Check>,
    /// Whether it is disabled.
    pub disabled: bool,
    #[doc(hidden)]
    pub readonly: bool,
    /// A select's options, in order.
    pub options: Vec<Choice>,
    #[doc(hidden)]
    pub min: Option<f64>,
    #[doc(hidden)]
    pub max: Option<f64>,
    #[doc(hidden)]
    pub step: Option<f64>,
    /// Where a link goes, resolved and cleaned.
    pub href: Option<String>,
    #[doc(hidden)]
    /// A radio button's group (its `name`).
    pub group: Option<String>,
    #[doc(hidden)]
    pub rect: Rect,
    #[doc(hidden)]
    /// Whether the accessibility tree had it (else it is from the DOM).
    pub from_ax: bool,
    #[doc(hidden)]
    /// A button with no text of its own: its name comes from a label or
    /// a title (an icon button).
    pub icon_only: bool,
    #[doc(hidden)]
    /// An icon-only button's face, when its name or its icon's name is a
    /// known one: `⋯` for "More actions", `✕` for "Close", `🔍` for
    /// "Search". Its name stays its name, in hints and lists.
    pub glyph: Option<String>,
    #[doc(hidden)]
    /// Laid out but transparent until hovered (`opacity: 0` on it or an
    /// ancestor: a card's "More actions"): not drawn, as Chrome draws it,
    /// but on the page's lists (site keys) to bind and use.
    pub hover_only: bool,
    #[doc(hidden)]
    /// The meaning's revision: role, name, type, destination, options.
    pub revision: u32,
    #[doc(hidden)]
    /// The state's revision: value, checked, choice.
    pub state_revision: u32,
}

impl Control {
    /// Its role's name, as ARIA spells it: `link`, `button`, `textbox`,
    /// `checkbox`, `radio`, `combobox`, `slider`, … The names are the ones
    /// [`Page::find`] takes and `--dump ax` prints.
    pub fn role(&self) -> &'static str {
        self.role.name()
    }

    /// The chosen option, for a select.
    pub fn selected(&self) -> Option<&Choice> {
        self.options.iter().find(|o| o.selected)
    }

    /// The binding an action on it carries: see [`Page::check`].
    #[doc(hidden)]
    pub fn binding(&self, page: &Page) -> Binding {
        Binding {
            document: page.document,
            node: self.node,
            revision: self.revision,
        }
    }
}

/// What a media region holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum MediaKind {
    Image,
    Video,
    Audio,
    Canvas,
    Svg,
    Frame,
}

/// An opaque box of the page: an image, a video, a canvas, a frame.
#[derive(Clone, Debug, PartialEq)]
#[doc(hidden)]
pub struct Media {
    pub node: NodeId,
    pub kind: MediaKind,
    pub rect: Rect,
    /// Its text alternative, cleaned.
    pub alt: String,
    /// Its source address, cleaned.
    pub src: String,
    /// Its picture's bytes once read: the original file the page loaded,
    /// else a still of Chrome's pixels (PNG).
    pub still: Option<Arc<[u8]>>,
    /// Its picture, decoded from [`still`](Self::still) on the tab's
    /// worker: what the projection and reader mode draw. An animated GIF
    /// carries its frames.
    pub picture: Option<rich_intuituive::Picture>,
    /// Whether a source figure caption supplies the complete normalized alt.
    /// Reader view then reads the caption only, once.
    pub captioned: bool,
    /// A credit its figure draws apart from it (an agency's name over the
    /// picture's corner) that its alt text repeated, taken off the alt
    /// text; empty when none. Reader mode reads it dimmed after the
    /// caption, not as a paragraph of its own.
    pub credit: String,
    /// Its figure has a caption the page shows.
    pub figure_caption: bool,
    /// Its picture is Chrome's pixels of its box (no file of it was
    /// read): they hold what the page draws over it too (a video's
    /// duration over a thumbnail). The tab sets it.
    pub captured: bool,
    /// A video's or an audio's playback, read from the element.
    pub playback: Option<crate::engine::Playback>,
    /// A video's poster picture's address, cleaned; empty when it has
    /// none.
    pub poster: String,
    /// Whether the element asks for the browser's own controls.
    pub controls: bool,
    /// Whether a video or audio plays by itself (`autoplay`).
    pub autoplay: bool,
    /// It has an `alt` attribute, and it is empty: decorative by the
    /// author's word.
    pub empty_alt: bool,
    /// It is hidden from assistive technology (`aria-hidden`, or a
    /// `presentation` role), itself or by an ancestor.
    pub aria_hidden: bool,
    /// It is inside a heading, a link, a button or a label: a picture
    /// that stands for words.
    pub in_label: bool,
    /// What its content was when read, as a hash: for an inline `<svg>`,
    /// of its subtree's element names, attributes and text, so a drawing
    /// a script changes (a dial's arc, needle and number) is captured
    /// again; 0 for every other kind (a canvas changes no DOM: the tab
    /// watches its pixels instead).
    pub revision: u64,
    /// The words it draws: an inline `<svg>`'s `<text>` (with its
    /// `<tspan>`s), in document order, cleaned, so a dial's number reads
    /// as text in reader mode and `--dump`; empty for every other kind.
    pub text: String,
    /// An `<img>` that has no source yet (a lazy thumbnail, transparent
    /// until its picture loads): a placeholder in its box, with its alt
    /// text or title, until it has one.
    pub pending: bool,
    /// Its load ended with nothing to show: the element says its picture
    /// failed to load, or the picture it gave is one flat colour (a
    /// transparent spacer, a blank still). The tab sets it; a page built
    /// from a snapshot alone has it off, its boxes kept for pictures that
    /// may still come.
    pub empty: bool,
    /// Where Chrome paints it, when the projection draws it elsewhere (a
    /// side column right of the window, stacked under the page): Chrome's
    /// pixels of it are taken there ([`painted_rect`](Self::painted_rect)).
    pub painted: Option<Rect>,
}

impl Media {
    /// Where Chrome paints it: [`rect`](Self::rect), unless the
    /// projection moved it ([`painted`](Self::painted)).
    pub fn painted_rect(&self) -> Rect {
        self.painted.unwrap_or(self.rect)
    }
}

/// What an [`Indicator`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[doc(hidden)]
pub enum IndicatorKind {
    /// `<meter>` or `role=meter`: a measurement in a known range.
    Meter,
    /// `<progress>` or `role=progressbar` with a value.
    Progress,
    /// A progress with no value: busy, for an unknown time.
    Busy,
    /// A score out of a few (`role=img` named "4.5 out of 5 stars").
    Rating,
}

/// A value in a range the page states, not a control (the user does not
/// change it): a `<meter>`, a `<progress>`, `role=meter` or
/// `role=progressbar` with `aria-value*`, a rating. Read again at every
/// reading, so a moving bar moves.
#[derive(Clone, Debug, PartialEq)]
#[doc(hidden)]
pub struct Indicator {
    /// The node it is on.
    pub node: NodeId,
    /// What it is.
    pub kind: IndicatorKind,
    /// Its accessible name, or its `<label for>`'s text; cleaned.
    pub label: String,
    /// `value` or `aria-valuenow`, within `min..=max`; `None` when busy.
    pub value: Option<f64>,
    /// The low end of its range: `min`, `aria-valuemin`, else 0.
    pub min: f64,
    /// The high end of its range, never below `min`: `max`,
    /// `aria-valuemax`, else 1 for a `<meter>` or a `<progress>` and 100
    /// for an ARIA one; a rating's scale (5).
    pub max: f64,
    /// `aria-valuetext`, or the text it holds; cleaned.
    pub text: Option<String>,
    /// Its box, in CSS pixels of the document.
    pub rect: Rect,
    /// A `<meter>`'s `low`, `high` and `optimum`: which colour its value
    /// is drawn in, as browsers draw it.
    pub bands: Option<(f64, f64, f64)>,
    /// The media region it also is (a `<canvas>` or `<svg>` given the
    /// role): an index into [`Page::media`]. The
    /// [indicators](crate::adapt::Rule::Indicators) rule draws the
    /// indicator in its place.
    pub media: Option<usize>,
    /// The text just before it on its line ends with its label (`Download
    /// <span role=progressbar aria-label=Download>`): drawn without it.
    pub label_in_text: bool,
    /// Text comes before it on its line, in the same block.
    pub after_text: bool,
}

impl Indicator {
    /// Its value's share of its range, 0 to 1; `None` when busy.
    pub fn share(&self) -> Option<f64> {
        let span = self.max - self.min;
        self.value
            .map(|v| {
                if span > 0.0 {
                    (v - self.min) / span
                } else {
                    1.0
                }
            })
            .map(|s| s.clamp(0.0, 1.0))
    }

    /// What it says, without its label: its value text, else its share as
    /// a percentage (`72%`) for a range of 0 to 1 or 0 to 100, else its
    /// value and its range (`8 of 10`), `busy` for a busy one, the number
    /// of a rating (`4.5`).
    pub fn readout(&self) -> String {
        if let Some(text) = self.text.as_deref().filter(|t| !t.trim().is_empty()) {
            return text.to_string();
        }
        match (self.kind, self.value) {
            (IndicatorKind::Rating, Some(value)) => number_text(value),
            (_, None) | (IndicatorKind::Busy, _) => "busy".into(),
            // A range that is no share (not 0 to 1, not 0 to 100) is read
            // as its value and its ends: `8 of 10`, `40 (20 to 80)`.
            (_, Some(value)) if !self.share_like() => {
                if self.min == 0.0 {
                    format!("{} of {}", number_text(value), number_text(self.max))
                } else {
                    format!(
                        "{} ({} to {})",
                        number_text(value),
                        number_text(self.min),
                        number_text(self.max)
                    )
                }
            }
            _ => format!("{:.0}%", self.share().unwrap_or(0.0) * 100.0),
        }
    }

    /// Whether its range is a share's: 0 to 1, or 0 to 100.
    fn share_like(&self) -> bool {
        self.min == 0.0 && (self.max == 1.0 || self.max == 100.0)
    }

    /// What a reader says of it: its label, then its [readout](Self::readout)
    /// (a rating's label says its number already).
    pub fn said(&self) -> String {
        if self.kind == IndicatorKind::Rating && !self.label.is_empty() {
            return self.label.clone();
        }
        [self.label.clone(), self.readout()]
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }
}

/// A number as people write it: `4.5`, `4`, `287.4`; at most two decimals.
#[doc(hidden)]
pub fn number_text(value: f64) -> String {
    let text = format!("{value:.2}");
    text.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A rating in an accessible name, as (value, out of): "4.5 out of 5
/// stars", "Rated 4 out of 5", "4.5 / 5", "4.5/5 stars". `None` when it
/// is not one: no pair of numbers, the value above the scale, or a scale
/// of more than 10 (a count, not stars).
#[doc(hidden)]
pub fn rating_of(name: &str) -> Option<(f64, f64)> {
    let lower = name.to_ascii_lowercase();
    let (before, after) = lower
        .split_once(" out of ")
        .or_else(|| lower.split_once('/'))?;
    let last_number = |text: &str| {
        text.split(|c: char| c.is_whitespace() || c == '(')
            .rfind(|w| !w.is_empty())
            .and_then(|w| w.replace(',', ".").parse::<f64>().ok())
    };
    let first_number = |text: &str| {
        text.split(|c: char| c.is_whitespace() || c == ')')
            .find(|w| !w.is_empty())
            .and_then(|w| w.replace(',', ".").parse::<f64>().ok())
    };
    let value = last_number(before.trim())?;
    let scale = first_number(after.trim())?;
    (value.is_finite()
        && scale.is_finite()
        && scale > 0.0
        && scale <= 10.0
        && (0.0..=scale).contains(&value))
    .then_some((value, scale))
}

/// What made a box a live log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum LogKind {
    /// `role=log`.
    Log,
    /// `aria-live` (`polite` or `assertive`).
    Live,
    /// A scroll box the page appends entries to.
    Appended,
}

/// One entry of a live log: a child of its box, as one line of runs.
#[derive(Clone, Debug, Default, PartialEq)]
#[doc(hidden)]
pub struct Entry {
    /// Stable while the entry's node stays: its `backendNodeId` from a
    /// snapshot, or the isolated world's own number for it.
    pub key: u64,
    pub runs: Vec<Run>,
}

impl Entry {
    pub fn text(&self) -> String {
        plain(&self.runs)
    }
}

/// A live log: a box whose entries the page appends, followed through
/// the live change ping and read incrementally.
#[derive(Clone, Debug, PartialEq)]
#[doc(hidden)]
pub struct Log {
    pub node: NodeId,
    pub kind: LogKind,
    /// Its box, in CSS pixels of the document.
    pub rect: Rect,
    /// Its accessible name, if it has one.
    pub label: String,
    /// Its entries, oldest first: at most [`MAX_ENTRIES`], the newest.
    pub entries: Vec<Entry>,
    /// The first entry Chrome shows in the box, at its own scroll: what
    /// the faithful projection shows from.
    pub first_shown: Option<u64>,
}

/// At most this many entries of a live log are kept: the newest.
#[doc(hidden)]
pub const MAX_ENTRIES: usize = 500;

/// `next`, the log `previous` read again, keeps the entries the page
/// dropped from its start since: a chat keeps only its newest lines in
/// the page, and those above them stay to scroll up to, and a log paused
/// on one holds it (#892). Only when the entries left start with one
/// `previous` had after the dropped ones: the same entry, or, the list
/// made anew (new nodes, new keys), the same words for three entries in
/// a row (as many as there are, if fewer), the newest place they match.
/// At most [`MAX_ENTRIES`], the newest. A kept entry binds no control:
/// its [`Run::control`] indexed the page it was read with, and the next
/// page's controls are counted anew.
pub(crate) fn keep_scrollback(previous: &Log, next: &mut Log) {
    if previous.node != next.node {
        return;
    }
    let Some(first) = next.entries.first() else {
        return;
    };
    let at = previous
        .entries
        .iter()
        .position(|e| e.key == first.key)
        .or_else(|| {
            if previous.entries.iter().any(|e| e.key == first.key) {
                return None;
            }
            let run = next.entries.len().min(3);
            let words: Vec<String> = next.entries[..run].iter().map(Entry::text).collect();
            (0..previous.entries.len().saturating_sub(run - 1))
                .rev()
                .find(|&at| {
                    previous.entries[at..at + run]
                        .iter()
                        .zip(&words)
                        .all(|(e, w)| e.text() == *w)
                })
        });
    let Some(at) = at.filter(|&at| at > 0) else {
        return;
    };
    let present: HashSet<u64> = next.entries.iter().map(|e| e.key).collect();
    let mut kept: Vec<Entry> = previous.entries[..at]
        .iter()
        .filter(|e| !present.contains(&e.key))
        .map(|e| {
            let mut e = e.clone();
            for run in &mut e.runs {
                run.control = None;
            }
            e
        })
        .collect();
    kept.append(&mut next.entries);
    if kept.len() > MAX_ENTRIES {
        kept.drain(..kept.len() - MAX_ENTRIES);
    }
    next.entries = kept;
}

/// What a landmark is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[doc(hidden)]
pub enum RegionKind {
    /// `<nav>` or `role=navigation`.
    Navigation,
    /// `<aside>` or `role=complementary`.
    Complementary,
}

/// A landmark of the page whose blocks can collapse together.
#[derive(Clone, Debug, PartialEq)]
#[doc(hidden)]
pub struct Region {
    pub node: NodeId,
    pub kind: RegionKind,
    pub rect: Rect,
    /// Its accessible name, if it has one.
    pub label: String,
    /// No field and no live log in it: it can collapse to its links.
    pub collapsible: bool,
}

/// A source grid, wrapping flex row, or two named video/log sections in
/// a flex container: its direct items' boxes in source order.
#[derive(Clone, Debug, PartialEq)]
#[doc(hidden)]
pub struct Grid {
    pub node: NodeId,
    pub rect: Rect,
    pub items: Vec<Rect>,
}

/// A float: a box the page floats left or right (`float`), tall enough
/// for text to run beside it (an encyclopedia's infobox, a thumbnail in an
/// article). Chrome runs the lines of the paragraphs after it beside it;
/// the projection runs them beside it too, by its own rows.
#[derive(Clone, Debug, PartialEq)]
#[doc(hidden)]
pub struct Float {
    /// The floated box's node.
    pub node: NodeId,
    /// Its box, in CSS pixels of the document.
    pub rect: Rect,
    /// Whether it floats right (else left).
    pub right: bool,
}

/// A float is at least this many CSS pixels tall (three rows): a floated
/// icon or label is part of its line.
const MIN_FLOAT_HEIGHT: f64 = 54.0;

/// A shelf: a box that scrolls sideways (`overflow-x: auto` or `scroll`,
/// wider inside than out) over three or more alike items side by side,
/// a shop's "Customers also viewed", a row of videos. The projection
/// draws the items in its box, as Chrome shows them, with a strip under
/// it that pages it (`‹ 1–3 of 6 ›`).
#[derive(Clone, Debug, PartialEq)]
#[doc(hidden)]
pub struct Shelf {
    /// The scrolling box's node.
    pub node: NodeId,
    /// Its box, in CSS pixels of the document.
    pub rect: Rect,
    /// Its items' boxes, in order, where Chrome lays them out at its
    /// scroll now: an item scrolled away is outside [`rect`](Self::rect).
    pub items: Vec<Rect>,
    /// How far it is scrolled sideways, in CSS pixels.
    pub scroll_left: f64,
    /// How wide its content is, in CSS pixels (`scrollWidth`).
    pub scroll_width: f64,
    /// How wide what it shows is, in CSS pixels (`clientWidth`).
    pub client_width: f64,
    /// Its accessible name, if it has one.
    pub label: String,
}

impl Shelf {
    /// Whether item `index` is in view: at least half of it in the box.
    pub fn shows(&self, index: usize) -> bool {
        self.items.get(index).is_some_and(|item| {
            let middle = item.x + item.width / 2.0;
            middle >= self.rect.x && middle <= self.rect.right()
        })
    }

    /// The items in view, as (first, how many); (0, 0) when none is.
    pub fn shown(&self) -> (usize, usize) {
        let shown: Vec<usize> = (0..self.items.len()).filter(|&i| self.shows(i)).collect();
        match (shown.first(), shown.last()) {
            (Some(&first), Some(&last)) => (first, last - first + 1),
            _ => (0, 0),
        }
    }

    /// Whether a box at `rect` is in the shelf (within its rows) but
    /// scrolled out of its box: in an item not in view, or, outside every
    /// item, with its middle outside the box.
    pub fn hides(&self, rect: &Rect) -> bool {
        let (middle_x, middle_y) = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
        if middle_y < self.rect.y || middle_y > self.rect.bottom() {
            return false;
        }
        match self
            .items
            .iter()
            .position(|item| middle_x >= item.x && middle_x <= item.right())
        {
            Some(index) => !self.shows(index),
            None => middle_x < self.rect.x || middle_x > self.rect.right(),
        }
    }

    /// The shelf as a screen `right` CSS pixels wide shows it: its box
    /// cut at that edge, so an item past the screen counts as out of view
    /// (a page laid out wider than the terminal), and a page of it is
    /// what the screen shows.
    #[must_use]
    pub fn clipped(&self, right: f64) -> Shelf {
        let mut shelf = self.clone();
        shelf.rect.width = (right.min(self.rect.right()) - self.rect.x).max(0.0);
        shelf
    }

    /// Whether it can scroll back, and on.
    pub fn can_page(&self) -> (bool, bool) {
        (
            self.scroll_left > 0.5,
            self.scroll_left + self.client_width < self.scroll_width - 0.5,
        )
    }
}

/// An action's binding to its target: the document, the node, and the
/// meaning revision it was chosen at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[doc(hidden)]
pub struct Binding {
    pub document: u64,
    pub node: NodeId,
    pub revision: u32,
}

/// The page, as read: a read view of what Noctiluca understood of it.
///
/// Its address, title and text, and its controls ([`Page::controls`],
/// [`Page::find`]). Every string in it was cleaned: no control or
/// invisible format character. Built by [`read_page`](crate::dump::read_page)
/// and the browser; not by hand outside this crate.
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct Page {
    /// Its address.
    pub url: String,
    /// Its title.
    pub title: String,
    #[doc(hidden)]
    /// Which document this is: it changes when the tab goes to another.
    pub document: u64,
    #[doc(hidden)]
    pub blocks: Vec<Block>,
    #[doc(hidden)]
    pub controls: Vec<Control>,
    #[doc(hidden)]
    pub media: Vec<Media>,
    #[doc(hidden)]
    /// The document's size in CSS pixels.
    pub width: f64,
    #[doc(hidden)]
    pub height: f64,
    /// Whether the page had more than the model reads.
    pub truncated: bool,
    #[doc(hidden)]
    /// Whether the accessibility tree came with the snapshot.
    pub has_ax: bool,
    #[doc(hidden)]
    /// The page's own background colour, as CSS: its root's, else its
    /// body's, as browsers paint the canvas; `None` when both are
    /// transparent (the page sets none).
    pub background: Option<String>,
    #[doc(hidden)]
    /// Its live logs.
    pub logs: Vec<Log>,
    #[doc(hidden)]
    /// The small pictures in its lines ([`Run::picture`]: emotes, badges,
    /// avatars), decoded on the tab's worker, by source address.
    pub inline_pictures: HashMap<String, rich_intuituive::Picture>,
    #[doc(hidden)]
    /// Its navigation and complementary landmarks.
    pub regions: Vec<Region>,
    #[doc(hidden)]
    /// Its grids and wrapping flex rows.
    pub grids: Vec<Grid>,
    #[doc(hidden)]
    /// Its meters, progress bars and ratings.
    pub indicators: Vec<Indicator>,
    #[doc(hidden)]
    /// Its boxes that scroll sideways over alike items ([`Shelf`]).
    pub shelves: Vec<Shelf>,
    #[doc(hidden)]
    /// Its floated boxes that text runs beside ([`Float`]).
    pub floats: Vec<Float>,
    #[doc(hidden)]
    /// Its icons beside their own words (indexes into
    /// [`media`](Self::media), ascending): a drawing with no name, of
    /// icon size, inside a link or a button that has words of its own.
    /// It says nothing the words do not: decoration
    /// ([`Rule::DecorativeImages`](crate::adapt::Rule)).
    pub word_icons: Vec<usize>,
    #[doc(hidden)]
    /// Its article: the blocks (first, end) of the box that holds what the
    /// page is for, when it has one (an `<article>` or its main part, with
    /// an article's worth of prose). The reader shows these alone.
    pub article: Option<(usize, usize)>,
    #[doc(hidden)]
    /// The grounds the page paints under its blocks, by the block's node:
    /// the saturated background colour of a bar, a button or a badge (a
    /// box six rows tall at most) the block is in, as red,
    /// green and blue. A block not here stands on the page's own ground.
    pub grounds: HashMap<NodeId, [u8; 3]>,
    #[doc(hidden)]
    /// Its fixed and sticky boxes ([`Stack::layer`]).
    pub layers: Vec<Layer>,
    #[doc(hidden)]
    /// Visible source dialogs and opaque large fixed layers.
    pub overlays: Vec<SourceOverlay>,
    #[doc(hidden)]
    /// How far down the page Chrome was scrolled when it was read, in CSS
    /// pixels.
    pub scroll_y: f64,
    #[doc(hidden)]
    /// The viewport's height in CSS pixels (0 when the snapshot does not
    /// say).
    pub view_height: f64,
}

impl Page {
    /// Its controls, in reading order.
    ///
    /// ```
    /// let page = noctiluca::model::Page::default();
    /// assert!(page.controls().is_empty() && page.text().is_empty());
    /// assert!(page.find("link", "Home").is_empty());
    /// ```
    pub fn controls(&self) -> &[Control] {
        &self.controls
    }

    /// Source-declared dialogs, distinct from purely visual fixed layers.
    #[doc(hidden)]
    pub fn dialogs(&self) -> impl Iterator<Item = &SourceOverlay> {
        self.overlays.iter().filter(|overlay| overlay.dialog)
    }

    /// The control on `node`, if the page has one.
    #[doc(hidden)]
    pub fn control(&self, node: NodeId) -> Option<&Control> {
        self.controls.iter().find(|c| c.node == node)
    }

    /// Whether an action bound by `binding` may run on this page: the same
    /// document, the node still there, and its meaning unchanged.
    /// Otherwise, why not.
    #[doc(hidden)]
    pub fn check(&self, binding: &Binding) -> Result<&Control, String> {
        if binding.document != self.document {
            return Err("Stale document: the tab went to another page.".into());
        }
        let control = self
            .control(binding.node)
            .ok_or("Stale target: removed or replaced.")?;
        if control.revision != binding.revision {
            return Err("Stale control: its meaning changed.".into());
        }
        Ok(control)
    }

    /// The controls whose role and accessible name are `role` and `name`
    /// (both compared without case), in reading order.
    pub fn find(&self, role: &str, name: &str) -> Vec<&Control> {
        self.controls
            .iter()
            .filter(|c| {
                c.role.name().eq_ignore_ascii_case(role) && c.name.eq_ignore_ascii_case(name.trim())
            })
            .collect()
    }

    /// All the page's text, block by block, for find and dumps.
    pub fn text(&self) -> String {
        let mut out = Vec::new();
        for block in &self.blocks {
            match &block.kind {
                BlockKind::Table(table) => {
                    for row in &table.rows {
                        out.push(row.iter().map(Cell::text).collect::<Vec<_>>().join(" | "));
                    }
                }
                BlockKind::Media(i) => out.push(format!("[{}]", self.media[*i].alt)),
                BlockKind::Control(i) => out.push(self.controls[*i].name.clone()),
                BlockKind::Log(i) => out.extend(self.logs[*i].entries.iter().map(Entry::text)),
                BlockKind::Indicator(i) => out.push(self.indicators[*i].said()),
                _ => out.push(block.text()),
            }
        }
        out.join("\n")
    }
}

/// The revisions of one tab's controls, kept from one snapshot to the
/// next while the document stays the same.
#[derive(Clone, Debug, Default)]
#[doc(hidden)]
pub struct Revisions {
    document: Option<(String, i64)>,
    generation: u64,
    seen: HashMap<NodeId, Seen>,
}

#[derive(Clone, Copy, Debug)]
struct Seen {
    meaning: u64,
    revision: u32,
    state: u64,
    state_revision: u32,
}

impl Revisions {
    pub fn new() -> Revisions {
        Revisions::default()
    }

    /// The document id for this snapshot's document, a new one when it
    /// changed (its address or its root node). A fragment is not another
    /// document: a page's scroll spy writes the heading in view into the
    /// address as it is read (`#keywords`), and a link to a place in the
    /// page goes there in the same document.
    fn document(&mut self, url: &str, root: i64) -> u64 {
        let url = url.split('#').next().unwrap_or(url);
        let key = (url.to_string(), root);
        if self.document.as_ref() != Some(&key) {
            self.document = Some(key);
            self.generation += 1;
            self.seen.clear();
        }
        self.generation
    }

    /// Forget the document: the next snapshot is a new one, whatever its
    /// address and root (another page of the browser came in front).
    pub(crate) fn forget(&mut self) {
        self.document = None;
        self.seen.clear();
    }

    fn revise(&mut self, node: NodeId, meaning: u64, state: u64) -> (u32, u32) {
        let seen = self.seen.entry(node).or_insert(Seen {
            meaning,
            revision: 1,
            state,
            state_revision: 1,
        });
        if seen.meaning != meaning {
            seen.meaning = meaning;
            seen.revision += 1;
        }
        if seen.state != state {
            seen.state = state;
            seen.state_revision += 1;
        }
        (seen.revision, seen.state_revision)
    }
}

/// The snapshot's first document, in arrays.
struct Dom {
    source_formatting: HashMap<NodeId, (String, String)>,
    parent: Vec<i64>,
    kind: Vec<i64>,
    name: Vec<String>,
    value: Vec<String>,
    backend: Vec<i64>,
    attrs: Vec<Vec<(String, String)>>,
    children: Vec<Vec<usize>>,
    layout: Vec<Option<usize>>,
    styles: Vec<Vec<String>>,
    bounds: Vec<Rect>,
    /// Each layout object's scroll (`scrollRects`: left, top, width,
    /// height) and client box (`clientRects`); empty when the snapshot
    /// has none.
    scrolls: Vec<Rect>,
    clients: Vec<Rect>,
    /// Each node's laid-out text: from the first of its layout objects
    /// that has any (a list marker's is on its second).
    text: Vec<Option<String>>,
    input_value: HashMap<usize, String>,
    text_value: HashMap<usize, String>,
    checked: HashSet<usize>,
    selected: HashSet<usize>,
    source: HashMap<usize, String>,
    /// Whether each node is visually hidden by itself or an ancestor
    /// (see [`transparent`] and [`veils`]): its text is not drawn.
    concealed: Vec<bool>,
    /// Concealed by `opacity: 0` on it or an ancestor ([`transparent`]).
    faded: Vec<bool>,
    /// Concealed another way ([`veils`]): clipped or shrunk away.
    veiled: Vec<bool>,
    /// This node alone is proven outside an ordinary overflow clip.
    /// Never inherited: positioned descendants can escape that clip.
    overflow_clipped: Vec<bool>,
    /// Moved under the page from the right of the window
    /// ([`stack_right_of_window`]).
    stacked: Vec<bool>,
    /// Where Chrome lays out each node so moved: its bounds before the
    /// move, which are where Chrome paints it.
    painted: HashMap<usize, Rect>,
    /// The [screen-reader twins](Twin): each element of a pair.
    twins: HashMap<usize, (Twin, usize)>,
    /// Elements by their `id`, the first of each.
    ids: HashMap<String, usize>,
    /// Each element's children that are text boxes ([`text_box`]), for
    /// the elements that have any.
    text_boxes: HashMap<usize, Vec<usize>>,
    /// Each layout object's paint order (`paintOrders`): boxes painted
    /// together share one; empty when the snapshot has none.
    paint: Vec<i64>,
    scroll_y: f64,
    /// The viewport's height: the document node's box.
    view_height: f64,
    url: String,
    title: String,
    width: f64,
    height: f64,
}

impl Dom {
    fn parse(snapshot: &Value) -> Dom {
        let strings: Vec<&str> = snapshot["strings"]
            .as_array()
            .map(|all| all.iter().map(|s| s.as_str().unwrap_or_default()).collect())
            .unwrap_or_default();
        let string = |value: &Value| -> String {
            value
                .as_i64()
                .and_then(|i| strings.get(usize::try_from(i).ok()?).copied())
                .unwrap_or_default()
                .to_string()
        };
        let ints = |value: &Value| -> Vec<i64> {
            value
                .as_array()
                .map(|all| all.iter().map(|n| n.as_i64().unwrap_or(-1)).collect())
                .unwrap_or_default()
        };
        let document = &snapshot["documents"][0];
        let nodes = &document["nodes"];
        // A parent comes before its child in a snapshot's order. One
        // that does not (itself, a later node, one the snapshot does not
        // have) is no parent: every walk up the tree then ends, inside
        // the nodes there are.
        let parent: Vec<i64> = ints(&nodes["parentIndex"])
            .into_iter()
            .enumerate()
            .map(|(i, p)| match usize::try_from(p) {
                Ok(at) if at < i => p,
                _ => -1,
            })
            .collect();
        let n = parent.len();
        let column = |key: &str| -> Vec<Value> {
            let mut all = nodes[key].as_array().cloned().unwrap_or_default();
            all.resize(n, Value::Null);
            all
        };
        let name: Vec<String> = column("nodeName")
            .iter()
            .map(|v| string(v).to_ascii_uppercase())
            .collect();
        let value = column("nodeValue").iter().map(string).collect();
        let mut kind = ints(&nodes["nodeType"]);
        kind.resize(n, 0);
        let mut backend = ints(&nodes["backendNodeId"]);
        backend.resize(n, -1);
        let attrs = column("attributes")
            .iter()
            .map(|list| {
                let list = list.as_array().cloned().unwrap_or_default();
                list.chunks(2)
                    .map(|pair| {
                        (
                            string(&pair[0]).to_ascii_lowercase(),
                            pair.get(1).map(string).unwrap_or_default(),
                        )
                    })
                    .collect()
            })
            .collect();
        let mut children = vec![Vec::new(); n];
        for (i, &p) in parent.iter().enumerate() {
            if let Some(p) = usize::try_from(p).ok().filter(|&p| p < n) {
                children[p].push(i);
            }
        }
        // A snapshot lists a box's `::after` with its `::before`, ahead of
        // its children; it comes after them, where it is drawn.
        for list in &mut children {
            if list.len() > 1 {
                list.sort_by_key(|&c| name[c] == "::AFTER");
            }
        }
        let rare_strings = |key: &str| -> HashMap<usize, String> {
            let index = ints(&nodes[key]["index"]);
            let values: Vec<String> = nodes[key]["value"]
                .as_array()
                .map(|all| all.iter().map(string).collect())
                .unwrap_or_default();
            index
                .into_iter()
                .zip(values)
                .filter_map(|(i, v)| Some((usize::try_from(i).ok()?, v)))
                .collect()
        };
        let rare_bools = |key: &str| -> HashSet<usize> {
            ints(&nodes[key]["index"])
                .into_iter()
                .filter_map(|i| usize::try_from(i).ok())
                .collect()
        };
        let layout_tree = &document["layout"];
        let layout_text: Vec<Option<String>> = layout_tree["text"]
            .as_array()
            .map(|all| {
                all.iter()
                    .map(|t| t.as_i64().filter(|&i| i >= 0).map(|_| string(t)))
                    .collect()
            })
            .unwrap_or_default();
        let mut layout = vec![None; n];
        let mut text: Vec<Option<String>> = vec![None; n];
        for (k, index) in ints(&layout_tree["nodeIndex"]).into_iter().enumerate() {
            let Some(i) = usize::try_from(index).ok().filter(|&i| i < n) else {
                continue;
            };
            // A node can have several layout objects (a pseudo's box and
            // its text); the first is its own box.
            layout[i].get_or_insert(k);
            if text[i].is_none() {
                text[i] = layout_text.get(k).cloned().flatten();
            }
        }
        let styles = layout_tree["styles"]
            .as_array()
            .map(|all| {
                all.iter()
                    .map(|s| {
                        s.as_array()
                            .map(|v| v.iter().map(string).collect())
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .unwrap_or_default();
        let rects = |key: &str| -> Vec<Rect> {
            layout_tree[key]
                .as_array()
                .map(|all| {
                    all.iter()
                        .map(|b| {
                            let at = |i: usize| b.get(i).and_then(Value::as_f64).unwrap_or(0.0);
                            Rect::new(at(0), at(1), at(2), at(3))
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        let bounds = rects("bounds");
        let (scrolls, clients) = (rects("scrollRects"), rects("clientRects"));
        let source_formatting = snapshot["sourceFormatting"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| {
                Some((
                    v["node"].as_i64()?,
                    (
                        v["display"].as_str()?.to_string(),
                        v["position"].as_str()?.to_string(),
                    ),
                ))
            })
            .collect();
        let mut dom = Dom {
            source_formatting,
            parent,
            kind,
            name,
            value,
            backend,
            attrs,
            children,
            layout,
            styles,
            bounds,
            scrolls,
            clients,
            text,
            input_value: rare_strings("inputValue"),
            text_value: rare_strings("textValue"),
            checked: rare_bools("inputChecked"),
            selected: rare_bools("optionSelected"),
            source: rare_strings("currentSourceURL"),
            url: string(&document["documentURL"]),
            title: string(&document["title"]),
            width: document["contentWidth"].as_f64().unwrap_or(0.0),
            height: document["contentHeight"].as_f64().unwrap_or(0.0),
            concealed: Vec::new(),
            faded: Vec::new(),
            veiled: Vec::new(),
            overflow_clipped: Vec::new(),
            stacked: vec![false; n],
            painted: HashMap::new(),
            twins: HashMap::new(),
            ids: HashMap::new(),
            text_boxes: HashMap::new(),
            paint: ints(&layout_tree["paintOrders"]),
            scroll_y: document["scrollOffsetY"].as_f64().unwrap_or(0.0),
            view_height: 0.0,
        };
        dom.view_height = dom.rect(0).map_or(0.0, |r| r.height);
        for i in 0..n {
            if let Some(p) = usize::try_from(dom.parent[i]).ok().filter(|&p| p < n)
                && text_box(&dom, i)
            {
                dom.text_boxes.entry(p).or_default().push(i);
            }
        }
        fold_closed_details(&mut dom);
        // Parents come before their children in a snapshot's order; a
        // parent after its child is read as not concealing.
        let (mut faded, mut veiled) = (vec![false; n], vec![false; n]);
        for i in 0..n {
            let parent = usize::try_from(dom.parent[i]).ok().filter(|&p| p < i);
            faded[i] = parent.is_some_and(|p| faded[p]) || transparent(&dom, i);
            veiled[i] = parent.is_some_and(|p| veiled[p]) || veils(&dom, i);
        }
        dom.concealed = faded.iter().zip(&veiled).map(|(f, v)| *f || *v).collect();
        dom.faded = faded;
        dom.veiled = veiled;
        dom.overflow_clipped = (0..n).map(|i| overflow_clipped(&dom, i)).collect();
        stack_right_of_window(&mut dom);
        for i in 0..n {
            if let Some(id) = dom.attr(i, "id").filter(|id| !id.is_empty()) {
                dom.ids.entry(id.to_string()).or_insert(i);
            }
        }
        dom.twins = twins(&dom);
        dom
    }

    fn attr(&self, i: usize, name: &str) -> Option<&str> {
        self.attrs[i]
            .iter()
            .find(|(k, _)| k == name)
            .map(|(_, v)| v.as_str())
    }

    /// Node `i`'s layout object, when it has one. A snapshot with no
    /// nodes has no node 0 either: none, not a panic.
    fn layout_of(&self, i: usize) -> Option<usize> {
        self.layout.get(i).copied().flatten()
    }

    fn style(&self, i: usize, at: usize) -> &str {
        self.layout_of(i)
            .and_then(|k| self.styles.get(k))
            .and_then(|s| s.get(at))
            .map_or("", String::as_str)
    }

    fn rect(&self, i: usize) -> Option<Rect> {
        self.layout_of(i).and_then(|k| self.bounds.get(k).copied())
    }

    /// Node `i`'s scroll (left, top, width, height) and client box, when
    /// the snapshot has them.
    fn scroll(&self, i: usize) -> Option<(Rect, Rect)> {
        let k = self.layout_of(i)?;
        Some((*self.scrolls.get(k)?, *self.clients.get(k)?))
    }

    fn is_element(&self, i: usize) -> bool {
        self.kind[i] == 1
    }

    /// Whether a laid-out node shows: not hidden, transparent, or fully clipped.
    fn shows(&self, i: usize) -> bool {
        self.layout[i].is_some()
            && !self.overflow_clipped[i]
            && !matches!(self.style(i, 1), "hidden" | "collapse")
            && self.style(i, 8) != "0"
    }

    /// The text of a node's text descendants, laid out or not (an
    /// option's label is never laid out).
    fn raw_text(&self, i: usize) -> String {
        let mut out = String::new();
        let mut stack = vec![i];
        while let Some(n) = stack.pop() {
            if self.kind[n] == 3 {
                out.push_str(&self.value[n]);
            }
            stack.extend(self.children[n].iter().rev());
        }
        out
    }

    /// Where a live log's entries are: the box itself, or the one box it
    /// wraps them in (a scroller inside a panel), however deep, alone or
    /// beside a few boxes that hold little ([`holder`]). A box whose only
    /// child holds inline content holds one entry: that child.
    fn entry_root(&self, mut i: usize) -> usize {
        let elements = |n: usize| -> Vec<usize> {
            self.children[n]
                .iter()
                .copied()
                .filter(|&c| {
                    self.is_element(c)
                        && self.layout[c].is_some()
                        && !SKIPPED.contains(&self.name[c].as_str())
                        && !self.name[c].starts_with("::")
                })
                .collect()
        };
        let texty = |n: usize| {
            self.children[n]
                .iter()
                .any(|&c| self.kind[c] == 3 && !self.value[c].trim().is_empty())
        };
        for _ in 0..32 {
            let mine = elements(i);
            if texty(i) {
                break;
            }
            let Some(only) = holder(&mine, &|n| elements(n).len()) else {
                break;
            };
            let theirs = elements(only);
            if theirs.is_empty()
                || texty(only)
                || theirs
                    .iter()
                    .any(|&g| self.style(g, 0).starts_with("inline"))
            {
                break;
            }
            i = only;
        }
        i
    }

    fn descendants(&self, i: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut stack: Vec<usize> = self.children[i].iter().rev().copied().collect();
        while let Some(n) = stack.pop() {
            out.push(n);
            stack.extend(self.children[n].iter().rev());
        }
        out
    }
}

/// The most characters of shown text a count's icon is named beside.
const COUNT_CHARS: usize = 12;

/// How many of an icon's ancestors may name it ([`wrapper_name`]).
const WRAPPERS: usize = 6;

/// The name an icon with none of its own takes from the element that
/// wraps it (`<label aria-label="Menu">` round a menu's three bars, a
/// `<span title="Verified">` round a badge, a link round a rail's house):
/// the nearest of its [`WRAPPERS`] closest ancestors with an `aria-label`
/// or a `title`, when nothing up to it shows words of its own and it
/// wraps no other picture, so the name is the icon's alone. A small
/// picture is drawn as its name where pictures are cells and it would be
/// a smear.
fn wrapper_name(dom: &Dom, i: usize) -> Option<String> {
    let rect = dom.rect(i)?;
    if rect.width > crate::adapt::WORD_ICON_PX || rect.height > crate::adapt::WORD_ICON_PX {
        return None;
    }
    let picture = |n: usize| {
        dom.is_element(n)
            && matches!(
                dom.name[n].to_ascii_lowercase().as_str(),
                "img" | "svg" | "canvas"
            )
    };
    let inside: HashSet<usize> = dom.descendants(i).into_iter().collect();
    // Words that show: a label the page keeps for wider screens, not
    // laid out now (`display: none`), is not beside the icon.
    let words = |n: usize| {
        dom.descendants(n).into_iter().any(|t| {
            dom.kind[t] == 3
                && dom.layout[t].is_some()
                && !dom.concealed[t]
                && !dom.value[t].trim().is_empty()
        })
    };
    let mut at = i;
    for _ in 0..WRAPPERS {
        let parent = usize::try_from(*dom.parent.get(at)?).ok()?;
        if words(parent)
            || dom
                .descendants(parent)
                .into_iter()
                .any(|n| n != i && picture(n) && !inside.contains(&n))
        {
            return None;
        }
        let name = dom
            .attr(parent, "aria-label")
            .or_else(|| dom.attr(parent, "title"))
            .map(clean)
            .filter(|n| !n.is_empty() && !script_value(n));
        if name.is_some() {
            return name;
        }
        at = parent;
    }
    None
}

/// Whether a text alternative is a script's value rendered as text, not
/// words: `alt="true"` from a boolean bound to the attribute (a video
/// site's thumbnails), `undefined`, `null`, `NaN`, `[object Object]`. It
/// says nothing, so the picture is taken to have no text alternative.
fn script_value(text: &str) -> bool {
    matches!(
        text.trim(),
        "true" | "false" | "null" | "undefined" | "NaN" | "[object Object]"
    )
}

/// What a closed `<details>` holds past its summary is not drawn, though
/// Chrome's snapshot still gives it boxes (where it was last laid out, over
/// what follows): it has no layout here, as if it were `display: none`.
fn fold_closed_details(dom: &mut Dom) {
    let n = dom.parent.len();
    let mut folded = vec![false; n];
    for i in 0..n {
        let Some(parent) = usize::try_from(dom.parent[i]).ok().filter(|&p| p < i) else {
            continue;
        };
        folded[i] = folded[parent]
            || (dom.name[parent] == "DETAILS"
                && dom.attr(parent, "open").is_none()
                && dom.children[parent]
                    .iter()
                    .find(|&&c| dom.name[c] == "SUMMARY")
                    .is_none_or(|&summary| summary != i));
        if folded[i] {
            dom.layout[i] = None;
        }
    }
}

/// Whether element `i` conceals what is in it from sight, though it is
/// laid out (text for screen readers only, a tooltip waiting for a hover):
/// - it is fully transparent (`opacity: 0`, which its children do not
///   inherit as a computed style);
/// - it is positioned and clipped to no area (`clip: rect(0 0 0 0)`, or
///   `rect(1px, 1px, 1px, 1px)`);
/// - its `clip-path` is an inset of half its size or more
///   (`inset(50%)`), or a circle or ellipse of no radius;
/// - it hides its overflow and is at most a pixel wide or tall (the
///   1 x 1 box of a "visually hidden" class, a collapsed panel); not the
///   root or the body, whose overflow clips the viewport, not their own
///   box (CSS Overflow 3, 3.3): a root 0 pixels tall over an absolutely
///   placed body still shows the whole page (a video site's embedded
///   player).
///
/// `visibility: hidden` needs no rule: it is inherited, so each hidden
/// text node says so itself.
///
/// These are two tests: this one, the first, and [`veils`], the rest. A
/// control hidden only by this one is waiting for a hover.
fn transparent(dom: &Dom, i: usize) -> bool {
    dom.is_element(i)
        && dom.layout[i].is_some()
        && number(Some(dom.style(i, 8))).is_some_and(|o| o <= 0.0)
}

/// The rest of [`transparent`]'s tests: element `i` is clipped or shrunk to
/// nothing.
fn veils(dom: &Dom, i: usize) -> bool {
    if !dom.is_element(i) || dom.layout[i].is_none() {
        return false;
    }
    let positioned = matches!(dom.style(i, 14), "absolute" | "fixed");
    if positioned && clipped_to_nothing(dom.style(i, 12)) {
        return true;
    }
    if clip_path_hides(dom.style(i, 13)) {
        return true;
    }
    let display = dom.style(i, 0);
    let boxed = !display.is_empty() && display != "inline" && display != "contents";
    if boxed
        && !matches!(dom.name[i].as_str(), "HTML" | "BODY")
        && matches!(dom.style(i, 10), "hidden" | "clip")
        && let Some(rect) = dom.rect(i)
        && (rect.width <= 1.0 || rect.height <= 1.0)
    {
        return true;
    }
    false
}

/// The least room, in CSS pixels, Chrome leaves between two texts of a
/// table's cell for them to be paragraphs, with an empty line between
/// them: half a line of small print, the least margin a page gives a
/// paragraph. Lines set closer (a header over its text, a link under it)
/// follow each other.
const PARAGRAPH_GAP: f64 = 7.9;

/// The gap, in CSS pixels, between the part of the page that fits the
/// window and what is stacked under it ([`stack_right_of_window`]).
const STACKED_GAP: f64 = 24.0;

/// What Chrome lays out wholly to the right of the window, in the page's
/// flow, is stacked under what fits: a side column of a page wider than
/// the window (a chat beside a player that keeps its own least width)
/// drops below the main one, at the left edge with the width Chrome gave
/// it, rather than being squeezed into the window's last column a letter
/// a row. Each window's width further right is one more band, under the
/// one before it.
///
/// Not moved: a box that straddles the window's edge, and the lines of
/// its text past the edge (they are cut there, as before), what is inside a box that scrolls sideways (a shelf pages
/// it), what is in a fixed box (it has its own layer), and what is
/// concealed or clipped away.
fn stack_right_of_window(dom: &mut Dom) {
    let Some(view) = dom.rect(0).map(|r| r.width).filter(|w| *w > 0.0) else {
        return;
    };
    let n = dom.parent.len();
    let beyond = |r: Rect| r.x.is_finite() && r.x >= view - 0.5;
    // Inside a fixed box, or inside a box in the window that scrolls
    // sideways: not the page's own overflow.
    let mut held = vec![false; n];
    for i in 0..n {
        let Some(p) = usize::try_from(dom.parent[i]).ok().filter(|&p| p < i) else {
            continue;
        };
        held[i] = held[p]
            || (dom.is_element(i) && dom.style(i, 14) == "fixed")
            || (dom.is_element(p)
                && matches!(dom.style(p, SNAPSHOT_OVERFLOW_X), "auto" | "scroll")
                && dom.rect(p).is_some_and(|r| !beyond(r)));
    }
    let shown = |dom: &Dom, i: usize| {
        !dom.concealed[i] && !dom.overflow_clipped[i] && dom.rect(i).is_some_and(|r| !r.is_empty())
    };
    // A box moves whole: a text, or an inline box, only with the box it
    // is in (a line of a box that straddles the edge is not split off).
    let mut moves = vec![false; n];
    for i in 0..n {
        if held[i] || !dom.rect(i).is_some_and(beyond) {
            continue;
        }
        let with_parent = usize::try_from(dom.parent[i])
            .ok()
            .filter(|&p| p < i)
            .is_some_and(|p| moves[p]);
        let block = dom.is_element(i) && !matches!(dom.style(i, 0), "inline" | "contents" | "");
        moves[i] = with_parent || block;
    }
    let moved: Vec<usize> = (0..n).filter(|&i| moves[i]).collect();
    // Something of it must show: a text, or an element with no children
    // (a picture, a field).
    let leaf = |dom: &Dom, i: usize| !dom.is_element(i) || dom.children[i].is_empty();
    let mut top = f64::INFINITY;
    let mut depth = 0.0f64;
    for &i in &moved {
        if shown(dom, i) && leaf(dom, i) {
            let r = dom.rect(i).unwrap_or_default();
            top = top.min(r.y);
            depth = depth.max(r.bottom());
        }
    }
    if !top.is_finite() {
        return;
    }
    let is_moved: HashSet<usize> = moved.iter().copied().collect();
    let bottom = (0..n)
        .filter(|i| !is_moved.contains(i) && shown(dom, *i) && leaf(dom, *i))
        .filter_map(|i| dom.rect(i))
        .filter(|r| r.right() > 0.0 && r.bottom().is_finite())
        .map(|r| r.bottom())
        .fold(0.0, f64::max);
    let band = depth - top + STACKED_GAP;
    for i in moved {
        dom.stacked[i] = true;
        let Some(k) = dom.layout_of(i) else { continue };
        let Some(r) = dom.bounds.get_mut(k) else {
            continue;
        };
        dom.painted.insert(i, *r);
        let nth = ((r.x + 0.5) / view).floor().max(1.0);
        r.x -= nth * view;
        r.y += bottom + STACKED_GAP - top + (nth - 1.0) * band;
    }
}

/// Reject only a whole source box outside a known clipped axis. Snapshot
/// bounds already include scrolling. The outer border box is conservative
/// for hidden overflow, or clip overflow with a captured zero clip margin.
/// Missing/unknown or nonzero margins cannot prove that border-box edge.
/// An absolute box is clipped from its containing block upwards: the
/// nearest positioned ancestor stands for it (a transformed ancestor, not
/// captured, could only be nearer, and what clips the further one clips
/// then too). A fixed box is not judged: a transform may or may not hold it.
/// Explicit veils keep their existing semantic-twin/name-only policy.
fn overflow_clipped(dom: &Dom, i: usize) -> bool {
    let valid = |r: Rect| {
        [r.x, r.y, r.width, r.height, r.right(), r.bottom()]
            .into_iter()
            .all(f64::is_finite)
            && !r.is_empty()
    };
    let Some(rect) = dom.rect(i).filter(|&r| valid(r)) else {
        return false;
    };
    let parent_of = |c: usize| usize::try_from(dom.parent[c]).ok().filter(|&p| p < c);
    let positioned =
        |c: usize| dom.is_element(c) && dom.layout[c].is_some() && dom.style(c, 14) != "static";
    let mut child = i;
    // Whether `child` was reached as the box under an absolute box's
    // containing block: its own position was dealt with.
    let mut placed = false;
    // The axes (x, y) a box passed on the way up scrolls on.
    let mut free = (false, false);
    while let Some(parent) = parent_of(child) {
        if !placed && positioned(child) {
            match dom.style(child, 14) {
                // Still in the flow: what clips its parent clips it.
                "relative" | "sticky" => {}
                // Placed in its nearest positioned ancestor (or in a
                // nearer transformed one, never a further one): the boxes
                // between do not clip it, that ancestor and those above
                // it do. With none, it is placed in the page.
                "absolute" => {
                    let mut under = child;
                    loop {
                        let Some(up) = parent_of(under) else {
                            return false;
                        };
                        if positioned(up) {
                            break;
                        }
                        under = up;
                    }
                    child = under;
                    placed = true;
                    continue;
                }
                // Fixed: in the window, unless a transform holds it.
                _ => return false,
            }
        }
        placed = false;
        let display = dom.style(parent, 0);
        let clips = |axis| match dom.style(parent, axis) {
            "hidden" => true,
            "clip" => matches!(
                dom.style(parent, SNAPSHOT_OVERFLOW_CLIP_MARGIN).trim(),
                "0px" | "border-box 0px" | "padding-box 0px" | "content-box 0px"
            ),
            _ => false,
        };
        if dom.is_element(parent)
            && !veils(dom, parent)
            && !matches!(dom.name[parent].as_str(), "HTML" | "BODY")
            && matches!(
                display,
                "block"
                    | "flow-root"
                    | "inline-block"
                    | "flex"
                    | "inline-flex"
                    | "grid"
                    | "inline-grid"
            )
            && let Some(clip) = dom.rect(parent).filter(|&r| valid(r))
            && ((!free.0
                && clips(SNAPSHOT_OVERFLOW_X)
                && (rect.x >= clip.right() || rect.right() <= clip.x))
                || (!free.1 && clips(10) && (rect.y >= clip.bottom() || rect.bottom() <= clip.y)))
        {
            return true;
        }
        // Inside a box that scrolls, what is past a further box's edge
        // can be scrolled into it: that edge is no proof on that axis.
        if dom.is_element(parent) {
            free.0 |= matches!(dom.style(parent, SNAPSHOT_OVERFLOW_X), "auto" | "scroll");
            free.1 |= matches!(dom.style(parent, 10), "auto" | "scroll");
        }
        child = parent;
    }
    false
}

/// The digits of `text`, in order.
fn digits(text: &str) -> String {
    text.chars().filter(char::is_ascii_digit).collect()
}

/// The page's [screen-reader twins](Twin): an element that starts a
/// concealed run (visually hidden itself, its parent not) and a sibling
/// marked `aria-hidden="true"` that shows, whose texts have the same
/// digits, at least one. A hidden hint has no digits its sibling shows,
/// so it stays hidden.
fn twins(dom: &Dom) -> HashMap<usize, (Twin, usize)> {
    let mut out = HashMap::new();
    let hidden = |n: usize| {
        dom.attr(n, "aria-hidden")
            .is_some_and(|v| v.eq_ignore_ascii_case("true"))
    };
    for i in 0..dom.name.len() {
        if !dom.concealed[i] || !dom.is_element(i) {
            continue;
        }
        let Some(parent) = usize::try_from(dom.parent[i]).ok().filter(|&p| p < i) else {
            continue;
        };
        if dom.concealed[parent] {
            continue;
        }
        let said = digits(&dom.raw_text(i));
        if said.is_empty() {
            continue;
        }
        let shown = dom.children[parent].iter().copied().find(|&s| {
            s != i
                && dom.is_element(s)
                && hidden(s)
                && dom.layout[s].is_some()
                && !dom.concealed[s]
                // The hidden representation cannot revive a source pair
                // whose shown counterpart is wholly overflow-clipped.
                && !dom.overflow_clipped[s]
                && digits(&dom.raw_text(s)) == said
        });
        if let Some(shown) = shown {
            out.insert(i, (Twin::Spoken, shown));
            out.insert(shown, (Twin::Shown, i));
        }
    }
    out
}

/// The page's background colour: the root element's, else the body's
/// (the root's or body's background paints the whole canvas), when it is
/// not transparent.
fn page_background(dom: &Dom) -> Option<String> {
    let find = |name: &str| (0..dom.name.len()).find(|&i| dom.is_element(i) && dom.name[i] == name);
    ["HTML", "BODY"]
        .into_iter()
        .filter_map(find)
        .map(|i| dom.style(i, 3).trim().to_ascii_lowercase())
        .find(|css| opaque(css))
        .map(|css| truncate(&clean(&css), 64))
}

/// How much a block says, for finding the article: its characters outside
/// links, in paragraphs, headings, list items and quotes. A menu is all
/// links; a card is a headline and a line; an article is paragraphs.
fn prose(page: &Page, block: &Block) -> usize {
    if !matches!(
        block.kind,
        BlockKind::Paragraph | BlockKind::Heading(_) | BlockKind::ListItem { .. }
    ) || block.region.is_some()
    {
        return 0;
    }
    block
        .runs
        .iter()
        .filter(|run| {
            run.picture.is_none()
                && !run
                    .control
                    .and_then(|c| page.controls.get(c))
                    .is_some_and(|c| c.role == Role::Link)
        })
        .map(|run| run.text.chars().count())
        .sum()
}

/// An article says at least this much (characters of prose): two or three
/// paragraphs. A front page's cards say less each.
const MIN_ARTICLE_PROSE: usize = 600;
/// One of an article's paragraphs says at least this much; an article has
/// three such or more.
const MIN_PARAGRAPH_PROSE: usize = 180;

/// The page's article, for the reader ([`Page::article`]): the `<article>`
/// (or `role=article`) that says the most, when it is an article's worth
/// and most of what the page's main part says; else the main part
/// (`<main>`, `role=main`) when it is an article's worth and not mostly
/// links (a third of it prose at least); else none (a front page, a list, an app: the reader shows
/// the whole page). A headline right before the article's box (an `<h1>`
/// the page put outside it) is taken in.
fn article(page: &Page, contents: &[(usize, usize, bool)]) -> Option<(usize, usize)> {
    let said = |from: usize, end: usize| -> usize {
        page.blocks[from..end].iter().map(|b| prose(page, b)).sum()
    };
    let links = |from: usize, end: usize| -> usize {
        page.blocks[from..end]
            .iter()
            .flat_map(|b| &b.runs)
            .filter(|run| run.control.is_some())
            .map(|run| run.text.chars().count())
            .sum()
    };
    // An article has paragraphs: a few blocks of some length each. A
    // page of results (a title and two lines of description apiece) says
    // as much in all, in pieces.
    let paragraphs = |from: usize, end: usize| -> usize {
        page.blocks[from..end]
            .iter()
            .filter(|b| prose(page, b) >= MIN_PARAGRAPH_PROSE)
            .count()
    };
    let best = |main: bool| {
        contents
            .iter()
            .filter(|c| c.2 == main)
            .filter(|&&(from, end, _)| paragraphs(from, end) >= 3)
            .map(|&(from, end, _)| (said(from, end), from, end))
            .max()
    };
    let whole = best(true);
    let chosen = match (best(false), whole) {
        // One article that is most of the main part's prose (not one
        // card of many).
        (Some((n, from, end)), main)
            if n >= MIN_ARTICLE_PROSE && main.is_none_or(|(m, _, _)| 2 * n >= m) =>
        {
            Some((from, end))
        }
        (_, Some((n, from, end))) if n >= MIN_ARTICLE_PROSE && 3 * n >= links(from, end) => {
            Some((from, end))
        }
        _ => None,
    };
    let (mut from, end) = chosen?;
    // Its headline, when the page put it just outside.
    let has_title = page.blocks[from..end]
        .iter()
        .any(|b| matches!(b.kind, BlockKind::Heading(1)));
    if !has_title
        && let Some(at) = page.blocks[from.saturating_sub(12)..from]
            .iter()
            .rposition(|b| matches!(b.kind, BlockKind::Heading(1)))
    {
        from = from.saturating_sub(12) + at;
    }
    Some((from, end))
}

/// A ground is a box at most this many CSS pixels tall (six rows): a bar,
/// a button, a badge. A taller coloured box is a panel or the page, whose
/// colour the terminal's own ground stands for.
const MAX_GROUND_HEIGHT: f64 = 108.0;

/// Each block's [ground](Page::grounds): the nearest box around it (itself
/// first) that paints an opaque background. A saturated colour on a short
/// box is its ground; any other opaque box (a white card in a coloured
/// band, the page) ends the search with none.
fn grounds(dom: &Dom, page: &mut Page) {
    let index: HashMap<NodeId, usize> = dom
        .backend
        .iter()
        .enumerate()
        .map(|(i, &node)| (node, i))
        .collect();
    let mut found = HashMap::new();
    for block in &page.blocks {
        let Some(&start) = index.get(&block.node) else {
            continue;
        };
        let mut at = Some(start);
        // A few boxes up: a bar's cell, its row, the bar.
        for _ in 0..8 {
            let Some(i) = at else { break };
            if dom.is_element(i) && dom.layout[i].is_some() {
                let css = dom.style(i, 3).trim().to_ascii_lowercase();
                if fully_opaque_color(&css) {
                    if let Some((r, g, b)) = crate::adapt::rgb_of(&css)
                        && (r.max(g).max(b) - r.min(g).min(b)) / 255.0 >= crate::adapt::MIN_CHROMA
                        && dom
                            .rect(i)
                            .is_some_and(|rect| rect.height <= MAX_GROUND_HEIGHT)
                    {
                        found.insert(block.node, [r as u8, g as u8, b as u8]);
                    }
                    break;
                }
            }
            at = usize::try_from(dom.parent[i]).ok();
        }
    }
    page.grounds = found;
}

/// A computed CSS colour's red, green, blue (0 to 255) and alpha (0 to
/// 1); `None` for another form.
fn rgba_of(css: &str) -> Option<[f64; 4]> {
    let css = css.trim();
    let inner = css
        .strip_prefix("rgba(")
        .or_else(|| css.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<f64> = inner
        .split([',', ' ', '/'])
        .filter(|p| !p.is_empty())
        .map(|p| p.trim().parse::<f64>().ok().filter(|v| v.is_finite()))
        .collect::<Option<_>>()?;
    if !(3..=4).contains(&parts.len()) {
        return None;
    }
    Some([
        parts[0].clamp(0.0, 255.0),
        parts[1].clamp(0.0, 255.0),
        parts[2].clamp(0.0, 255.0),
        parts.get(3).copied().unwrap_or(1.0).clamp(0.0, 1.0),
    ])
}

/// The colour the page shows under `from`: the backgrounds from it up to
/// the first opaque one (white where none is), the translucent ones laid
/// over it in turn; and whether anything up to `until` (not included)
/// painted.
fn composited(dom: &Dom, from: usize, until: Option<usize>) -> ([f64; 3], bool) {
    let mut layers = Vec::new();
    let mut painted = false;
    let mut at = Some(from);
    let mut base = [255.0; 3];
    let mut mine = true;
    for _ in 0..64 {
        let Some(i) = at else { break };
        if Some(i) == until {
            mine = false;
        }
        if dom.is_element(i)
            && let Some([r, g, b, a]) = rgba_of(dom.style(i, 3))
            && a > 0.0
        {
            painted |= mine;
            if a >= 1.0 {
                base = [r, g, b];
                break;
            }
            layers.push([r, g, b, a]);
        }
        at = usize::try_from(dom.parent[i]).ok();
    }
    for [r, g, b, a] in layers.into_iter().rev() {
        base = [
            base[0] * (1.0 - a) + r * a,
            base[1] * (1.0 - a) + g * a,
            base[2] * (1.0 - a) + b * a,
        ];
    }
    (base, painted)
}

/// A table cell's [ground](Cell::ground): what its own background and its
/// row's (up to `table`, not included) show over what is under the
/// table, when they paint something that differs from it. A code host's
/// diff tints its added and removed lines with translucent backgrounds on
/// their cells: laid over the table's ground they are pale green and red
/// (on a light page) or dark ones (on a dark page).
fn cell_ground(dom: &Dom, cell: usize, table: usize) -> Option<[u8; 3]> {
    let (ground, painted) = composited(dom, cell, Some(table));
    if !painted {
        return None;
    }
    let (under, _) = composited(dom, table, None);
    let apart = (0..3)
        .map(|c| (ground[c] - under[c]).abs())
        .fold(0.0, f64::max);
    (apart >= 4.0).then(|| ground.map(|c| c.round() as u8))
}

/// Whether a computed colour paints anything: not `transparent`, not an
/// alpha of 0, not empty.
fn opaque(css: &str) -> bool {
    if css.is_empty() || css == "transparent" {
        return false;
    }
    match css.strip_prefix("rgba(").and_then(|r| r.strip_suffix(')')) {
        Some(inner) => inner
            .rsplit([',', '/'])
            .next()
            .and_then(|a| a.trim().parse::<f64>().ok())
            .is_none_or(|a| a > 0.0),
        None => true,
    }
}

/// Whether a computed colour is fully opaque, for occlusion rather than
/// merely checking whether it paints anything.
fn fully_opaque_color(css: &str) -> bool {
    let css = css.trim();
    let Some(inner) = css
        .strip_prefix("rgb(")
        .or_else(|| css.strip_prefix("rgba("))
        .and_then(|value| value.strip_suffix(')'))
    else {
        // Unknown computed syntax is not positive evidence of occlusion.
        return false;
    };
    let parts: Vec<_> = inner
        .split([',', ' ', '/'])
        .filter(|part| !part.is_empty())
        .collect();
    if !(3..=4).contains(&parts.len())
        || parts[..3].iter().any(|part| {
            part.trim_end_matches('%')
                .parse::<f64>()
                .ok()
                .is_none_or(|value| !value.is_finite())
        })
    {
        return false;
    }
    parts.get(3).is_none_or(|alpha| {
        let scale = if alpha.ends_with('%') { 100.0 } else { 1.0 };
        alpha
            .trim_end_matches('%')
            .parse::<f64>()
            .ok()
            .is_some_and(|value| value.is_finite() && value >= scale)
    })
}

/// Whether anything in node `i` shows that is not visually hidden: text,
/// or a picture or other media.
fn shows_anything(dom: &Dom, i: usize) -> bool {
    dom.descendants(i)
        .into_iter()
        .any(|d| shows_content(dom, d))
}

fn shows_content(dom: &Dom, i: usize) -> bool {
    dom.shows(i)
        && !dom.concealed[i]
        && match dom.kind[i] {
            3 => dom.text[i].as_deref().is_some_and(|t| !t.trim().is_empty()),
            1 => {
                matches!(
                    dom.name[i].as_str(),
                    "IMG" | "SVG" | "VIDEO" | "CANVAS" | "PICTURE"
                ) || background_picture(dom, i).is_some()
            }
            _ => false,
        }
}

/// Whether `c` is a private-use character: an icon font's glyph, which
/// reads as nothing (or a box) in a terminal's font.
fn private_glyph(c: char) -> bool {
    matches!(c, '\u{E000}'..='\u{F8FF}' | '\u{F0000}'..='\u{10FFFF}')
}

/// Whether a computed `color` is fully transparent: text in it is not
/// seen.
fn clear_ink(color: &str) -> bool {
    color.trim() == "transparent"
        || color
            .trim()
            .strip_prefix("rgba(")
            .and_then(|c| c.strip_suffix(')'))
            .and_then(|c| c.rsplit([',', '/']).next())
            .and_then(|a| a.trim().parse::<f64>().ok())
            .is_some_and(|alpha| alpha <= 0.0)
}

/// Whether text `after` goes right after `before` with no space, though
/// a gap in Chrome's pixels is between them (the padding of an inline
/// code, a box's margin): it closes on punctuation (`)`, `,`, `.`, `'s`)
/// or `before` opens one (`(`).
fn tight(before: &str, after: &str) -> bool {
    let mut next = after.chars();
    let closes = match next.next() {
        Some(')' | ']' | '}' | ',' | '.' | ';' | ':' | '!' | '?') => true,
        // An apostrophe after a word: `rich's`.
        Some('\'' | '\u{2019}') => {
            next.next().is_some_and(char::is_alphabetic)
                && before.chars().last().is_some_and(char::is_alphanumeric)
        }
        _ => false,
    };
    closes || before.ends_with(['(', '[', '{'])
}

/// The tallest a chip's box is, in CSS pixels: a line of text and its
/// padding (a tag, a pill, a nav's link, a fact in a facts row).
pub(crate) const CHIP_HEIGHT: f64 = 54.0;

/// Whether flex box `parent` is a row of chips: two or more boxes, each
/// no taller than [`CHIP_HEIGHT`], side by side (or wrapped onto rows),
/// packed close (not a title and its actions pushed to the two ends).
fn chip_row(dom: &Dom, parent: usize) -> bool {
    if !matches!(dom.style(parent, 0), "flex" | "inline-flex") {
        return false;
    }
    let kids: Vec<usize> = dom.children[parent]
        .iter()
        .copied()
        .filter(|&c| dom.kind[c] == 1 && dom.rect(c).is_some())
        .collect();
    // Each holds words only (a link's words, or a fact's): no control,
    // picture or box of its own inside.
    let words_only = |c: usize| {
        dom.descendants(c).into_iter().filter(|&d| d != c).all(|d| {
            !dom.is_element(d)
                || (dom.style(d, 0) == "inline"
                    && !matches!(
                        dom.name[d].as_str(),
                        "IMG"
                            | "SVG"
                            | "svg"
                            | "BUTTON"
                            | "INPUT"
                            | "SELECT"
                            | "TEXTAREA"
                            | "VIDEO"
                            | "CANVAS"
                            | "PICTURE"
                            | "IFRAME"
                    ))
        })
    };
    // And its words are one line, as tall as the row's shortest line (a
    // list's number and a title of two lines beside it keep the title's
    // indent).
    let lines = |c: usize| -> Vec<Rect> {
        dom.descendants(c)
            .into_iter()
            .filter(|&d| dom.kind[d] == 3)
            .filter_map(|d| dom.rect(d))
            .filter(|r| r.width > 0.0 && r.height > 0.0)
            .collect()
    };
    let Some(low) = kids
        .iter()
        .flat_map(|&c| lines(c))
        .map(|r| r.height)
        .reduce(f64::min)
    else {
        return false;
    };
    let one_line = |c: usize| {
        let lines = lines(c);
        let top = lines.iter().map(|r| r.y).fold(f64::INFINITY, f64::min);
        let bottom = lines.iter().map(|r| r.bottom()).fold(0.0, f64::max);
        !lines.is_empty() && bottom - top <= 1.5 * low
    };
    if !kids.iter().all(|&c| {
        words_only(c)
            && one_line(c)
            && !matches!(
                dom.name[c].as_str(),
                "BUTTON" | "INPUT" | "SELECT" | "TEXTAREA"
            )
    }) {
        return false;
    }
    let mut boxes: Vec<Rect> = kids
        .iter()
        .filter_map(|&c| dom.rect(c))
        .filter(|r| r.width > 0.0 && r.height > 0.0)
        .collect();
    if boxes.len() < 2 || boxes.iter().any(|r| r.height > CHIP_HEIGHT) {
        return false;
    }
    boxes.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
    boxes.windows(2).all(|w| {
        let (a, b) = (w[0], w[1]);
        let same_row = b.y < a.bottom() - 2.0 && a.y < b.bottom() - 2.0;
        // Side by side and close, or the first of a new row.
        (same_row && b.x >= a.right() - 1.0 && b.x - a.right() <= CHIP_GAP)
            || (!same_row && b.y >= a.bottom() - 2.0)
    }) && boxes.iter().any(|a| {
        boxes
            .iter()
            .any(|b| b != a && b.y < a.bottom() - 2.0 && a.y < b.bottom() - 2.0)
    })
}

/// The widest gap between two chips of a row, in CSS pixels.
const CHIP_GAP: f64 = 32.0;

/// A boxless link's footprint comes from its visible content, never an
/// empty wrapper's box or the hidden words of its accessible name.
/// Whether flex or grid box `parent` stacks child `i` with another of its
/// laid-out children, one wholly under the other where their columns
/// meet: a column, not a row.
fn stacked(dom: &Dom, parent: usize, i: usize) -> bool {
    let Some(own) = dom.rect(i) else {
        return false;
    };
    dom.children[parent].iter().any(|&c| {
        c != i
            && dom.kind[c] == 1
            && dom.rect(c).is_some_and(|r| {
                r.width > 0.0
                    && r.height > 0.0
                    && r.x < own.right()
                    && own.x < r.right()
                    && (r.bottom() <= own.y + 1.0 || own.bottom() <= r.y + 1.0)
            })
    })
}

fn visible_footprint(dom: &Dom, i: usize) -> Option<Rect> {
    dom.descendants(i)
        .into_iter()
        // PICTURE's wrapper alone draws no media, but its CSS background can.
        .filter(|&d| {
            shows_content(dom, d)
                && (dom.name[d] != "PICTURE" || background_picture(dom, d).is_some())
        })
        .filter_map(|d| dom.rect(d))
        .filter(|rect| !rect.is_empty())
        .fold(None, |bounds, rect| Some(union(bounds, rect)))
}

/// Whether a computed `clip` (`rect(top, right, bottom, left)`) has no
/// area.
fn clipped_to_nothing(clip: &str) -> bool {
    let Some(inner) = clip
        .trim()
        .strip_prefix("rect(")
        .and_then(|r| r.strip_suffix(')'))
    else {
        return false;
    };
    let sides: Vec<Option<f64>> = inner
        .split(|c: char| c == ',' || c.is_whitespace())
        .filter(|p| !p.is_empty())
        .map(|p| {
            if p == "auto" {
                None
            } else {
                p.trim_end_matches("px").parse::<f64>().ok()
            }
        })
        .collect();
    let [top, right, bottom, left] = sides.as_slice() else {
        return false;
    };
    // `auto` is the box's own edge: an edge clipped to nothing needs both
    // of its sides given.
    let empty = |a: Option<f64>, b: Option<f64>| matches!((a, b), (Some(a), Some(b)) if b <= a);
    empty(*top, *bottom) || empty(*left, *right)
}

/// Whether a computed `clip-path` leaves nothing to see: an inset of 50%
/// or more from every side, or a circle or ellipse of no radius.
fn clip_path_hides(path: &str) -> bool {
    let path = path.trim();
    let args = |name: &str| {
        path.strip_prefix(name)
            .and_then(|r| r.strip_prefix('('))
            .and_then(|r| r.split(')').next())
            .map(str::to_string)
    };
    if let Some(inset) = args("inset") {
        let lengths: Vec<&str> = inset
            .split(" round ")
            .next()
            .unwrap_or_default()
            .split_whitespace()
            .collect();
        return !lengths.is_empty()
            && lengths.iter().all(|l| {
                l.strip_suffix('%')
                    .and_then(|p| p.parse::<f64>().ok())
                    .is_some_and(|p| p >= 50.0)
            });
    }
    for shape in ["circle", "ellipse"] {
        if let Some(radii) = args(shape) {
            let before_at = radii.split(" at ").next().unwrap_or_default();
            let mut radii = before_at.split_whitespace().peekable();
            return radii.peek().is_some()
                && radii.all(|r| {
                    r.trim_end_matches("px")
                        .trim_end_matches('%')
                        .parse::<f64>()
                        .is_ok_and(|r| r <= 0.0)
                });
        }
    }
    false
}

/// The address of node `i`'s CSS background picture, when it has one and
/// no text of its own and is at least 16 x 16 CSS pixels: a thumbnail, an
/// avatar or a banner drawn with `background-image`. The first `url(…)`
/// of the style; gradients are not pictures.
fn background_picture(dom: &Dom, i: usize) -> Option<String> {
    let style = dom.style(i, 9);
    let start = style.find("url(")? + 4;
    let end = start + style[start..].find(')')?;
    let url = style[start..end]
        .trim()
        .trim_matches(['"', '\''])
        .to_string();
    if url.is_empty() {
        return None;
    }
    let rect = dom.rect(i)?;
    if rect.width < 16.0 || rect.height < 16.0 {
        return None;
    }
    let has_text = dom
        .descendants(i)
        .into_iter()
        .any(|d| dom.kind[d] == 3 && dom.layout[d].is_some() && !dom.value[d].trim().is_empty());
    if has_text {
        return None;
    }
    // A sprite sheet (a site's logo and icons in one file, the box shows
    // a region of it): the file drawn whole is a strip of every icon.
    // No source then: Chrome's own pixels of the box are taken.
    Some(if sprite(dom, i) { String::new() } else { url })
}

/// Whether box `i`'s background picture is a region of a larger one: it
/// is placed at an offset (`background-position` with a length or a
/// percentage other than zero), and not scaled to the box (`cover`,
/// `contain`).
fn sprite(dom: &Dom, i: usize) -> bool {
    let position = dom.style(i, SNAPSHOT_BACKGROUND_POSITION);
    let size = dom.style(i, SNAPSHOT_BACKGROUND_SIZE);
    if matches!(size.trim(), "cover" | "contain") {
        return false;
    }
    position.split([' ', ',']).any(|part| {
        let number = part.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == '%');
        number.parse::<f64>().is_ok_and(|n| n != 0.0)
    })
}

/// An inline `<svg>`'s content: a hash of its subtree (element names,
/// attributes, text), its `<text>` runs joined, and its own `<title>`.
/// What a reading sees of a drawing a script changes: the arc's dash, the
/// needle's `transform`, the number's text.
fn svg_content(dom: &Dom, svg: usize) -> (u64, String, String) {
    let mut hasher = DefaultHasher::new();
    let mut words: Vec<String> = Vec::new();
    let mut title = String::new();
    // Depth first, in document order: (node, inside a <text>).
    let mut stack = vec![(svg, false)];
    while let Some((i, in_text)) = stack.pop() {
        dom.name[i].hash(&mut hasher);
        dom.attrs[i].hash(&mut hasher);
        if dom.kind[i] == 3 {
            dom.value[i].hash(&mut hasher);
            let word = clean_inline(&dom.value[i]);
            if in_text && !word.trim().is_empty() {
                words.push(word.trim().to_string());
            }
            continue;
        }
        let name = dom.name[i].as_str();
        if name == "TITLE" && usize::try_from(dom.parent[i]).ok() == Some(svg) {
            let all: Vec<&str> = dom.children[i]
                .iter()
                .filter(|&&c| dom.kind[c] == 3)
                .map(|&c| dom.value[c].as_str())
                .collect();
            all.hash(&mut hasher);
            if title.is_empty() {
                title = clean(&all.join(" "));
            }
            continue;
        }
        let in_text = in_text || name == "TEXT";
        for &child in dom.children[i].iter().rev() {
            stack.push((child, in_text));
        }
    }
    (hasher.finish(), clean(&words.join(" ")), title)
}

/// A picture's alt text without a credit its figure draws apart from it
/// (an agency's name laid over the picture's corner) and the alt text
/// repeats first or last: "Agency Women in the crowd…" reads "Women in the
/// crowd…", and the credit is read once, where the page puts it. Only text
/// of the same figure (up to three ancestors) that is not its caption, and
/// only whole words at either end.
fn without_credit(dom: &Dom, i: usize, alt: String) -> (String, String) {
    let mut at = i;
    for _ in 0..3 {
        let Some(parent) = usize::try_from(dom.parent[at])
            .ok()
            .filter(|&p| p < dom.name.len())
        else {
            return (alt, String::new());
        };
        if dom.name[parent] == "FIGURE" {
            let captions: Vec<usize> = dom
                .descendants(parent)
                .into_iter()
                .filter(|&d| dom.name[d] == "FIGCAPTION")
                .flat_map(|d| dom.descendants(d))
                .collect();
            for t in dom.descendants(parent) {
                if dom.kind[t] != 3 || !dom.shows(t) || dom.concealed[t] || captions.contains(&t) {
                    continue;
                }
                let Some(credit) = dom.text[t].as_deref().map(clean) else {
                    continue;
                };
                if credit.is_empty() || credit.chars().count() * 2 > alt.chars().count() {
                    continue;
                }
                if let Some(rest) = alt.strip_prefix(credit.as_str())
                    && rest.starts_with(' ')
                {
                    return (rest.trim_start().to_string(), credit);
                }
                if let Some(rest) = alt.strip_suffix(credit.as_str())
                    && rest.ends_with(' ')
                {
                    return (rest.trim_end().to_string(), credit);
                }
            }
            return (alt, String::new());
        }
        at = parent;
    }
    (alt, String::new())
}

/// Whether the figure a picture is in (up to three ancestors) has a
/// caption the page shows, with words in it.
fn figure_caption(dom: &Dom, i: usize) -> bool {
    let mut at = i;
    for _ in 0..3 {
        let Some(parent) = usize::try_from(dom.parent[at])
            .ok()
            .filter(|&p| p < dom.name.len())
        else {
            return false;
        };
        if dom.name[parent] == "FIGURE" {
            return dom
                .descendants(parent)
                .into_iter()
                .filter(|&d| dom.name[d] == "FIGCAPTION" && dom.shows(d) && !dom.concealed[d])
                .any(|d| {
                    dom.descendants(d).into_iter().any(|t| {
                        dom.kind[t] == 3
                            && dom.shows(t)
                            && !dom.concealed[t]
                            && dom.text[t].as_deref().is_some_and(|x| !x.trim().is_empty())
                    })
                });
        }
        at = parent;
    }
    false
}

/// Whether a source figure caption (up to three ancestors) supplies all
/// of the alternative text. Mere proximity or a partial title is insufficient.
fn captioned(dom: &Dom, i: usize, alt: &str) -> bool {
    let normalize = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let alt = normalize(alt);
    if alt.is_empty() {
        return false;
    }
    let mut at = i;
    for _ in 0..3 {
        let Some(parent) = usize::try_from(dom.parent[at])
            .ok()
            .filter(|&p| p < dom.name.len())
        else {
            return false;
        };
        if dom.name[parent] == "FIGURE" {
            return dom
                .descendants(parent)
                .into_iter()
                .filter(|&d| dom.name[d] == "FIGCAPTION" && dom.shows(d) && !dom.concealed[d])
                .any(|d| {
                    // Compare what the text walker can show, not raw DOM text
                    // hidden in a descendant. Missing rendered text is uncertain:
                    // keep the image's alternative instead of assuming equivalence.
                    let text: Option<String> = dom
                        .descendants(d)
                        .into_iter()
                        .filter(|&t| dom.kind[t] == 3 && dom.shows(t) && !dom.concealed[t])
                        .map(|t| dom.text[t].as_deref().map(clean_inline))
                        .collect();
                    text.is_some_and(|text| normalize(&text) == alt)
                });
        }
        at = parent;
    }
    false
}

/// The accessibility tree's nodes, by DOM node.
struct Ax<'a> {
    by_node: HashMap<i64, &'a Value>,
}

impl<'a> Ax<'a> {
    fn parse(ax: &'a Value) -> Ax<'a> {
        let mut by_node = HashMap::new();
        for node in ax["nodes"].as_array().into_iter().flatten() {
            if node["ignored"].as_bool() == Some(true) {
                continue;
            }
            if let Some(id) = node["backendDOMNodeId"].as_i64() {
                by_node.entry(id).or_insert(node);
            }
        }
        Ax { by_node }
    }

    fn get(&self, node: i64) -> Option<&'a Value> {
        self.by_node.get(&node).copied()
    }

    fn role(&self, node: i64) -> Option<Role> {
        self.get(node)
            .and_then(|n| n["role"]["value"].as_str())
            .and_then(Role::from_ax)
    }
}

fn property<'v>(node: &'v Value, name: &str) -> Option<&'v Value> {
    node["properties"]
        .as_array()?
        .iter()
        .find(|p| p["name"] == name)
        .map(|p| &p["value"]["value"])
}

fn ax_string(node: &Value, key: &str) -> Option<String> {
    let text = match &node[key]["value"] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    Some(clean(&text))
}

fn number(text: Option<&str>) -> Option<f64> {
    text.and_then(|t| t.trim().parse::<f64>().ok())
        .filter(|n| n.is_finite())
}

fn hash<T: Hash>(value: &T) -> u64 {
    let mut hasher = DefaultHasher::new();
    value.hash(&mut hasher);
    hasher.finish()
}

fn union(a: Option<Rect>, b: Rect) -> Rect {
    match a {
        None => b,
        Some(a) => {
            let x = a.x.min(b.x);
            let y = a.y.min(b.y);
            Rect::new(
                x,
                y,
                a.right().max(b.right()) - x,
                a.bottom().max(b.bottom()) - y,
            )
        }
    }
}

/// What the walk carries down the tree.
/// What holds an icon ([`Page::word_icons`]): a control, or a heading.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Holder {
    Control(usize),
    Heading(NodeId),
}

#[derive(Clone, Debug)]
struct Context {
    kind: BlockKind,
    frame: Rect,
    node: NodeId,
    bold: bool,
    italic: bool,
    code: bool,
    pre: bool,
    quote: u8,
    depth: u8,
    control: Option<usize>,
    /// Inside a label of a control, or a control: its text is the
    /// control's name, not text of its own.
    silent: bool,
    /// The landmark it is in: an index into [`Page::regions`].
    region: Option<usize>,
    /// Hidden from assistive technology by an ancestor.
    aria_hidden: bool,
    /// Inside a link with nothing else to show: its visually hidden text
    /// is its name, and is read.
    name_only: bool,
    /// Inside one of a pair of [screen-reader twins](Twin): the spoken
    /// one's visually hidden text is read, marked so.
    twin: Option<Twin>,
}

/// Tags whose content is never page text.
const SKIPPED: &[&str] = &[
    "HEAD", "SCRIPT", "STYLE", "TEMPLATE", "NOSCRIPT", "TITLE", "META", "LINK", "OPTION",
    "OPTGROUP", "DATALIST",
];

struct Walker<'a> {
    source: Option<Extraction>,
    dom: &'a Dom,
    ax: &'a Ax<'a>,
    page: Page,
    runs: Vec<Run>,
    rect: Option<Rect>,
    /// The box of the last text in [`runs`](Self::runs).
    last: Option<Rect>,
    /// Whether that box is a text's own (not a pseudo-element's, which
    /// may be wider than its text), and the cells its text takes.
    last_text: (bool, usize),
    /// Inside a table cell whose text keeps its spaces: the cell's left
    /// edge, which its texts' places on their line are counted from.
    kept_origin: Option<f64>,
    /// A box in the line just ended: the next text keeps a space from it.
    gap: bool,
    /// The boxes that say they hold the page's content: their blocks
    /// (first, end) and whether one is the main part (else an article).
    contents: Vec<(usize, usize, bool)>,
    marker: Option<String>,
    by_node: HashMap<NodeId, usize>,
    revisions: &'a mut Revisions,
    /// Scroll boxes the page appends entries to: live logs too.
    appended: &'a HashSet<NodeId>,
    /// Each drawing with no name, of icon size, that is inside a control:
    /// its index in the page's media, and the control's.
    icons: Vec<(usize, Holder)>,
}

impl Walker<'_> {
    /// Where the text gathered so far ends: how many runs, and the bytes
    /// of the last.
    fn mark(&self) -> (usize, usize) {
        (
            self.runs.len(),
            self.runs.last().map_or(0, |r| r.text.len()),
        )
    }

    /// The text added since `mark` was taken is a box in the line: when it
    /// is three characters or more, a space goes in front of it unless
    /// there is one, and whether it was is returned (then one goes after
    /// it too, [`Walker::gap`]).
    fn apart(&mut self, mark: (usize, usize)) -> bool {
        let (count, bytes) = mark;
        // A block inside the box ended the text gathered before it (the
        // runs were flushed into a block, and what is here now is new):
        // nothing in this line to keep apart from.
        if self.runs.len() < count
            || count
                .checked_sub(1)
                .and_then(|last| self.runs.get(last))
                .is_some_and(|r| r.text.len() < bytes || !r.text.is_char_boundary(bytes))
        {
            return false;
        }
        // Where the added text starts: in the run that was last, or in
        // the first run after it.
        let (run, at) = match count.checked_sub(1) {
            Some(last) if self.runs[last].text.len() > bytes => (last, bytes),
            _ => (count, 0),
        };
        let Some(first) = self.runs.get(run) else {
            return false;
        };
        let added: usize = first.text[at..].chars().count()
            + self.runs[run + 1..]
                .iter()
                .map(|r| r.text.chars().count())
                .sum::<usize>();
        let words: String = std::iter::once(&first.text[at..])
            .chain(self.runs[run + 1..].iter().map(|r| r.text.as_str()))
            .collect();
        if added < 3 || words.trim().chars().count() < 3 {
            return false;
        }
        let added_text = first.text[at..].to_string();
        let ends = if at > 0 {
            first.text[..at].ends_with(char::is_whitespace) || tight(&first.text[..at], &added_text)
        } else {
            run.checked_sub(1)
                .and_then(|r| self.runs.get(r))
                .is_none_or(|r| {
                    r.text.is_empty()
                        || r.text.ends_with(char::is_whitespace)
                        || tight(&r.text, &added_text)
                })
        };
        if !ends && !first.text[at..].starts_with(char::is_whitespace) {
            let index = self.runs[run].text[..at].chars().count();
            self.runs[run].text.insert(at, ' ');
            if let Some(source) = &mut self.source
                && let Some(origins) = source.runs.get_mut(run)
            {
                origins.insert(index.min(origins.len()), None);
            }
        }
        true
    }

    fn push(&mut self, run: Run, rect: Option<Rect>, node: usize) {
        // After a box in the line, a space (see [`Walker::apart`]).
        // Text that keeps its spaces has all it needs: none is added for
        // a gap in Chrome's pixels (a code view's coloured spans, each a
        // box of its own).
        let pre = self.dom.style(node, 7).starts_with("pre");
        if std::mem::take(&mut self.gap)
            && !pre
            && !run.text.starts_with(char::is_whitespace)
            && !run.text.is_empty()
            && self.runs.last().is_some_and(|r| {
                !r.text.is_empty()
                    && !r.text.ends_with(char::is_whitespace)
                    && !tight(&r.text, &run.text)
            })
        {
            self.runs.push(Run::plain(" "));
            if let Some(source) = &mut self.source {
                source.runs.push(vec![None]);
            }
        }
        // A box with no area (Chrome gives some text, an empty inline or
        // an icon's pseudo-element one at the page's origin) says nothing
        // about where the text is: in the union it would stretch the block
        // to the top of the page, and the projection would draw it there.
        let rect = rect.filter(|r| r.width > 0.0 || r.height > 0.0);
        if let Some(rect) = rect {
            // Two boxes on one line with a gap between them (flex items,
            // links spaced by margins) keep a space between their texts.
            if let Some(last) = self.last {
                let one_line = rect.y < last.bottom() - 2.0 && last.y < rect.bottom() - 2.0;
                let ends = self.runs.last().is_none_or(|r| {
                    r.text.ends_with(char::is_whitespace) || tight(&r.text, &run.text)
                });
                if one_line
                    && !pre
                    && rect.x - last.right() >= GAP
                    && !ends
                    && !run.text.starts_with(char::is_whitespace)
                {
                    self.runs.push(Run::plain(" "));
                    if let Some(source) = &mut self.source {
                        source.runs.push(vec![None]);
                    }
                }
                // In a cell whose text keeps its spaces, a text is where
                // Chrome put it on its line: after a `+` set in the
                // cell's padding (a box of its own, or one wider than its
                // sign), the code starts in the column it has on a line
                // with no sign.
                if let Some(origin) = self.kept_origin
                    && one_line
                    && keeps_spaces(self.dom.style(node, 7))
                    && (!self.last_text.0 || rect.x - last.right() >= GAP)
                    && !run.text.is_empty()
                    && self.runs.last().is_some_and(|r| !r.text.ends_with('\n'))
                {
                    let column = |x: f64| ((x - origin) / SPACE_PX).round();
                    let room = column(rect.x) - column(last.x) - self.last_text.1 as f64;
                    if room >= 1.0 {
                        let room = (room as usize).min(MAX_OFFSET_SPACES);
                        self.runs.push(Run::plain("\u{a0}".repeat(room)));
                        if let Some(source) = &mut self.source {
                            source.runs.push(vec![None; room]);
                        }
                    }
                }
            }
            self.last = Some(rect);
            self.last_text = (self.dom.kind[node] == 3, run.text.chars().count());
            self.rect = Some(union(self.rect, rect));
        }
        match self.runs.last_mut() {
            Some(last)
                if last.bold == run.bold
                    && last.italic == run.italic
                    && last.code == run.code
                    && last.control == run.control
                    && last.color == run.color
                    && last.twin == run.twin
                    && last.picture.is_none()
                    && run.picture.is_none() =>
            {
                last.text.push_str(&run.text);
                if let Some(source) = &mut self.source {
                    source
                        .runs
                        .last_mut()
                        .unwrap()
                        .extend(run.text.chars().map(|_| Some(node)));
                }
            }
            _ => {
                if let Some(source) = &mut self.source {
                    source
                        .runs
                        .push(run.text.chars().map(|_| Some(node)).collect());
                }
                self.runs.push(run);
            }
        }
    }

    /// End the line being gathered, unless it is empty or ended: a block
    /// inside text a block cannot break (a link's).
    fn break_line(&mut self, i: usize) {
        let open = self
            .runs
            .iter()
            .rev()
            .find(|r| !r.text.trim_matches(' ').is_empty())
            .is_some_and(|r| !r.text.trim_end_matches(' ').ends_with('\n'));
        if open {
            self.push(Run::plain("\n"), None, i);
        }
    }

    /// End the block being gathered, as `context` says what it is.
    fn flush(&mut self, context: &Context) {
        let mut runs = std::mem::take(&mut self.runs);
        let mut origins = self.source.as_mut().map(|s| std::mem::take(&mut s.runs));
        let rect = self.rect.take();
        self.last = None;
        self.gap = false;
        if !context.pre {
            tidy_origins(&mut runs, origins.as_mut());
        }
        if runs.iter().all(|r| r.text.trim().is_empty()) {
            return;
        }
        if self.page.blocks.len() >= MAX_BLOCKS {
            self.page.truncated = true;
            return;
        }
        let kind = match &context.kind {
            BlockKind::ListItem { depth, .. } => BlockKind::ListItem {
                depth: *depth,
                marker: self.marker.take().unwrap_or_default(),
            },
            other => other.clone(),
        };
        let rect = rect.unwrap_or(context.frame);
        if let (Some(source), Some(origins)) = (&mut self.source, origins) {
            source.blocks.insert(self.page.blocks.len(), origins);
        }
        self.page.blocks.push(Block {
            kind,
            runs,
            quote: context.quote,
            rect,
            frame: context.frame,
            node: context.node,
            region: context.region,
            stack: Stack::default(),
        });
    }

    fn block(&mut self, kind: BlockKind, i: usize, context: &Context) {
        let rect = self.dom.rect(i).unwrap_or_default();
        self.page.blocks.push(Block {
            kind,
            runs: Vec::new(),
            quote: context.quote,
            rect,
            frame: rect,
            node: self.dom.backend[i],
            region: context.region,
            stack: Stack::default(),
        });
    }

    fn walk(&mut self, i: usize, context: &Context) {
        let dom = self.dom;
        if dom.overflow_clipped[i] && editor_box(dom, i).is_none() {
            // A clipped ancestor is not a subtree veil. Keep looking for
            // escaping descendants, including their original source links.
            let link_with_content = dom.is_element(i)
                && self.ax.role(dom.backend[i]).or_else(|| dom_role(dom, i)) == Some(Role::Link)
                && visible_footprint(dom, i).is_some();
            if !link_with_content {
                for &child in &dom.children[i] {
                    self.walk(child, context);
                }
                return;
            }
        }
        match dom.kind[i] {
            3 => {
                if context.silent
                    || !dom.shows(i)
                    || dom.concealed[i] && !context.name_only && context.twin != Some(Twin::Spoken)
                {
                    return;
                }
                let Some(text) = dom.text[i].clone() else {
                    return;
                };
                let pre = context.pre || dom.style(i, 7).starts_with("pre");
                let text = if pre {
                    clean_pre(&text)
                } else {
                    clean_inline(&text)
                };
                // Outside a block of code, text that keeps its spaces (a
                // diff's line in a table cell) holds the ones that place
                // its words: they are not collapsed with a paragraph's.
                let text = if !context.pre && keeps_spaces(dom.style(i, 7)) {
                    let line_start = self
                        .runs
                        .iter()
                        .rev()
                        .find(|r| !r.text.is_empty())
                        .is_none_or(|r| r.text.ends_with('\n'));
                    hold_spaces(&text, line_start, context.code)
                } else {
                    text
                };
                if text.is_empty() {
                    return;
                }
                let weight = dom.style(i, 4).parse::<u32>().unwrap_or(400);
                let color = dom.style(i, 2);
                let run = Run {
                    text: truncate(&text, MAX_TEXT),
                    bold: context.bold || weight >= 600,
                    italic: context.italic || matches!(dom.style(i, 5), "italic" | "oblique"),
                    code: context.code,
                    control: context.control,
                    // The page's own colour, as CSS (a link's too): the
                    // layout's page-colors rule decides what of it shows.
                    color: (!color.is_empty()).then(|| truncate(&clean(color), 64)),
                    picture: None,
                    twin: context.twin,
                };
                // Words for screen readers only are not always where
                // their box is (clipped to a pixel, often off at the
                // page's edge): a box outside the block's says nothing of
                // where the line is.
                let frame = context.frame;
                let rect = dom.rect(i).filter(|r| {
                    !dom.concealed[i]
                        || (frame.width > 0.0
                            && r.x >= frame.x - 1.0
                            && r.right() <= frame.right() + 1.0
                            && r.y >= frame.y - 1.0
                            && r.bottom() <= frame.bottom() + 1.0)
                });
                self.push(run, rect, i);
            }
            1 => self.element(i, context),
            // The document, shadow roots, and anything else with children.
            _ => {
                for &child in &dom.children[i] {
                    self.walk(child, context);
                }
            }
        }
    }

    fn element(&mut self, i: usize, context: &Context) {
        let dom = self.dom;
        let name = dom.name[i].as_str();
        if SKIPPED.contains(&name) {
            return;
        }
        if name == "::MARKER" {
            if let Some(text) = &dom.text[i] {
                self.marker = Some(clean(text));
            }
            return;
        }
        // Words the page's style sheet adds before or after a box's own
        // (`content: attr(data-line-number)`, a diff line's `+`): shown as
        // text is, an icon font's private glyphs left out.
        if matches!(name, "::BEFORE" | "::AFTER") {
            if context.silent || !dom.shows(i) || dom.concealed[i] {
                return;
            }
            let Some(text) = dom.text[i].as_deref() else {
                return;
            };
            let text: String = text.chars().filter(|&c| !private_glyph(c)).collect();
            let pre = context.pre || dom.style(i, 7).starts_with("pre");
            let text = if pre {
                clean_pre(&text)
            } else {
                clean_inline(&text)
            };
            if text.trim().is_empty() {
                return;
            }
            let color = dom.style(i, 2);
            let weight = dom.style(i, 4).parse::<u32>().unwrap_or(400);
            let run = Run {
                text: truncate(&text, MAX_TEXT),
                bold: context.bold || weight >= 600,
                italic: context.italic,
                code: context.code,
                control: context.control,
                color: (!color.is_empty()).then(|| truncate(&clean(color), 64)),
                picture: None,
                twin: context.twin,
            };
            self.push(run, dom.rect(i), i);
            return;
        }
        if name.starts_with("::") {
            return;
        }
        if name == "BR" {
            if !context.silent {
                self.push(
                    Run {
                        text: "\n".into(),
                        control: context.control,
                        ..Run::default()
                    },
                    None,
                    i,
                );
            }
            return;
        }
        // A text box's placeholder the page draws itself, over the box
        // (a rich editor's "Send a message"): the box's face says it.
        if placeholder_of_sibling_box(dom, i) {
            return;
        }
        let backend = dom.backend[i];
        let laid_out = dom.layout[i].is_some();
        // Media regions.
        let media = match name {
            "IMG" => Some(MediaKind::Image),
            "VIDEO" => Some(MediaKind::Video),
            "AUDIO" => Some(MediaKind::Audio),
            "CANVAS" => Some(MediaKind::Canvas),
            "SVG" => Some(MediaKind::Svg),
            "IFRAME" | "FRAME" | "OBJECT" | "EMBED" => Some(MediaKind::Frame),
            _ => None,
        };
        if let Some(kind) = media {
            // A floated picture (a mascot at a page's right) is a float
            // as a floated box is: the text after it runs beside it.
            self.float(dom, i, laid_out);
            if kind == MediaKind::Image
                && let Some(rect) = pending_box(dom, i)
            {
                self.pending(i, rect, context);
            } else if laid_out
                && dom.shows(i)
                && !dom.concealed[i]
                && !context.silent
                && let Some(word) = self.counted_word(i, kind)
            {
                // An icon before a count, in a link named for both (`277
                // forks in …`): the word the icon stands for, in the
                // link's line. The count alone says nothing.
                self.push(
                    Run {
                        text: format!("{word} "),
                        bold: context.bold,
                        italic: context.italic,
                        code: context.code,
                        control: context.control,
                        twin: context.twin,
                        ..Run::default()
                    },
                    dom.rect(i),
                    i,
                );
            } else if laid_out && dom.shows(i) && !dom.concealed[i] {
                let index = self.page.media.len();
                self.media(i, kind, context);
                // A canvas or a drawing given a meter's or a progress
                // bar's role, or a drawing named as a rating, is an
                // indicator too.
                if let Some(indicator) = self.indicator_kind(i) {
                    self.indicator(i, indicator, Some(index), context);
                }
            }
            return;
        }
        if laid_out
            && dom.shows(i)
            && !context.silent
            && let Some(kind) = self.log_kind(i)
        {
            self.flush(context);
            self.log(i, kind, context);
            return;
        }
        if laid_out
            && dom.shows(i)
            && !dom.concealed[i]
            && let Some(kind) = self.indicator_kind(i)
        {
            self.indicator(i, kind, None, context);
            return;
        }
        // A CSS background picture on a box with no text of its own (a
        // thumbnail, an avatar, a banner): a picture region, under what
        // the box holds. A box with text keeps its text instead.
        if laid_out && dom.shows(i) && background_picture(dom, i).is_some() {
            self.media(i, MediaKind::Image, context);
        }
        self.float(dom, i, laid_out);
        // Controls: an interactive role in the AX tree, or a form element,
        // or the box a rich text editor is typed in (its AX role is
        // `generic`).
        let role = self
            .ax
            .role(backend)
            .or_else(|| dom_role(dom, i))
            .or_else(|| editable_root(dom, i).then_some(Role::TextBox))
            .and_then(|role| settle_role(dom, i, role));
        // A text box an editor keeps out of sight, typed in through it:
        // offered where the editor is ([`editor_box`]).
        let editor = role
            .as_ref()
            .filter(|r| r.is_text())
            .and_then(|_| editor_box(dom, i));
        // Past the controls' limit, an element is read as what it holds.
        if let Some(role) = role.filter(|_| self.room_for_control(backend)) {
            if let Some(rect) = editor {
                let index = self.control(i, role);
                self.page.controls[index].rect = rect;
                if context.silent && context.control.is_some() {
                    return;
                }
                self.flush(context);
                self.block(BlockKind::Control(index), i, context);
                if let Some(block) = self.page.blocks.last_mut() {
                    block.rect = rect;
                    block.frame = rect;
                }
                return;
            }
            // Transparent until hovered: on the page's lists, not drawn.
            if laid_out
                && dom.faded[i]
                && !dom.veiled[i]
                && !matches!(dom.style(i, 1), "hidden" | "collapse")
            {
                let index = self.control(i, role);
                self.page.controls[index].hover_only = true;
                return;
            }
            let footprint = ((!laid_out || dom.overflow_clipped[i]) && role == Role::Link)
                .then(|| visible_footprint(dom, i))
                .flatten();
            if !laid_out && footprint.is_none()
                || !dom.shows(i) && role != Role::Link
                || dom.concealed[i]
            {
                return;
            }
            let index = self.control(i, role.clone());
            if role == Role::Link {
                if let Some(rect) = footprint {
                    self.page.controls[index].rect = rect;
                }
                let inner = Context {
                    control: Some(index),
                    name_only: !shows_anything(dom, i),
                    ..context.clone()
                };
                // A link laid out as a block starts a line of its own and
                // ends it, as a browser draws it: a sidebar's links one
                // under another, not run together (`SyntaxExamplesNotes`).
                // Its text stays in the block it is in. A flex or grid
                // item is a block too, side by side with the others: not.
                // (Not a flex box that stacks its items in a column, one
                // under another as Chrome laid them out: a lead's channel
                // name over its category, which ran together.)
                let display = dom.style(i, 0);
                let in_row = usize::try_from(dom.parent[i]).is_ok_and(|p| {
                    matches!(
                        dom.style(p, 0),
                        "flex" | "inline-flex" | "grid" | "inline-grid"
                    ) && !stacked(dom, p, i)
                });
                let block = laid_out
                    && !in_row
                    && !display.is_empty()
                    && !display.starts_with("inline")
                    && !matches!(display, "contents" | "none");
                if block {
                    self.break_line(i);
                }
                for &child in &dom.children[i] {
                    self.walk(child, &inner);
                }
                if block {
                    self.break_line(i);
                }
                return;
            }
            if context.silent && context.control.is_some() {
                return;
            }
            // A read-only text box in transparent ink over the page's own
            // text (a code view's textarea, for the caret and the
            // selection, over its coloured lines) shows nothing of its
            // own: the text under it is what is read. It stays a control.
            if role.is_text()
                && clear_ink(dom.style(i, 2))
                && (dom.attr(i, "readonly").is_some()
                    || dom.attr(i, "aria-readonly").is_some_and(|v| v == "true"))
            {
                return;
            }
            // A control inside a block's text ends that text, and stands
            // as a block of its own.
            self.flush(context);
            self.block(BlockKind::Control(index), i, context);
            return;
        }
        if name == "TABLE" && dom.style(i, 0).starts_with("table") && !layout_table(dom, i) {
            self.flush(context);
            if let Some(table) = self.table(i, context) {
                let rect = dom.rect(i).unwrap_or_default();
                self.page.blocks.push(Block {
                    kind: BlockKind::Table(table),
                    runs: Vec::new(),
                    quote: context.quote,
                    rect,
                    frame: rect,
                    node: backend,
                    region: context.region,
                    stack: Stack::default(),
                });
            }
            return;
        }
        let mut inner = context.clone();
        if let Some(twin) = dom.twins.get(&i) {
            inner.twin = Some(twin.0);
        }
        let role_attr = dom.attr(i, "role").unwrap_or_default().to_ascii_lowercase();
        if dom
            .attr(i, "aria-hidden")
            .is_some_and(|v| v.eq_ignore_ascii_case("true"))
        {
            inner.aria_hidden = true;
        }
        // Landmarks: the outermost navigation or complementary one.
        if laid_out && context.region.is_none() {
            let ax_role = self
                .ax
                .get(backend)
                .and_then(|n| n["role"]["value"].as_str())
                .unwrap_or_default();
            let kind = match (name, role_attr.as_str(), ax_role) {
                (_, "navigation", _) | (_, _, "navigation") | ("NAV", "", _) => {
                    Some(RegionKind::Navigation)
                }
                (_, "complementary", _) | (_, _, "complementary") | ("ASIDE", "", _) => {
                    Some(RegionKind::Complementary)
                }
                _ => None,
            };
            if let Some(kind) = kind {
                inner.region = Some(self.page.regions.len());
                self.page.regions.push(Region {
                    node: backend,
                    kind,
                    rect: dom.rect(i).unwrap_or_default(),
                    label: self.label(i),
                    collapsible: true,
                });
            }
        }
        // Reflow an actual source container, never nearby independent boxes.
        // A nonwrapping flex row qualifies only for two named source sections,
        // one containing video and the other a live log. This establishes layout
        // containment, not a shared playback/chat state or application meaning.
        let display = dom.style(i, 0);
        let paired_sections = if laid_out && matches!(display, "flex" | "inline-flex") {
            let panes: Vec<_> = dom.children[i]
                .iter()
                .copied()
                .filter(|&c| {
                    dom.is_element(c) && dom.shows(c) && dom.rect(c).is_some_and(|r| !r.is_empty())
                })
                .collect();
            let named_section = |c| {
                (dom.name[c] == "SECTION" || dom.attr(c, "role") == Some("region"))
                    && ["aria-label", "aria-labelledby"]
                        .iter()
                        .any(|a| dom.attr(c, a).is_some_and(|v| !v.trim().is_empty()))
                    && !self.label(c).is_empty()
            };
            let contains = |c, video| {
                dom.descendants(c).into_iter().any(|d| {
                    if video {
                        dom.name[d] == "VIDEO"
                    } else {
                        self.log_kind(d).is_some()
                    }
                })
            };
            panes.len() == 2
                && panes.iter().all(|&c| named_section(c))
                && ((contains(panes[0], true)
                    && !contains(panes[0], false)
                    && contains(panes[1], false)
                    && !contains(panes[1], true))
                    || (contains(panes[1], true)
                        && !contains(panes[1], false)
                        && contains(panes[0], false)
                        && !contains(panes[0], true)))
        } else {
            false
        };
        // Grids, wrapping flex rows, and the explicit two-pane source layout.
        if laid_out
            && (matches!(display, "grid" | "inline-grid")
                || (matches!(display, "flex" | "inline-flex") && dom.style(i, 11) == "wrap")
                || paired_sections)
        {
            let items: Vec<Rect> = dom.children[i]
                .iter()
                .filter(|&&c| dom.is_element(c) && dom.shows(c))
                .filter_map(|&c| dom.rect(c))
                .filter(|r| !r.is_empty())
                .collect();
            if items.len() >= 2 {
                self.page.grids.push(Grid {
                    node: backend,
                    rect: dom.rect(i).unwrap_or_default(),
                    items,
                });
            }
        }
        if laid_out && let Some(shelf) = self.shelf(i) {
            self.page.shelves.push(shelf);
        }
        match name {
            "B" | "STRONG" => inner.bold = true,
            "I" | "EM" | "CITE" | "DFN" => inner.italic = true,
            "CODE" | "KBD" | "SAMP" | "TT" => inner.code = true,
            "LABEL" => {
                // It names what it labels, which shows the name: a
                // control, a meter or a progress bar that is drawn. A
                // `for` that points at anything else, or at nothing, or
                // at a control that is not drawn (a custom check box's
                // transparent input), leaves it the text it is.
                let labels_a_control = match dom.attr(i, "for") {
                    Some(id) => dom
                        .ids
                        .get(id.trim())
                        .is_some_and(|&t| self.labelable(t) && !dom.concealed[t]),
                    None => dom.descendants(i).into_iter().any(|d| {
                        dom.is_element(d) && dom_role(dom, d).is_some() && !dom.concealed[d]
                    }),
                };
                if labels_a_control {
                    inner.silent = true;
                }
            }
            _ => {}
        }
        let is_block = laid_out
            && !display.is_empty()
            && !display.starts_with("inline")
            && display != "contents"
            && display != "none";
        let heading = match name {
            "H1" => Some(1),
            "H2" => Some(2),
            "H3" => Some(3),
            "H4" => Some(4),
            "H5" => Some(5),
            "H6" => Some(6),
            _ => None,
        }
        .or_else(|| {
            let node = self.ax.get(backend)?;
            (node["role"]["value"] == "heading")
                .then(|| property(node, "level").and_then(Value::as_u64).unwrap_or(2) as u8)
        });
        // A chip in a row of chips (a facts row's spans, a pill) is a box in
        // the line, as Chrome shows it: one line of words, not a block each.
        let chip = is_block
            && heading.is_none()
            && usize::try_from(dom.parent[i]).is_ok_and(|p| chip_row(dom, p));
        // Words for screen readers only, hidden in a box of a pixel (a
        // tab's count, " (9)"), are read in the line they are in, as a
        // screen reader reads them: not a block of their own, placed apart.
        // (Beside words of its parent's that show, inside its parent's
        // box: a box for screen readers elsewhere, a skip link or a
        // menu's hidden label, stays apart.)
        let whisper = is_block
            && dom.veiled[i]
            && !dom.faded[i]
            && heading.is_none()
            && usize::try_from(dom.parent[i]).is_ok_and(|p| {
                let inside = match (dom.rect(i), dom.rect(p)) {
                    (Some(r), Some(outer)) => {
                        r.x >= outer.x - 1.0
                            && r.right() <= outer.right() + 1.0
                            && r.y >= outer.y - 1.0
                            && r.bottom() <= outer.bottom() + 1.0
                    }
                    _ => false,
                };
                inside
                    && dom.children[p].iter().any(|&c| {
                        c != i
                            && dom.descendants(c).into_iter().chain([c]).any(|d| {
                                dom.kind[d] == 3
                                    && dom.shows(d)
                                    && !dom.concealed[d]
                                    && dom.text[d].as_deref().is_some_and(|t| !t.trim().is_empty())
                            })
                    })
            });
        let is_block = is_block && !chip && !whisper;
        if !is_block && heading.is_none() && !matches!(name, "LI" | "PRE" | "BLOCKQUOTE") {
            // A box in the line (`inline-block`: a headline's kicker, a
            // tag, a badge) stands apart from the words around it by its
            // margin or padding, with no space in the source: it keeps a
            // space on both sides, or `Ukraine war briefing` runs into the
            // headline after it. Not a letter or two (letters set one a
            // box, to animate them).
            let atomic = laid_out
                && (chip
                    || matches!(
                        dom.style(i, 0),
                        "inline-block" | "inline-flex" | "inline-grid"
                    ));
            let before = atomic.then(|| self.mark());
            // (A main part with no box of its own, `display: contents`,
            // still holds the page's content.)
            let content = match (name, role_attr.as_str()) {
                ("ARTICLE", _) | (_, "article") => Some(false),
                ("MAIN", _) | (_, "main") => Some(true),
                _ => None,
            };
            let from = self.page.blocks.len();
            for &child in &dom.children[i] {
                self.walk(child, &inner);
            }
            if let Some(main) = content {
                self.flush(&inner);
                if self.page.blocks.len() > from {
                    self.contents.push((from, self.page.blocks.len(), main));
                }
            }
            if let Some(before) = before
                && !inner.pre
                && !dom.style(i, 7).starts_with("pre")
                && self.apart(before)
            {
                self.gap = true;
            }
            return;
        }
        self.flush(context);
        inner.frame = dom.rect(i).unwrap_or(context.frame);
        inner.node = backend;
        inner.kind = match (heading, name) {
            (Some(level), _) => BlockKind::Heading(level),
            (None, "LI") => {
                inner.depth = context.depth.max(1);
                self.marker = None;
                BlockKind::ListItem {
                    depth: inner.depth,
                    marker: String::new(),
                }
            }
            (None, "PRE") => {
                inner.pre = true;
                inner.code = true;
                BlockKind::Code
            }
            // A box that keeps its text's spaces and lines, in a page that
            // does not (a code view's line, a `div` set `white-space:
            // pre`), is code too: its indent is kept, nothing added.
            _ if !context.pre && dom.style(i, 7) == "pre" && !matches!(name, "TEXTAREA") => {
                inner.pre = true;
                BlockKind::Code
            }
            (None, "UL" | "OL" | "MENU" | "DL") => {
                inner.depth = context.depth + 1;
                context.kind.clone()
            }
            (None, "BLOCKQUOTE") => {
                inner.quote = context.quote + 1;
                BlockKind::Paragraph
            }
            _ if matches!(context.kind, BlockKind::ListItem { .. }) => context.kind.clone(),
            _ if inner.pre => BlockKind::Code,
            _ => BlockKind::Paragraph,
        };
        if matches!(name, "UL" | "OL" | "MENU" | "DL") {
            inner.kind = BlockKind::Paragraph;
        }
        // A box inside code (a code view's line inside its row) spans the
        // code's width: its lines are cut there, not at its words' end.
        if context.pre && inner.kind == BlockKind::Code {
            let (outer, own) = (context.frame, inner.frame);
            let x = outer.x.min(own.x);
            inner.frame = Rect::new(x, own.y, outer.right().max(own.right()) - x, own.height);
        }
        // The page's main content, for the reader: what it says is its
        // article or its main part, by the blocks it holds.
        let content = match (name, role_attr.as_str()) {
            ("ARTICLE", _) | (_, "article") => Some(false),
            ("MAIN", _) | (_, "main") => Some(true),
            _ => None,
        };
        let from = self.page.blocks.len();
        for &child in &dom.children[i] {
            self.walk(child, &inner);
        }
        self.flush(&inner);
        if let Some(main) = content
            && self.page.blocks.len() > from
        {
            self.contents.push((from, self.page.blocks.len(), main));
        }
    }

    /// Whether a control on `backend` can be read: it was already, or the
    /// page has fewer than [`MAX_CONTROLS`]. Else the page is truncated.
    fn room_for_control(&mut self, backend: NodeId) -> bool {
        if self.by_node.contains_key(&backend) || self.page.controls.len() < MAX_CONTROLS {
            return true;
        }
        self.page.truncated = true;
        false
    }

    /// A float text runs beside: in the page's flow (not in a fixed or
    /// sticky box, where the bar's own layout holds), narrower than the
    /// box it floats in, and tall enough to have lines beside it.
    fn float(&mut self, dom: &Dom, i: usize, laid_out: bool) {
        if laid_out
            && dom.shows(i)
            && let side @ ("left" | "right") = dom.style(i, SNAPSHOT_FLOAT)
            && let Some(rect) = dom.rect(i).filter(|r| !r.is_empty())
            && rect.height >= MIN_FLOAT_HEIGHT
            && usize::try_from(dom.parent[i])
                .ok()
                .and_then(|p| dom.rect(p))
                .is_some_and(|parent| rect.width <= 0.7 * parent.width)
            && self.page.floats.len() < MAX_FLOATS
        {
            self.page.floats.push(Float {
                node: dom.backend[i],
                rect,
                right: side == "right",
            });
        }
    }

    fn media(&mut self, i: usize, kind: MediaKind, context: &Context) {
        if self.page.media.len() >= MAX_MEDIA {
            self.page.truncated = true;
            return;
        }
        let dom = self.dom;
        let backend = dom.backend[i];
        let alt = dom
            .attr(i, "alt")
            .map(clean)
            .filter(|a| !a.is_empty())
            .or_else(|| self.ax.get(backend).and_then(|n| ax_string(n, "name")))
            .or_else(|| dom.attr(i, "title").map(clean))
            .or_else(|| dom.attr(i, "aria-label").map(clean))
            .filter(|a| !script_value(a))
            .unwrap_or_default();
        // A drawing's own words: its `<text>`, and its `<title>` as its
        // name when it has no other (Chrome's AX tree gives it one).
        let (revision, text, title) = if kind == MediaKind::Svg {
            svg_content(dom, i)
        } else {
            (0, String::new(), String::new())
        };
        let alt = if alt.is_empty() && kind == MediaKind::Svg {
            if title.is_empty() {
                text.clone()
            } else {
                title
            }
        } else {
            alt
        };
        let alt = if alt.is_empty() {
            wrapper_name(dom, i).unwrap_or_default()
        } else {
            alt
        };
        let (alt, credit) = without_credit(dom, i, alt);
        let src = dom
            .source
            .get(&i)
            .map(String::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| dom.attr(i, "src").filter(|s| !s.trim().is_empty()))
            .map(str::to_string)
            .or_else(|| background_picture(dom, i))
            .filter(|s| !s.is_empty())
            .map(|s| clean(&crate::url::resolve(&dom.url, &s)))
            .unwrap_or_default();
        let poster = dom
            .attr(i, "poster")
            .filter(|_| kind == MediaKind::Video)
            .filter(|p| !p.trim().is_empty())
            .map(|p| clean(&crate::url::resolve(&dom.url, p)))
            .unwrap_or_default();
        let controls = dom.attr(i, "controls").is_some();
        self.flush(context);
        let index = self.page.media.len();
        let role = dom.attr(i, "role").unwrap_or_default().to_ascii_lowercase();
        let rect = dom.rect(i).unwrap_or_default();
        // A small drawing with no words drawn in it, in a link, a button
        // or a heading: an icon, decoration if what holds it has words of
        // its own. Its name (a `<title>`: "double quotation mark" before
        // a quoted headline) names the glyph, not the words beside it.
        if kind == MediaKind::Svg
            && text.is_empty()
            && rect.width <= crate::adapt::WORD_ICON_PX
            && rect.height <= crate::adapt::WORD_ICON_PX
        {
            match context.control {
                Some(control) if alt.is_empty() => {
                    self.icons.push((index, Holder::Control(control)))
                }
                None if matches!(context.kind, BlockKind::Heading(_)) => {
                    self.icons.push((index, Holder::Heading(context.node)));
                }
                _ => {}
            }
        }
        self.page.media.push(Media {
            node: backend,
            kind,
            rect: dom.rect(i).unwrap_or_default(),
            alt: truncate(&alt, 500),
            src: truncate(&src, 2000),
            still: None,
            picture: None,
            captioned: captioned(dom, i, &alt),
            figure_caption: figure_caption(dom, i),
            captured: false,
            credit: truncate(&credit, 200),
            playback: None,
            poster: truncate(&poster, 2000),
            controls,
            autoplay: dom.attr(i, "autoplay").is_some(),
            empty_alt: dom.attr(i, "alt").is_some_and(|a| a.trim().is_empty()),
            aria_hidden: context.aria_hidden
                || dom
                    .attr(i, "aria-hidden")
                    .is_some_and(|v| v.eq_ignore_ascii_case("true"))
                || matches!(role.as_str(), "presentation" | "none"),
            in_label: context.control.is_some()
                || context.silent
                || matches!(context.kind, BlockKind::Heading(_)),
            revision,
            text: truncate(&text, 500),
            pending: false,
            empty: false,
            painted: dom.painted.get(&i).copied(),
        });
        self.block(BlockKind::Media(index), i, context);
    }

    /// Whether the block just before indicator `i` says its label: a
    /// line of text of its own right over it whose words end the label,
    /// or are all of it (`Progress` over a bar the page names `Run
    /// progress`). The page shows that line and not the name, so the
    /// name beside the bar would say it twice.
    fn headed_by_the_block_before(&self, label: &str, i: usize) -> bool {
        let Some(block) = self.page.blocks.last() else {
            return false;
        };
        let Some(rect) = self.dom.rect(i) else {
            return false;
        };
        // Right over it: its bottom within two lines of the bar's top.
        let near = block.rect.bottom() <= rect.y + 1.0 && rect.y - block.rect.bottom() <= 40.0;
        let text = plain(&block.runs).trim().to_lowercase();
        let label = label.trim().to_lowercase();
        near && !text.is_empty()
            && !text.contains('\n')
            && (label == text
                || label
                    .strip_suffix(&text)
                    .is_some_and(|rest| rest.ends_with(char::is_whitespace)))
    }

    /// Whether a `<label for>` can name node `i`: a control, a meter or
    /// a progress bar.
    fn labelable(&self, i: usize) -> bool {
        let dom = self.dom;
        dom.is_element(i)
            && (dom_role(dom, i).is_some()
                || self.ax.role(dom.backend[i]).is_some()
                || matches!(dom.name[i].as_str(), "METER" | "PROGRESS")
                || matches!(
                    self.indicator_kind(i),
                    Some(IndicatorKind::Meter | IndicatorKind::Progress)
                ))
    }

    /// Whether node `i` is an [`Indicator`], and which kind (a progress
    /// with no value is told apart when it is read).
    fn indicator_kind(&self, i: usize) -> Option<IndicatorKind> {
        let dom = self.dom;
        match dom.name[i].as_str() {
            "METER" => return Some(IndicatorKind::Meter),
            "PROGRESS" => return Some(IndicatorKind::Progress),
            _ => {}
        }
        let role = dom
            .attr(i, "role")
            .and_then(|r| r.split_whitespace().next())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let ax_role = self
            .ax
            .get(dom.backend[i])
            .and_then(|n| n["role"]["value"].as_str())
            .unwrap_or_default();
        match (role.as_str(), ax_role) {
            ("progressbar", _) | (_, "progressbar" | "progressIndicator") => {
                Some(IndicatorKind::Progress)
            }
            ("meter", _) | (_, "meter") => Some(IndicatorKind::Meter),
            ("img" | "image", _) | ("", "img" | "image") if rating_of(&self.label(i)).is_some() => {
                Some(IndicatorKind::Rating)
            }
            _ => None,
        }
    }

    /// What a small drawing with no name stands for, when the link (or
    /// other box) that wraps it shows a short text beside it and is named
    /// for more than it shows: a count's icon, in a link that shows `277`
    /// and is named `277 forks in a/b` (its `aria-label`, the text its
    /// `aria-labelledby` points at, or its `title`). The one or two words
    /// of the name right after the shown text, without a trailing `in`,
    /// `of` and the like: `forks`, `pull requests`. `None` where the name
    /// does not start with the shown text, or the wrapper holds another
    /// picture.
    fn counted_word(&self, i: usize, kind: MediaKind) -> Option<String> {
        let dom = self.dom;
        let rect = dom.rect(i)?;
        if kind != MediaKind::Svg
            || rect.width > crate::adapt::WORD_ICON_PX
            || rect.height > crate::adapt::WORD_ICON_PX
            || ["aria-label", "title", "alt"]
                .iter()
                .any(|a| dom.attr(i, a).is_some_and(|v| !v.trim().is_empty()))
            || dom.children[i]
                .iter()
                .any(|&c| dom.name[c].eq_ignore_ascii_case("title"))
        {
            return None;
        }
        let picture = |n: usize| {
            dom.is_element(n)
                && matches!(
                    dom.name[n].to_ascii_lowercase().as_str(),
                    "img" | "svg" | "canvas"
                )
        };
        let mut at = i;
        for _ in 0..WRAPPERS {
            let parent = usize::try_from(*dom.parent.get(at)?).ok()?;
            let inside = dom.descendants(parent);
            if inside.iter().any(|&n| n != i && picture(n)) {
                return None;
            }
            let name = dom
                .attr(parent, "aria-label")
                .map(clean)
                .filter(|n| !n.is_empty())
                .or_else(|| {
                    dom.attr(parent, "aria-labelledby")
                        .map(|ids| self.text_of_ids(ids))
                        .filter(|n| !n.is_empty())
                })
                .or_else(|| {
                    dom.attr(parent, "title")
                        .map(clean)
                        .filter(|n| !n.is_empty())
                });
            let Some(name) = name else {
                at = parent;
                continue;
            };
            // The text the wrapper shows: short, and the name's start.
            let shown: String = inside
                .iter()
                .filter(|&&t| dom.kind[t] == 3 && dom.layout[t].is_some() && !dom.concealed[t])
                .map(|&t| dom.value[t].trim())
                .filter(|t| !t.is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if shown.is_empty() || shown.chars().count() > COUNT_CHARS {
                return None;
            }
            let rest = name
                .get(..shown.len())
                .filter(|start| start.eq_ignore_ascii_case(&shown))
                .and_then(|_| name.get(shown.len()..))?
                .strip_prefix(' ')?;
            let mut words: Vec<&str> = rest.split_whitespace().take(2).collect();
            while words.last().is_some_and(|w| {
                [
                    "in", "on", "of", "for", "at", "by", "to", "the", "a", "an", "and",
                ]
                .contains(&w.to_ascii_lowercase().as_str())
            }) {
                words.pop();
            }
            let word = words.join(" ");
            return (!word.is_empty()
                && word.chars().any(char::is_alphabetic)
                && word.chars().count() <= crate::adapt::ICON_NAME_CELLS)
                .then_some(word);
        }
        None
    }

    /// The text of the elements `ids` (space-separated) names, as
    /// `aria-labelledby` points at them.
    fn text_of_ids(&self, ids: &str) -> String {
        ids.split_whitespace()
            .filter_map(|id| self.dom.ids.get(id))
            .map(|&t| clean(&self.dom.raw_text(t)))
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Node `i`'s indicator, of `kind`, as a block; `media` is the region
    /// it also is.
    fn indicator(
        &mut self,
        i: usize,
        kind: IndicatorKind,
        media: Option<usize>,
        context: &Context,
    ) {
        let dom = self.dom;
        let backend = dom.backend[i];
        let ax = self.ax.get(backend);
        let ax_number = |prop: &str| {
            ax.and_then(|n| property(n, prop)).and_then(|v| {
                v.as_f64()
                    .or_else(|| v.as_str().and_then(|t| number(Some(t))))
            })
        };
        let ax_value = ax.and_then(|n| match &n["value"]["value"] {
            Value::Number(v) => v.as_f64(),
            Value::String(t) => number(Some(t)),
            _ => None,
        });
        let attr = |name: &str| number(dom.attr(i, name));
        let label = Some(self.label(i))
            .filter(|l| !l.is_empty())
            .or_else(|| {
                let id = dom.attr(i, "id")?;
                (0..dom.name.len())
                    .find(|&l| dom.name[l] == "LABEL" && dom.attr(l, "for") == Some(id))
                    .map(|l| clean(&dom.raw_text(l)))
                    .filter(|t| !t.is_empty())
            })
            .or_else(|| {
                dom.attr(i, "aria-labelledby")
                    .map(|ids| self.text_of_ids(ids))
                    .filter(|t| !t.is_empty())
            })
            .or_else(|| dom.attr(i, "title").map(clean))
            .map(|l| truncate(&l, 200))
            .unwrap_or_default();
        let (mut kind, value, min, max) = match (kind, dom.name[i].as_str()) {
            (IndicatorKind::Rating, _) => {
                let (value, scale) = rating_of(&label).unwrap_or((0.0, 5.0));
                (kind, Some(value), 0.0, scale)
            }
            // A meter's value is 0 when it says none.
            (_, "METER") => (
                kind,
                attr("value").or(ax_value).or(Some(0.0)),
                attr("min").unwrap_or(0.0),
                attr("max").unwrap_or(1.0),
            ),
            // A progress with no value is busy (indeterminate).
            (_, "PROGRESS") => (kind, attr("value"), 0.0, attr("max").unwrap_or(1.0)),
            _ => (
                kind,
                attr("aria-valuenow")
                    .or_else(|| ax_number("valuenow"))
                    .or(ax_value),
                attr("aria-valuemin")
                    .or_else(|| ax_number("valuemin"))
                    .unwrap_or(0.0),
                attr("aria-valuemax")
                    .or_else(|| ax_number("valuemax"))
                    .unwrap_or(100.0),
            ),
        };
        let max = if max < min { min } else { max };
        let value = value.map(|v| v.clamp(min, max));
        if kind == IndicatorKind::Progress && value.is_none() {
            kind = IndicatorKind::Busy;
        }
        if kind == IndicatorKind::Meter && value.is_none() {
            kind = IndicatorKind::Busy;
        }
        let text = dom
            .attr(i, "aria-valuetext")
            .map(clean)
            .or_else(|| {
                ax.and_then(|n| property(n, "valuetext"))
                    .and_then(Value::as_str)
                    .map(clean)
            })
            .or_else(|| {
                // What a styled box holds (a signal meter's glyphs); a
                // meter's or a progress's own content is fallback, never
                // shown, and a rating's is its picture.
                if matches!(dom.name[i].as_str(), "METER" | "PROGRESS")
                    || kind == IndicatorKind::Rating
                {
                    return None;
                }
                let text = clean(&dom.raw_text(i));
                (!text.trim().is_empty() && text.trim() != label).then(|| text.trim().to_string())
            })
            .filter(|t| !t.trim().is_empty())
            .map(|t| truncate(&t, 200));
        let bands = (dom.name[i] == "METER"
            && ["low", "high", "optimum"].iter().any(|a| attr(a).is_some()))
        .then(|| {
            let low = attr("low").unwrap_or(min).clamp(min, max);
            let high = attr("high").unwrap_or(max).clamp(low, max);
            let optimum = attr("optimum").unwrap_or((min + max) / 2.0).clamp(min, max);
            (low, high, optimum)
        });
        let before = plain(&self.runs).trim_end().to_lowercase();
        let label_in_text = !label.is_empty()
            && (before.ends_with(&label.to_lowercase())
                || (before.is_empty() && self.headed_by_the_block_before(&label, i)));
        let after_text = !before.is_empty() && !before.ends_with('\n');
        self.flush(context);
        let index = self.page.indicators.len();
        self.page.indicators.push(Indicator {
            node: backend,
            kind,
            label,
            value,
            min,
            max,
            text,
            rect: dom.rect(i).unwrap_or_default(),
            bands,
            media,
            label_in_text,
            after_text,
        });
        self.block(BlockKind::Indicator(index), i, context);
    }

    /// A placeholder for the `<img>` on node `i`, which has no picture yet,
    /// in `rect`: its alt text or title, else its link's.
    fn pending(&mut self, i: usize, rect: Rect, context: &Context) {
        let dom = self.dom;
        self.media(i, MediaKind::Image, context);
        let mut alt = self
            .page
            .media
            .last()
            .map(|m| m.alt.clone())
            .unwrap_or_default();
        if alt.is_empty() {
            let mut at = dom.parent[i];
            for _ in 0..6 {
                let Ok(p) = usize::try_from(at) else { break };
                if dom.name[p] == "A" {
                    alt = dom
                        .attr(p, "title")
                        .or_else(|| dom.attr(p, "aria-label"))
                        .map(clean)
                        .filter(|t| !script_value(t))
                        .unwrap_or_default();
                    break;
                }
                at = dom.parent[p];
            }
        }
        if let Some(media) = self.page.media.last_mut() {
            media.pending = true;
            media.rect = rect;
            media.alt = truncate(&alt, 500);
        }
        if let Some(block) = self.page.blocks.last_mut() {
            block.rect = rect;
            block.frame = rect;
        }
    }

    /// Its accessible name: the AX tree's, else `aria-label`.
    /// Node `i` as a [`Shelf`], if it is one: it scrolls sideways
    /// (`overflow-x` `auto` or `scroll`, its content wider than its box,
    /// not taller), and three or more of its children that show are alike
    /// (one tag, widths within a quarter of each other) and side by side
    /// (one top). A list's items may sit one level down (a `<div>` holding
    /// a `<ul>`).
    fn shelf(&self, i: usize) -> Option<Shelf> {
        let dom = self.dom;
        if !matches!(dom.style(i, SNAPSHOT_OVERFLOW_X), "auto" | "scroll") {
            return None;
        }
        let (scroll, client) = dom.scroll(i)?;
        if scroll.width <= client.width + 1.0 || client.width <= 0.0 {
            return None;
        }
        let rect = dom.rect(i)?;
        let alike = |parent: usize| -> Vec<Rect> {
            let children: Vec<(usize, Rect)> = dom.children[parent]
                .iter()
                .filter(|&&c| dom.is_element(c) && dom.shows(c))
                .filter_map(|&c| Some((c, dom.rect(c).filter(|r| !r.is_empty())?)))
                .collect();
            // The most common tag among them.
            let mut counts: HashMap<&str, usize> = HashMap::new();
            for (c, _) in &children {
                *counts.entry(dom.name[*c].as_str()).or_default() += 1;
            }
            let Some((tag, _)) = counts.into_iter().max_by_key(|(_, n)| *n) else {
                return Vec::new();
            };
            let items: Vec<Rect> = children
                .iter()
                .filter(|(c, _)| dom.name[*c] == tag)
                .map(|(_, r)| *r)
                .collect();
            let mut widths: Vec<f64> = items.iter().map(|r| r.width).collect();
            widths.sort_by(f64::total_cmp);
            let median = widths.get(widths.len() / 2).copied().unwrap_or(0.0);
            let top = items.first().map_or(0.0, |r| r.y);
            let ok = items.len() >= 3
                && median > 0.0
                && items.iter().all(|r| {
                    (r.width - median).abs() <= median / 4.0 && (r.y - top).abs() < r.height / 2.0
                });
            if ok { items } else { Vec::new() }
        };
        let mut items = alike(i);
        if items.is_empty()
            && let [only] = dom.children[i]
                .iter()
                .copied()
                .filter(|&c| dom.is_element(c) && dom.shows(c))
                .collect::<Vec<_>>()
                .as_slice()
        {
            items = alike(*only);
        }
        if items.is_empty() {
            return None;
        }
        Some(Shelf {
            node: dom.backend[i],
            rect,
            items,
            scroll_left: scroll.x,
            scroll_width: scroll.width,
            client_width: client.width,
            label: self.label(i),
        })
    }

    fn label(&self, i: usize) -> String {
        let dom = self.dom;
        self.ax
            .get(dom.backend[i])
            .and_then(|n| ax_string(n, "name"))
            .filter(|n| !n.is_empty())
            .or_else(|| dom.attr(i, "aria-label").map(clean))
            .map(|l| truncate(&l, 200))
            .unwrap_or_default()
    }

    /// Whether node `i` is a live log, and why: `role=log`, `aria-live`,
    /// or a scroll box the page appends to. A live box of plain text (a
    /// status line) is not a log: a log's entries are elements.
    fn log_kind(&self, i: usize) -> Option<LogKind> {
        let dom = self.dom;
        let role = dom.attr(i, "role").unwrap_or_default().to_ascii_lowercase();
        let ax_log = self
            .ax
            .get(dom.backend[i])
            .is_some_and(|n| n["role"]["value"] == "log");
        let live = dom
            .attr(i, "aria-live")
            .is_some_and(|v| matches!(v.trim(), "polite" | "assertive"));
        let kind = if role.split_whitespace().any(|r| r == "log") || ax_log {
            LogKind::Log
        } else if live {
            LogKind::Live
        } else if self.appended.contains(&dom.backend[i])
            // The page's own root scrolls, but it is the page, not a log
            // in it: a script appending to it (The Guardian's do) would
            // turn the whole page into one log's entries.
            && !matches!(dom.name[i].as_str(), "HTML" | "BODY")
        {
            LogKind::Appended
        } else {
            return None;
        };
        let root = dom.entry_root(i);
        let has_text = dom.children[root]
            .iter()
            .any(|&c| dom.kind[c] == 3 && !dom.value[c].trim().is_empty());
        let has_entries = dom.children[root]
            .iter()
            .any(|&c| dom.is_element(c) && dom.layout[c].is_some());
        // A log's entries run down it. A live region whose entries stand
        // side by side is a carousel (the pattern's `aria-live="polite"`
        // on a row of cards: a news front's highlights): its cards are the
        // page's blocks and pictures, and a shelf when it scrolls, never
        // one log's lines of run-on text. A box that says it is a log is
        // one.
        if kind != LogKind::Log {
            // Its entries' boxes: those of the one box that holds them,
            // when it has one (the region's list).
            let boxes_in = |parent: usize| -> Vec<(usize, Rect)> {
                dom.children[parent]
                    .iter()
                    .filter(|&&c| dom.is_element(c) && dom.layout[c].is_some() && dom.shows(c))
                    .filter_map(|&c| Some((c, dom.rect(c).filter(|r| !r.is_empty())?)))
                    .collect()
            };
            let mut boxes = boxes_in(root);
            for _ in 0..4 {
                let [(only, _)] = boxes.as_slice() else { break };
                boxes = boxes_in(*only);
            }
            let boxes: Vec<Rect> = boxes.into_iter().map(|(_, r)| r).collect();
            let beside = boxes
                .windows(2)
                .filter(|pair| {
                    pair[1].x >= pair[0].right() - 1.0
                        && (pair[1].y - pair[0].y).abs() < pair[0].height / 2.0
                })
                .count();
            if beside > 0 && 2 * beside >= boxes.len().saturating_sub(1) {
                return None;
            }
        }
        (has_entries && !has_text).then_some(kind)
    }

    /// The live log on node `i`: each child of its entry box an entry,
    /// its runs with their colours and small pictures.
    fn log(&mut self, i: usize, kind: LogKind, context: &Context) {
        let dom = self.dom;
        let rect = dom.rect(i).unwrap_or_default();
        let root = dom.entry_root(i);
        let mut entries = Vec::new();
        let mut first_shown = None;
        for &child in &dom.children[root] {
            if !dom.is_element(child)
                || dom.layout[child].is_none()
                || !dom.shows(child)
                || SKIPPED.contains(&dom.name[child].as_str())
            {
                continue;
            }
            let frame = dom.rect(child).unwrap_or(rect);
            let inner = Context {
                kind: BlockKind::Paragraph,
                frame,
                node: dom.backend[child],
                control: None,
                silent: false,
                ..context.clone()
            };
            let (mut runs, _) = self.inline(child, &inner);
            tidy(&mut runs);
            if runs.is_empty() {
                continue;
            }
            let key = dom.backend[child] as u64;
            if first_shown.is_none() && frame.bottom() > rect.y + 1.0 {
                first_shown = Some(key);
            }
            entries.push(Entry { key, runs });
        }
        if entries.len() > MAX_ENTRIES {
            entries.drain(..entries.len() - MAX_ENTRIES);
        }
        let index = self.page.logs.len();
        self.page.logs.push(Log {
            node: dom.backend[i],
            kind,
            rect,
            label: self.label(i),
            entries,
            first_shown,
        });
        self.block(BlockKind::Log(index), i, context);
    }

    /// The control on node `i`, made once.
    fn control(&mut self, i: usize, role: Role) -> usize {
        let dom = self.dom;
        let backend = dom.backend[i];
        if let Some(&index) = self.by_node.get(&backend) {
            return index;
        }
        let ax = self.ax.get(backend);
        let kind = dom.attr(i, "type").unwrap_or_default().to_ascii_lowercase();
        let password = dom.name[i] == "INPUT" && kind == "password";
        let role = if password { Role::Password } else { role };
        let name = ax
            .and_then(|n| ax_string(n, "name"))
            .filter(|n| !n.is_empty())
            .or_else(|| dom.attr(i, "aria-label").map(clean))
            .or_else(|| dom.attr(i, "title").map(clean))
            .or_else(|| dom.attr(i, "placeholder").map(clean))
            .or_else(|| {
                dom.attr(i, "aria-labelledby")
                    .map(|ids| self.text_of_ids(ids))
                    .filter(|t| !t.is_empty())
            })
            .or_else(|| {
                // Its text, an inner drawing's `<title>` among it. An
                // editable box's text is what was typed in it: not a name.
                if editable(dom, i) {
                    return None;
                }
                let text = clean(&dom.raw_text(i));
                (!text.trim().is_empty()).then(|| text.trim().to_string())
            })
            .or_else(|| dom.attr(i, "name").map(clean))
            .unwrap_or_default();
        let icon_only = role == Role::Button
            && if dom.name[i] == "INPUT" {
                kind == "image"
            } else {
                !shows_text(dom, i)
            };
        // An icon button's face: a glyph for its name, else for its
        // icon's (`<use href="#icon-close">`, `class="icon-search"`),
        // which then names it too.
        let (name, glyph) = if icon_only {
            match glyph_for(&name) {
                Some(glyph) => (name, Some(glyph)),
                None => match icon_name(dom, i) {
                    Some((word, glyph)) if name.is_empty() => (word, Some(glyph)),
                    _ => (name, None),
                },
            }
        } else {
            (name, None)
        };
        let glyph = glyph
            .map(str::to_string)
            .or_else(|| button_face(dom, i, &name, icon_only));
        let options = if dom.name[i] == "SELECT" {
            dom.descendants(i)
                .into_iter()
                .filter(|&d| dom.name[d] == "OPTION")
                .take(MAX_OPTIONS)
                .map(|d| {
                    let in_disabled_group = usize::try_from(dom.parent[d]).ok().is_some_and(|p| {
                        dom.name[p] == "OPTGROUP" && dom.attr(p, "disabled").is_some()
                    });
                    Choice {
                        key: dom.backend[d],
                        label: truncate(
                            &self
                                .ax
                                .get(dom.backend[d])
                                .and_then(|n| ax_string(n, "name"))
                                .filter(|n| !n.is_empty())
                                .or_else(|| dom.attr(d, "label").map(clean))
                                .unwrap_or_else(|| clean(&dom.raw_text(d))),
                            200,
                        ),
                        disabled: dom.attr(d, "disabled").is_some() || in_disabled_group,
                        selected: dom.selected.contains(&d),
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        let value = if password {
            None
        } else if dom.name[i] == "SELECT" {
            options.iter().find(|o| o.selected).map(|o| o.label.clone())
        } else if matches!(
            role,
            Role::CheckBox | Role::Radio | Role::Switch | Role::Button | Role::Link
        ) {
            None
        } else {
            dom.input_value
                .get(&i)
                .or_else(|| dom.text_value.get(&i))
                .map(|v| truncate(&clean_pre(v), MAX_TEXT))
                .or_else(|| {
                    // An editable box's lines (a code editor's, one block
                    // each) stay lines: its accessible value runs them
                    // together.
                    let lines = editable_lines(dom, i)?;
                    Some(truncate(&clean_pre(&lines), MAX_TEXT))
                })
                .or_else(|| ax.and_then(|n| ax_string(n, "value")))
                // A rich text editor's box (its AX role `generic`, with no
                // value): its text as it is laid out.
                .or_else(|| {
                    editable(dom, i).then(|| truncate(&clean_pre(&editable_text(dom, i)), MAX_TEXT))
                })
        };
        let checked = ax
            .and_then(|n| property(n, "checked"))
            .and_then(|v| match v {
                Value::String(s) if s == "mixed" => Some(Check::Mixed),
                Value::String(s) if s == "true" => Some(Check::On),
                Value::String(s) if s == "false" => Some(Check::Off),
                Value::Bool(true) => Some(Check::On),
                Value::Bool(false) => Some(Check::Off),
                _ => None,
            })
            .or_else(|| {
                matches!(role, Role::CheckBox | Role::Radio | Role::Switch).then(|| {
                    if dom.checked.contains(&i) {
                        Check::On
                    } else {
                        Check::Off
                    }
                })
            });
        let disabled = ax
            .and_then(|n| property(n, "disabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || dom.attr(i, "disabled").is_some();
        let readonly = ax
            .and_then(|n| property(n, "readonly"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
            || dom.attr(i, "readonly").is_some();
        let range = |attr: &str, prop: &str| {
            number(dom.attr(i, attr)).or_else(|| ax.and_then(|n| property(n, prop)?.as_f64()))
        };
        let href = (role == Role::Link)
            .then(|| {
                ax.and_then(|n| property(n, "url")?.as_str().map(str::to_string))
                    .or_else(|| {
                        dom.attr(i, "href")
                            .map(|h| crate::url::resolve(&dom.url, h))
                    })
            })
            .flatten()
            .map(|h| truncate(&clean(&h), 2000));
        let form = {
            let mut p = dom.parent[i];
            let mut found = None;
            while let Ok(at) = usize::try_from(p) {
                if dom.name[at] == "FORM" {
                    found = Some(at);
                    break;
                }
                p = dom.parent[at];
            }
            found.map(|f| {
                (
                    dom.attr(f, "action").unwrap_or_default().to_string(),
                    dom.attr(f, "method").unwrap_or_default().to_string(),
                )
            })
        };
        let mut control = Control {
            node: backend,
            role: role.clone(),
            name: truncate(&name, 512),
            value,
            checked,
            disabled,
            readonly,
            options,
            min: range("min", "valuemin"),
            max: range("max", "valuemax"),
            step: number(dom.attr(i, "step")),
            href,
            group: (role == Role::Radio)
                .then(|| dom.attr(i, "name").map(clean))
                .flatten(),
            rect: dom.rect(i).unwrap_or_default(),
            from_ax: ax.is_some(),
            icon_only,
            glyph,
            hover_only: false,
            revision: 0,
            state_revision: 0,
        };
        let mut keys: Vec<i64> = control.options.iter().map(|o| o.key).collect();
        keys.sort_unstable();
        let labels: Vec<&str> = control.options.iter().map(|o| o.label.as_str()).collect();
        let meaning = hash(&(
            role.name(),
            &control.name,
            &kind,
            &control.href,
            keys,
            labels,
            form,
            control.min.map(f64::to_bits),
            control.max.map(f64::to_bits),
            control.step.map(f64::to_bits),
            dom.attr(i, "multiple").is_some(),
        ));
        let state = hash(&(
            &control.value,
            control.checked,
            control.selected().map(|o| o.key),
        ));
        let (revision, state_revision) = self.revisions.revise(backend, meaning, state);
        control.revision = revision;
        control.state_revision = state_revision;
        let index = self.page.controls.len();
        self.page.controls.push(control);
        self.by_node.insert(backend, index);
        index
    }

    fn table(&mut self, i: usize, context: &Context) -> Option<Table> {
        let dom = self.dom;
        let mut table = Table::default();
        let block = self.page.blocks.len();
        let mut cells = Vec::new();
        // The columns whose cells keep their text's spaces (a diff's code).
        let mut kept_columns = std::collections::HashSet::new();
        let mut stack: Vec<usize> = dom.children[i].iter().rev().copied().collect();
        while let Some(n) = stack.pop() {
            match dom.name[n].as_str() {
                "TABLE" => continue,
                "CAPTION" => {
                    let (runs, origins) = self.inline(n, context);
                    let text: String = runs.iter().map(|r| r.text.as_str()).collect();
                    let start = text.chars().take_while(|c| c.is_whitespace()).count();
                    table.caption = text.trim().to_string();
                    // Like the caption text, its provenance belongs to the last caption.
                    cells.retain(|(location, _)| !matches!(location, RunLocation::Caption { .. }));
                    if let Some(origins) = origins {
                        cells.push((
                            RunLocation::Caption { block },
                            origins
                                .into_iter()
                                .flatten()
                                .skip(start)
                                .take(table.caption.chars().count())
                                .collect(),
                        ));
                    }
                }
                "TR" => {
                    let mut row = Vec::new();
                    for &cell in &dom.children[n] {
                        let header = dom.name[cell] == "TH";
                        if !(header || dom.name[cell] == "TD") || dom.layout[cell].is_none() {
                            continue;
                        }
                        // A cell whose text keeps its spaces is a line of
                        // code (a diff's): its spaces are held, and its
                        // first text is as far from the cell's edge as
                        // Chrome put it, so a line with a `+` in the
                        // cell's padding and one without stay level.
                        let rect = dom.rect(cell).unwrap_or_default();
                        let column = row.len();
                        let kept = kept_text_left(dom, cell, kept_columns.contains(&column));
                        if kept.is_some() {
                            kept_columns.insert(column);
                        }
                        let outer = std::mem::replace(&mut self.kept_origin, kept.map(|_| rect.x));
                        let (mut runs, mut origins) = if kept.is_some() {
                            let code = Context {
                                code: true,
                                ..context.clone()
                            };
                            self.inline(cell, &code)
                        } else {
                            self.inline(cell, context)
                        };
                        self.kept_origin = outer;
                        tidy_origins(&mut runs, origins.as_mut());
                        if let Some(x) = kept
                            && !runs.is_empty()
                        {
                            let offset = (((x - rect.x) / SPACE_PX).round().max(0.0) as usize)
                                .min(MAX_OFFSET_SPACES);
                            if offset > 0 {
                                runs.insert(0, Run::plain("\u{a0}".repeat(offset)));
                                if let Some(origins) = &mut origins {
                                    origins.insert(0, vec![None; offset]);
                                }
                            }
                        }
                        if let Some(origins) = origins {
                            for (run, origins) in origins.into_iter().enumerate() {
                                cells.push((
                                    RunLocation::Cell {
                                        block,
                                        row: table.rows.len(),
                                        cell: row.len(),
                                        run,
                                    },
                                    origins,
                                ));
                            }
                        }
                        row.push(Cell {
                            runs,
                            header,
                            rect,
                            ground: cell_ground(dom, cell, i),
                        });
                    }
                    if !row.is_empty() {
                        table.rows.push(row);
                    }
                }
                _ => stack.extend(dom.children[n].iter().rev()),
            }
        }
        if !table.rows.is_empty() {
            if let Some(source) = &mut self.source {
                source.cells.extend(cells);
            }
            Some(table)
        } else {
            None
        }
    }

    /// The text runs of node `i`, its blocks run together: a cell's.
    fn inline(&mut self, i: usize, context: &Context) -> (Vec<Run>, Option<Origins>) {
        let saved_runs = std::mem::take(&mut self.runs);
        let saved_cells = self.source.as_ref().map_or(0, |s| s.cells.len());
        let saved_origins = self.source.as_mut().map(|s| std::mem::take(&mut s.runs));
        let mut origins = self.source.as_ref().map(|_| Origins::new());
        let saved_rect = self.rect.take();
        let blocks = self.page.blocks.len();
        let inner = Context {
            kind: BlockKind::Paragraph,
            ..context.clone()
        };
        for &child in &self.dom.children[i] {
            self.walk(child, &inner);
        }
        // Blocks the cell made (its paragraphs, a control) fold back into
        // its text.
        let made: Vec<Block> = self.page.blocks.drain(blocks..).collect();
        // An article or main part inside the cell named blocks that are
        // gone now: its range goes with them.
        self.contents.retain(|&(from, _, _)| from < blocks);
        let mut runs = Vec::new();
        // What ends each block's text: a space before a box beside it,
        // a new line before one under it, and an empty line too where
        // Chrome left room between the two (a paragraph's margin, however
        // small: paragraphs eight pixels apart are still paragraphs).
        let ends: Vec<&'static str> = (0..made.len())
            .map(|n| {
                let (Some(next), rect) = (made.get(n + 1), made[n].rect) else {
                    return " ";
                };
                let text = |b: &Block| {
                    matches!(b.kind, BlockKind::Paragraph | BlockKind::Heading(_))
                        && !b.rect.is_empty()
                };
                if !text(&made[n]) || !text(next) || next.rect.y < rect.bottom() - 2.0 {
                    " "
                } else if next.rect.y - rect.bottom() >= PARAGRAPH_GAP {
                    "\n\n"
                } else {
                    "\n"
                }
            })
            .collect();
        // Whether the cell has words of its own beside its controls: a
        // button among them flows with them.
        let in_text = self.runs.iter().any(|r| !r.text.trim().is_empty())
            || made.iter().any(|b| {
                matches!(b.kind, BlockKind::Paragraph)
                    && b.runs.iter().any(|r| !r.text.trim().is_empty())
            });
        for (index, block) in made.into_iter().enumerate() {
            let original = self
                .source
                .as_mut()
                .and_then(|s| s.blocks.remove(&(blocks + index)));
            let start = runs.len();
            let node = self
                .source
                .as_ref()
                .and_then(|_| self.dom.backend.iter().position(|&n| n == block.node));
            // A button that only holds a small picture (a chat's badge, an
            // emote card) is that picture in the line, as a link's picture
            // is: drawn where pictures are, its alt text standing in where
            // not. Not its long alt text in brackets mid-line.
            let mut button_pic = match block.kind {
                BlockKind::Control(index) => self.page.controls[index]
                    .icon_only
                    .then(|| self.dom.backend.iter().position(|&n| n == block.node))
                    .flatten()
                    .and_then(|i| button_picture(self.dom, i)),
                _ => None,
            };
            match block.kind {
                BlockKind::Control(index) if button_pic.is_some() => {
                    let picture = button_pic.take().expect("matched as some");
                    runs.push(Run {
                        text: picture.alt.clone(),
                        picture: Some(picture),
                        control: Some(index),
                        ..Run::default()
                    });
                    runs.push(Run::plain(" "));
                }
                // A button among words of the same line (a chat author's
                // name) reads as its words, in the page's colour for
                // them, still a control for hints: not a bracketed face.
                BlockKind::Control(index)
                    if in_text
                        && self.page.controls[index].role == Role::Button
                        && !self
                            .dom
                            .backend
                            .iter()
                            .position(|&n| n == block.node)
                            .is_some_and(|i| form_button(self.dom, i))
                        && !self.page.controls[index].icon_only
                        && !self.page.controls[index].name.is_empty() =>
                {
                    let style = self
                        .dom
                        .backend
                        .iter()
                        .position(|&n| n == block.node)
                        .and_then(|i| first_text(self.dom, i));
                    let (bold, color) = style
                        .map(|t| {
                            let weight = self.dom.style(t, 4).parse::<u32>().unwrap_or(400);
                            let color = self.dom.style(t, 2);
                            (
                                weight >= 600,
                                (!color.is_empty()).then(|| truncate(&clean(color), 64)),
                            )
                        })
                        .unwrap_or((false, None));
                    runs.push(Run {
                        text: self.page.controls[index].name.clone(),
                        control: Some(index),
                        bold,
                        color,
                        ..Run::default()
                    });
                    runs.push(Run::plain(" "));
                }
                BlockKind::Control(index) => runs.push(Run {
                    text: format!("[{}] ", self.page.controls[index].name),
                    control: Some(index),
                    ..Run::default()
                }),
                BlockKind::Media(index) => {
                    let media = &self.page.media[index];
                    runs.push(Run {
                        text: media.alt.clone(),
                        picture: Some(Picture {
                            src: media.src.clone(),
                            alt: media.alt.clone(),
                            width: media.rect.width,
                            height: media.rect.height,
                            decorative: crate::adapt::decorative(media),
                        }),
                        ..Run::default()
                    });
                    runs.push(Run::plain(" "));
                }
                _ => {
                    runs.extend(block.runs);
                    runs.push(Run::plain(ends[index]));
                }
            }
            if let Some(origins) = &mut origins {
                if let Some(original) = original {
                    origins.extend(original);
                    origins.push(vec![None; ends[index].len()]);
                } else {
                    origins.extend(
                        runs[start..]
                            .iter()
                            .map(|r| r.text.chars().map(|_| node).collect()),
                    );
                }
            }
        }
        if let Some(source) = &mut self.source {
            origins.as_mut().unwrap().append(&mut source.runs);
            source.runs = saved_origins.unwrap();
            // Nested tables folded into inline text have no final table address.
            source.cells.truncate(saved_cells);
        }
        runs.append(&mut self.runs);
        self.runs = saved_runs;
        self.rect = saved_rect;
        (runs, origins)
    }
}

/// The box a placeholder for `<img>` `i` takes when the image has no
/// source yet: a lazy thumbnail, transparent (`opacity: 0`) until its
/// picture loads, in its own box; or one with no size of its own yet, in
/// its parent's box when that holds nothing else. Not one hidden another
/// way, and only a box of at least 16 x 16 CSS pixels.
fn pending_box(dom: &Dom, i: usize) -> Option<Rect> {
    let has_source = dom.source.get(&i).is_some_and(|s| !s.trim().is_empty())
        || dom.attr(i, "src").is_some_and(|s| !s.trim().is_empty());
    if has_source || dom.layout[i].is_none() || dom.veiled[i] {
        return None;
    }
    if matches!(dom.style(i, 1), "hidden" | "collapse") {
        return None;
    }
    let big = |r: &Rect| r.width >= 16.0 && r.height >= 16.0;
    let own = dom.rect(i)?;
    if big(&own) {
        return Some(own);
    }
    let parent = usize::try_from(dom.parent[i]).ok()?;
    let rect = dom.rect(parent).filter(big)?;
    let alone = dom.children[parent].iter().all(|&c| {
        c == i || dom.layout[c].is_none() || dom.kind[c] == 3 && dom.value[c].trim().is_empty()
    });
    alone.then_some(rect)
}

/// Whether table `i` lays a page out rather than holding data: it says
/// so (`role="presentation"` or `"none"`), or a table is nested in it, as
/// browsers' accessibility trees judge, or it holds a picture. Its contents are then read as the
/// blocks they are, so a page built of tables (Hacker News) keeps its text.
fn layout_table(dom: &Dom, i: usize) -> bool {
    let role = dom.attr(i, "role").unwrap_or_default();
    if role.eq_ignore_ascii_case("presentation") || role.eq_ignore_ascii_case("none") {
        return true;
    }
    let mut stack: Vec<usize> = dom.children[i].clone();
    while let Some(n) = stack.pop() {
        if dom.name[n] == "TABLE" {
            return true;
        }
        // A table with a picture in it (an encyclopedia's infobox: a
        // photograph over rows of facts) is a layout of boxes too: read
        // as data, its picture would be a cell's few words of alt text.
        // An icon in a cell (a flag, a tick) is still data.
        if matches!(dom.name[n].as_str(), "IMG" | "VIDEO" | "PICTURE")
            && dom
                .rect(n)
                .is_some_and(|r| r.height >= MIN_FLOAT_HEIGHT && r.width >= 80.0)
        {
            return true;
        }
        stack.extend(dom.children[n].iter().copied());
    }
    false
}

/// The runs of a live log's entry as the engine's isolated world reads it
/// (`[{t, c, b, i}, {img: {src, alt, w, h, hidden}}, …]`, untrusted):
/// cleaned, with whitespace collapsed as a browser does.
#[doc(hidden)]
pub fn live_runs(value: &Value, base: &str) -> Vec<Run> {
    let mut runs = Vec::new();
    for part in value.as_array().into_iter().flatten().take(400) {
        if let Some(img) = part.get("img") {
            let alt = truncate(&clean_inline(img["alt"].as_str().unwrap_or_default()), 200);
            let width = img["w"].as_f64().unwrap_or(0.0);
            let height = img["h"].as_f64().unwrap_or(0.0);
            let hidden = img["hidden"].as_bool().unwrap_or(false);
            let empty_alt = img["alt"].as_str().is_some_and(|a| a.trim().is_empty());
            runs.push(Run {
                text: alt.trim().to_string(),
                picture: Some(Picture {
                    src: truncate(
                        &clean(&crate::url::resolve(
                            base,
                            img["src"].as_str().unwrap_or_default(),
                        )),
                        2000,
                    ),
                    alt: alt.trim().to_string(),
                    width,
                    height,
                    decorative: crate::adapt::is_decorative(width, height, hidden || empty_alt),
                }),
                ..Run::default()
            });
            runs.push(Run::plain(" "));
            continue;
        }
        let text = part["t"].as_str().unwrap_or_default();
        let text = if text == "\n" {
            "\n".to_string()
        } else {
            clean_inline(text)
        };
        if text.is_empty() {
            continue;
        }
        runs.push(Run {
            text: truncate(&text, MAX_TEXT),
            bold: part["b"].as_bool().unwrap_or(false),
            italic: part["i"].as_bool().unwrap_or(false),
            color: part["c"]
                .as_str()
                .filter(|c| !c.is_empty())
                .map(|c| truncate(&clean(c), 64)),
            ..Run::default()
        });
    }
    // Merge neighbours of one style, as the walker does.
    let mut merged: Vec<Run> = Vec::new();
    for run in runs {
        match merged.last_mut() {
            Some(last)
                if last.picture.is_none()
                    && run.picture.is_none()
                    && last.bold == run.bold
                    && last.italic == run.italic
                    && last.color == run.color =>
            {
                last.text.push_str(&run.text)
            }
            _ => merged.push(run),
        }
    }
    tidy(&mut merged);
    merged
}

/// Whether node `i` shows text of its own: a laid-out, visible text node
/// under it with words. A drawing's `<title>` is never laid out.
/// The text of an editable element (`contenteditable`: a code editor such
/// as CodeMirror, one block per line) as a browser lays it out: a line
/// break at each block-level element's edges and at each `<br>`. `None`
/// unless it is editable and has more than one line.
fn editable_lines(dom: &Dom, i: usize) -> Option<String> {
    if !editable(dom, i) {
        return None;
    }
    let text = editable_text(dom, i);
    text.contains('\n').then_some(text)
}

/// The text of editable element `i`, its lines as [`editable_lines`]
/// reads them: empty for an empty editor (a paragraph holding a `<br>`).
fn editable_text(dom: &Dom, i: usize) -> String {
    fn walk(dom: &Dom, n: usize, out: &mut String) {
        let end_line = |out: &mut String| {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
        };
        for &c in &dom.children[n] {
            if dom.kind[c] == 3 {
                // Laid out is not drawn: `visibility: hidden`, a faded or
                // clipped ancestor, as `shows_text` reads it.
                if dom.shows(c) && !dom.concealed[c] {
                    out.push_str(&dom.value[c]);
                }
                continue;
            }
            if dom.name[c] == "BR" {
                out.push('\n');
                continue;
            }
            let display = dom.style(c, 0);
            if dom.layout[c].is_none() || display == "none" {
                continue;
            }
            let block = !display.starts_with("inline") && display != "contents";
            if block {
                end_line(out);
            }
            walk(dom, c, out);
            if block {
                end_line(out);
            }
        }
    }
    let mut out = String::new();
    walk(dom, i, &mut out);
    out.trim_end_matches('\n').to_string()
}

/// Whether element `i` is the box of a rich text editor: editable
/// (`contenteditable`, not `false`), laid out and shown, inside no
/// editable box (whose own text it is). A ProseMirror or Lexical editor
/// has no role but `generic`: without this it is read as its text, and
/// there is no field to type in.
fn editable_root(dom: &Dom, i: usize) -> bool {
    if !dom.is_element(i) || !editable(dom, i) || !dom.shows(i) || dom.concealed[i] {
        return false;
    }
    let mut at = dom.parent[i];
    while let Ok(p) = usize::try_from(at) {
        if editable(dom, p) {
            return false;
        }
        at = dom.parent[p];
    }
    true
}

/// The box a text box out of sight is typed in through, when it is one
/// an editor keeps so: a `<textarea>` (or an editable box) laid out but
/// not seen (in a box with no height, overflow hidden, as CodeMirror
/// keeps its input; transparent; covered to a sliver), that the keyboard
/// reaches (no `tabindex="-1"`, not `aria-hidden`), inside a box that
/// shows, at least a line tall, within a few levels: the editor, on
/// whose last line the text box is offered. A field hidden out of the page's way (off
/// the screen, `display: none`, a spam trap) is not inside its box: not
/// one.
fn editor_box(dom: &Dom, i: usize) -> Option<Rect> {
    /// How far up the editor's box may be.
    const LEVELS: usize = 4;
    /// The least the editor's box measures, in CSS pixels.
    const LEAST: (f64, f64) = (40.0, 16.0);
    /// A line of the editor's, in CSS pixels.
    const LINE: f64 = 20.0;
    if !dom.is_element(i) || !(dom.name[i] == "TEXTAREA" || editable(dom, i)) {
        return None;
    }
    let rect = dom.rect(i)?;
    let hidden = dom.overflow_clipped[i]
        || dom.concealed[i]
        || !dom.shows(i)
        || rect.width <= 4.0
        || rect.height <= 4.0;
    if !hidden
        || dom.style(i, 0) == "none"
        || dom.attr(i, "tabindex").is_some_and(|t| t.trim() == "-1")
        || dom.attr(i, "aria-hidden").is_some_and(|v| v == "true")
        || dom.attr(i, "disabled").is_some()
    {
        return None;
    }
    let mut at = dom.parent[i];
    for _ in 0..LEVELS {
        let p = usize::try_from(at).ok()?;
        if let Some(outer) = dom.rect(p)
            && dom.shows(p)
            && !dom.concealed[p]
            && !dom.overflow_clipped[p]
            && outer.width >= LEAST.0
            && outer.height >= LEAST.1
        {
            // Across the editor (scrolled sideways to its caret, it may
            // start left of it), its top inside it (a line's slack above:
            // an input kept a line under a box with no height).
            let inside = rect.x < outer.right()
                && rect.right() > outer.x
                && rect.y >= outer.y - LEAST.1
                && rect.y < outer.bottom();
            // On the editor's last line: under its toolbar and what it
            // draws of the text.
            let line = outer.height.min(LINE);
            return inside.then_some(Rect {
                y: outer.bottom() - line,
                height: line,
                ..outer
            });
        }
        at = dom.parent[p];
    }
    None
}

/// The most cells a button's face takes from a name it does not show
/// (its `aria-label`): longer, it is cut with `…`.
const FACE_NAME_CELLS: usize = 16;

/// A button's face when it is not its name: the words it shows, where
/// its name is an `aria-label` that says more ("Sections" for "Open
/// Sections menu dropdown", "Sign In" for "Sign in dialog..."); for an
/// icon-only button, the words it keeps for screen readers when they
/// are shorter ("Theme"), else its name cut to [`FACE_NAME_CELLS`]. Its
/// name stays its name, in hints and lists.
fn button_face(dom: &Dom, i: usize, name: &str, icon_only: bool) -> Option<String> {
    if dom.attr(i, "aria-label").is_none_or(|a| clean(a) != name) || name.is_empty() {
        return None;
    }
    let shown = || {
        let words: Vec<String> = dom
            .descendants(i)
            .into_iter()
            .filter(|&t| {
                dom.kind[t] == 3 && dom.layout[t].is_some() && dom.shows(t) && !dom.concealed[t]
            })
            .filter_map(|t| dom.text[t].as_deref().map(clean_inline))
            .filter(|t| !t.trim().is_empty())
            .collect();
        clean(&words.join(" "))
    };
    // Words, not a letter or a symbol standing for an icon (`P`, `☰`).
    let words = |t: &str| t.chars().filter(|c| c.is_alphabetic()).count() >= 3;
    if !icon_only {
        let shown = shown();
        return (words(&shown) && shown != name && shown.chars().count() < name.chars().count())
            .then_some(shown);
    }
    let kept = clean(&dom.raw_text(i));
    if words(&kept) && kept.chars().count() < name.chars().count() {
        return Some(truncate(&kept, FACE_NAME_CELLS));
    }
    (name.chars().count() > FACE_NAME_CELLS).then(|| {
        let mut cut: String = name.chars().take(FACE_NAME_CELLS - 1).collect();
        cut = cut.trim_end().to_string();
        cut.push('…');
        cut
    })
}

/// Whether `i` is a form's button (an `<input>` button, or a `<button>`
/// in a form): drawn as a button, never as words among words.
fn form_button(dom: &Dom, i: usize) -> bool {
    if dom.name[i] == "INPUT" {
        return true;
    }
    if dom.name[i] != "BUTTON" {
        return false;
    }
    let mut at = dom.parent[i];
    while let Ok(p) = usize::try_from(at) {
        if p >= dom.name.len() {
            break;
        }
        if dom.name[p] == "FORM" {
            return true;
        }
        at = dom.parent[p];
    }
    false
}

/// The first text node under `i` the page shows: whose colour and weight
/// its words are drawn in.
fn first_text(dom: &Dom, i: usize) -> Option<usize> {
    dom.descendants(i).into_iter().find(|&t| {
        dom.kind[t] == 3
            && dom.shows(t)
            && !dom.concealed[t]
            && dom.text[t].as_deref().is_some_and(|x| !x.trim().is_empty())
    })
}

/// Whether element `i` is a placeholder a page draws over a text box
/// beside it: its words are the box's name (its `aria-label` or
/// `placeholder`), and its box lies over the text box's (a sibling).
fn placeholder_of_sibling_box(dom: &Dom, i: usize) -> bool {
    let Some(parent) = usize::try_from(dom.parent[i])
        .ok()
        .filter(|&p| p < dom.name.len())
    else {
        return false;
    };
    // The text boxes beside it, found once for the whole page: most
    // elements have none (looked for among every element's siblings, a
    // long list of rows took seconds).
    let Some(boxes) = dom.text_boxes.get(&parent) else {
        return false;
    };
    if !boxes.iter().any(|&s| s != i) {
        return false;
    }
    let Some(rect) = dom.rect(i) else {
        return false;
    };
    let words = clean(&dom.raw_text(i));
    if words.is_empty() || words.chars().count() > 80 {
        return false;
    }
    boxes.iter().any(|&s| {
        if s == i {
            return false;
        }
        let named = ["aria-label", "placeholder"]
            .iter()
            .filter_map(|a| dom.attr(s, a))
            .any(|name| clean(name) == words);
        let over = dom.rect(s).is_some_and(|b| {
            rect.x < b.right() && b.x < rect.right() && rect.y < b.bottom() && b.y < rect.bottom()
        });
        named && over
    })
}

/// Whether node `s` is an element that takes typed text: a text-like
/// `<input>`, a `<textarea>`, a `textbox` role or an editable box.
fn text_box(dom: &Dom, s: usize) -> bool {
    if dom.kind[s] != 1 {
        return false;
    }
    let typed = dom.name[s] == "INPUT"
        && matches!(
            dom.attr(s, "type")
                .unwrap_or("text")
                .to_ascii_lowercase()
                .as_str(),
            "text" | "search" | "email" | "url" | "tel" | "password" | "number" | ""
        );
    typed
        || dom.name[s] == "TEXTAREA"
        || dom
            .attr(s, "role")
            .is_some_and(|r| r.eq_ignore_ascii_case("textbox"))
        || dom
            .attr(s, "contenteditable")
            .is_some_and(|v| v.is_empty() || v.eq_ignore_ascii_case("true"))
}

/// The one small picture an icon-only button `i` holds and shows (at
/// most [`BUTTON_PICTURE_PX`] each way, with a source), if that is all it
/// shows.
fn button_picture(dom: &Dom, i: usize) -> Option<Picture> {
    let mut found = None;
    for d in dom.descendants(i) {
        if !matches!(dom.name[d].as_str(), "IMG" | "SVG" | "CANVAS" | "VIDEO") {
            continue;
        }
        if !dom.shows(d) || dom.concealed[d] {
            continue;
        }
        if found.is_some() || dom.name[d] != "IMG" {
            return None;
        }
        found = Some(d);
    }
    let d = found?;
    let rect = dom.rect(d)?;
    if rect.width > BUTTON_PICTURE_PX || rect.height > BUTTON_PICTURE_PX || rect.width < 1.0 {
        return None;
    }
    let src = dom
        .source
        .get(&d)
        .map(String::as_str)
        .or_else(|| dom.attr(d, "src"))
        .filter(|s| !s.trim().is_empty())?;
    let alt = clean_inline(dom.attr(d, "alt").unwrap_or_default());
    let alt = truncate(alt.trim(), 200);
    Some(Picture {
        src: truncate(&clean(&crate::url::resolve(&dom.url, src)), 2000),
        decorative: crate::adapt::is_decorative(rect.width, rect.height, alt.is_empty()),
        alt,
        width: rect.width,
        height: rect.height,
    })
}

/// The largest picture, in CSS pixels each way, an icon-only button can
/// hold and still be read as that picture in a line ([`button_picture`]).
const BUTTON_PICTURE_PX: f64 = 40.0;

fn shows_text(dom: &Dom, i: usize) -> bool {
    dom.descendants(i).into_iter().any(|d| {
        dom.kind[d] == 3
            && dom.layout[d].is_some()
            && dom.shows(d)
            && !dom.concealed[d]
            && dom.text[d].as_deref().is_some_and(|t| !t.trim().is_empty())
    })
}

/// Icon words and the glyph each is drawn as, on an icon-only button.
const GLYPHS: &[(&[&str], &str)] = &[
    (&["more", "ellipsis", "kebab", "overflow", "dots"], "⋯"),
    (&["close", "dismiss", "cancel", "x"], "✕"),
    (&["search", "magnifier"], "🔍"),
    (&["menu", "hamburger", "burger", "navigation"], "≡"),
    (&["settings", "gear", "cog", "preferences"], "⚙"),
    (&["home"], "⌂"),
    (&["notifications", "notification", "bell", "alerts"], "🔔"),
    (&["user", "profile", "account", "avatar"], "👤"),
    (&["play"], "▶"),
    (&["pause"], "⏸"),
    (&["next", "forward"], "›"),
    (&["previous", "prev", "back"], "‹"),
    (&["share"], "⤴"),
    (&["like", "heart", "favorite", "favourite"], "♥"),
    (
        &[
            "chat", "message", "messages", "comment", "comments", "whispers",
        ],
        "💬",
    ),
    (&["cart", "basket"], "🛒"),
    (&["download"], "⤓"),
    (&["upload"], "⤒"),
    (&["edit", "pencil"], "✎"),
    (&["delete", "trash"], "🗑"),
    (&["add", "plus"], "+"),
    (&["remove", "minus"], "−"),
    (&["expand", "chevron", "caret"], "▾"),
    (&["collapse"], "▴"),
    (&["fullscreen", "maximize"], "⛶"),
    (&["mute", "volume", "unmute"], "🔈"),
    (&["refresh", "reload"], "↻"),
    (&["help", "question"], "?"),
    (&["info", "information"], "ⓘ"),
    (&["filter", "filters"], "⏷"),
    (&["copy"], "⧉"),
    (&["link"], "🔗"),
    (&["bookmark", "save"], "🔖"),
    // A text editor's toolbar.
    (&["bold", "strong"], "B"),
    (&["italic", "emphasis"], "I"),
    (&["strikethrough", "strike"], "S"),
    (&["header", "heading", "title"], "H"),
    (&["quote", "blockquote"], "❝"),
    (&["code"], "`"),
    (&["codeblock", "snippet"], "▤"),
    (&["horizontalrule", "rule", "divider"], "—"),
    (&["image", "picture", "photo"], "▣"),
    (
        &["list", "bullet", "bullets", "orderedlist", "unorderedlist"],
        "☰",
    ),
    (&["table"], "▦"),
    (&["undo"], "↶"),
    (&["redo"], "↷"),
];

/// The glyph of an icon word, if it is one.
fn glyph_of_word(word: &str) -> Option<&'static str> {
    GLYPHS
        .iter()
        .find(|(words, _)| words.contains(&word))
        .map(|(_, glyph)| *glyph)
}

/// The glyph for an icon button named `name`: its first word an icon
/// word, in a short name ("More actions", "Close", "Search the shop");
/// not a sentence.
fn glyph_for(name: &str) -> Option<&'static str> {
    let words: Vec<String> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() || words.len() > 4 {
        return None;
    }
    glyph_of_word(&words[0])
}

/// Which way a button named `name` pages, when its name says so
/// ("Previous items", "Next", "Back"): `Some(false)` back, `Some(true)`
/// on.
#[doc(hidden)]
pub fn pages_by_name(name: &str) -> Option<bool> {
    match glyph_for(name) {
        Some("‹") => Some(false),
        Some("›") => Some(true),
        _ => None,
    }
}

/// The name of the icon a button draws, as the page spells it in its
/// own attributes or its icon's (`data-icon`, `<use href="#icon-close">`,
/// `class="fa-search"`, `data-testid="CloseIcon"`), and its glyph: the
/// first icon word found, capitalised (`Close`).
fn icon_name(dom: &Dom, i: usize) -> Option<(String, &'static str)> {
    let mut nodes = vec![i];
    nodes.extend(
        dom.descendants(i)
            .into_iter()
            .filter(|&d| dom.is_element(d))
            .take(32),
    );
    for n in nodes {
        for (key, value) in &dom.attrs[n] {
            let value = match key.as_str() {
                "data-icon" | "icon" | "data-testid" | "data-test-selector" | "data-a-target"
                | "id" => value.clone(),
                // Of its classes, only an icon's (`icon-search`,
                // `fa-search`): the rest name its look (`…ButtonShapeNext…`).
                "class" => value
                    .split_whitespace()
                    .filter(|c| {
                        let c = c.to_ascii_lowercase();
                        c.contains("icon")
                            || ["fa-", "bi-", "mdi-", "ti-"]
                                .iter()
                                .any(|p| c.starts_with(p))
                    })
                    .collect::<Vec<_>>()
                    .join(" "),
                "href" | "xlink:href" if dom.name[n] == "USE" => {
                    value.rsplit('#').next().unwrap_or_default().to_string()
                }
                _ => continue,
            };
            for word in words_of(&value) {
                if let Some(glyph) = glyph_of_word(&word) {
                    let mut name = word.clone();
                    if let Some(first) = name.get_mut(0..1) {
                        first.make_ascii_uppercase();
                    }
                    return Some((name, glyph));
                }
            }
        }
    }
    None
}

/// The words of an identifier: split at anything not a letter, and
/// between a lower-case letter and an upper-case one (`CloseIcon`), in
/// lower case.
fn words_of(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut lower = false;
    for c in text.chars() {
        if !c.is_ascii_alphabetic() {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            lower = false;
            continue;
        }
        if c.is_ascii_uppercase() && lower && !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        lower = c.is_ascii_lowercase();
        word.push(c.to_ascii_lowercase());
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// The role a control is used through, from the one the accessibility
/// tree gives it and the element it is on.
///
/// The tree says `combobox` for three different things: a `<select>`, a
/// text box with suggestions (`<input role="combobox">`: every
/// autocomplete search box), and a button the page opens a list of its own
/// from. Only the first has options to choose among here; the second is
/// typed in, the third clicked. A `listbox` that is not a `<select>` is
/// the page's own list: `None`, so it is read as what it holds, its
/// options controls of their own.
fn settle_role(dom: &Dom, i: usize, role: Role) -> Option<Role> {
    let name = dom.name[i].as_str();
    match role {
        Role::ComboBox | Role::ListBox if name == "SELECT" => Some(role),
        Role::ComboBox if matches!(name, "INPUT" | "TEXTAREA") => {
            // What the element is: a text box, or a search box when it
            // says so (its type, or a `search` landmark around it).
            match dom_role(dom, i)? {
                Role::TextBox if searches(dom, i) => Some(Role::SearchBox),
                other => Some(other),
            }
        }
        // A plain text box in a search form is a search box too.
        Role::TextBox if name == "INPUT" && in_search(dom, i) => Some(Role::SearchBox),
        Role::ComboBox if editable(dom, i) => Some(Role::TextBox),
        Role::ComboBox => Some(Role::Button),
        Role::ListBox => None,
        other => Some(other),
    }
}

/// Whether the user can type in element `i` (`contenteditable`).
fn editable(dom: &Dom, i: usize) -> bool {
    dom.attr(i, "contenteditable")
        .is_some_and(|v| !v.eq_ignore_ascii_case("false"))
}

/// Whether the combo box on input `i` is a search box: it is in a search
/// form, or it says so by its name (`q`, `search`, `search_query`) or by
/// its label or placeholder (`Search`, `Search the site`).
fn searches(dom: &Dom, i: usize) -> bool {
    let named = dom.attr(i, "name").is_some_and(|name| {
        let name = name.to_ascii_lowercase();
        name == "q" || name.contains("search") || name.contains("query")
    });
    let labelled = ["aria-label", "placeholder", "title"].iter().any(|a| {
        dom.attr(i, a)
            .is_some_and(|v| v.trim().to_ascii_lowercase().starts_with("search"))
    });
    in_search(dom, i) || named || labelled
}

/// Whether element `i` is inside a search form (`role="search"`, or a
/// `<search>` element).
fn in_search(dom: &Dom, i: usize) -> bool {
    let mut at = dom.parent[i];
    while let Ok(p) = usize::try_from(at) {
        if dom.name[p] == "SEARCH"
            || dom
                .attr(p, "role")
                .is_some_and(|r| r.eq_ignore_ascii_case("search"))
        {
            return true;
        }
        at = dom.parent[p];
    }
    false
}

/// A form element's role when the AX tree has none for it.
fn dom_role(dom: &Dom, i: usize) -> Option<Role> {
    match dom.name[i].as_str() {
        "INPUT" => {
            let kind = dom.attr(i, "type").unwrap_or("text").to_ascii_lowercase();
            Some(match kind.as_str() {
                "hidden" => return None,
                "checkbox" => Role::CheckBox,
                "radio" => Role::Radio,
                "range" => Role::Slider,
                "number" => Role::SpinButton,
                "search" => Role::SearchBox,
                "password" => Role::Password,
                "button" | "submit" | "reset" | "image" => Role::Button,
                _ => Role::TextBox,
            })
        }
        "SELECT" => Some(Role::ComboBox),
        "TEXTAREA" => Some(Role::TextBox),
        "BUTTON" => Some(Role::Button),
        "A" if dom.attr(i, "href").is_some() => Some(Role::Link),
        _ => None,
    }
}

/// Where the first text shown in `cell` starts, when some text of the
/// cell keeps its spaces, or `column` is set: the cells above it in its
/// column did (a diff's empty added line has a `+` and no code). `None`
/// for a cell of ordinary text.
fn kept_text_left(dom: &Dom, cell: usize, column: bool) -> Option<f64> {
    let (mut first, mut kept, mut seen) = (None, column, 0);
    let mut stack = vec![cell];
    while let Some(n) = stack.pop() {
        let pseudo = matches!(dom.name[n].as_str(), "::BEFORE" | "::AFTER");
        if dom.kind[n] != 3 && !pseudo {
            stack.extend(dom.children[n].iter().rev());
            continue;
        }
        let Some(text) = dom.text[n].as_deref() else {
            continue;
        };
        let keeps = keeps_spaces(dom.style(n, 7));
        // (Blank text shows only where spaces are kept, on a line.)
        let blank = text.trim().is_empty();
        if !dom.shows(n)
            || dom.concealed[n]
            || text.is_empty()
            || (blank && (pseudo || !keeps || text.contains('\n')))
        {
            continue;
        }
        let Some(rect) = dom.rect(n).filter(|r| r.width > 0.0) else {
            continue;
        };
        first.get_or_insert(rect.x);
        kept |= keeps;
        seen += 1;
        if kept || seen >= 64 {
            break;
        }
    }
    first.filter(|_| kept)
}

/// Whether text of this `white-space` keeps its spaces as written.
fn keeps_spaces(white_space: &str) -> bool {
    matches!(white_space, "pre" | "pre-wrap" | "break-spaces")
}

/// A cell of the terminal, in CSS pixels, for an offset kept as spaces.
const SPACE_PX: f64 = 8.0;
/// The most spaces an offset is kept as.
const MAX_OFFSET_SPACES: usize = 16;

/// `text`, which keeps its spaces, with the spaces that place its words
/// held as no-break spaces, so nothing collapses them or wraps at them: a
/// line's indent (`line_start`: the text starts a line) and, in `code`,
/// a run of two or more inside a line. A single space between words stays
/// a space, and so do the spaces a line ends with.
fn hold_spaces(text: &str, mut line_start: bool, code: bool) -> String {
    let chars: Vec<char> = text.chars().collect();
    let blank = chars.iter().all(|&c| c == ' ');
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while at < chars.len() {
        if chars[at] != ' ' {
            line_start = chars[at] == '\n';
            out.push(chars[at]);
            at += 1;
            continue;
        }
        let end = (at..chars.len())
            .find(|&k| chars[k] != ' ')
            .unwrap_or(chars.len());
        let held = (line_start || (code && end - at >= 2))
            && match chars.get(end) {
                Some(&next) => next != '\n',
                None => blank,
            };
        out.extend(std::iter::repeat_n(
            if held { '\u{a0}' } else { ' ' },
            end - at,
        ));
        line_start = false;
        at = end;
    }
    out
}

/// Collapse whitespace across runs as a browser does: one space between
/// words, none at the ends; line breaks of the page stay.
fn tidy(runs: &mut Vec<Run>) {
    tidy_origins(runs, None);
}

fn tidy_origins(runs: &mut Vec<Run>, mut origins: Option<&mut Origins>) {
    let mut space = true;
    for (index, run) in runs.iter_mut().enumerate() {
        let mut text = String::with_capacity(run.text.len());
        let mut kept = origins.as_ref().map(|_| Vec::new());
        for (character, c) in run.text.chars().enumerate() {
            if c == '\n' {
                while text.ends_with(' ') {
                    text.pop();
                    if let Some(kept) = &mut kept {
                        kept.pop();
                    }
                }
                text.push('\n');
                space = true;
            } else if c == ' ' {
                if space {
                    continue;
                }
                text.push(' ');
                space = true;
            } else {
                text.push(c);
                space = false;
            }
            if let (Some(kept), Some(origins)) = (&mut kept, &origins) {
                kept.push(origins[index][character]);
            }
        }
        run.text = text;
        if let (Some(origins), Some(kept)) = (&mut origins, kept) {
            origins[index] = kept;
        }
    }
    while let Some(last) = runs.last_mut() {
        let trimmed = last.text.trim_end_matches([' ', '\n']).len();
        last.text.truncate(trimmed);
        if let Some(origins) = &mut origins {
            origins
                .last_mut()
                .unwrap()
                .truncate(last.text.chars().count());
        }
        if last.text.is_empty() {
            runs.pop();
            if let Some(origins) = &mut origins {
                origins.pop();
            }
        } else {
            break;
        }
    }
    for i in (0..runs.len()).rev() {
        if runs[i].text.is_empty() {
            runs.remove(i);
            if let Some(origins) = &mut origins {
                origins.remove(i);
            }
        }
    }
    if let Some(first) = runs.first_mut() {
        let count = first.text.chars().take_while(|&c| c == '\n').count();
        first.text = first.text.trim_start_matches(['\n']).to_string();
        if let Some(origins) = &mut origins {
            origins[0].drain(..count);
        }
    }
}

/// How near the viewport's top a fixed box (or the bottom of the boxes
/// pinned above it) may start and still be a top bar: about a row, in CSS
/// pixels.
const TOUCH: f64 = 24.0;
/// The tags whose box is a picture: one covers what lies wholly under it.
/// The pictures that cover what is under them. A frame (`IFRAME`, `EMBED`,
/// `OBJECT`) is not one: its document is transparent unless it paints a
/// background, so it covers only when its own box is opaque. A player's
/// overlay frame (a live stream's extensions layer, as big as the video)
/// covered the video, which was then dropped from the view and its frames
/// stopped (#890).
const PICTURE_TAGS: &[&str] = &["IMG", "VIDEO", "CANVAS", "SVG"];
/// The most covering boxes looked at, the largest first.
const MAX_COVERS: usize = 1024;

/// Whether `outer` holds all of `inner`, to a pixel.
fn holds(outer: Rect, inner: Rect) -> bool {
    inner.x >= outer.x - 1.0
        && inner.y >= outer.y - 1.0
        && inner.right() <= outer.right() + 1.0
        && inner.bottom() <= outer.bottom() + 1.0
}

/// The page's stack of boxes, read into [`Page::layers`] and each block's
/// [`Stack`]:
/// - a block in a `position: fixed` or `sticky` box (its outermost) is in
///   that box's layer. A fixed box touching the viewport's top (or the
///   boxes already pinned) is pinned, others are docked, one wholly off
///   screen is not drawn, and one taller than a quarter of the viewport
///   goes in the flow where it is on screen. A sticky box goes in the flow
///   at its static place (recovered from the box after it, as the
///   snapshot reports a stuck box where it is stuck), pinned instead when
///   that place is the page's top;
/// - a block a box painted above it covers wholly is `covered`: only a
///   box with an opaque background or a picture covers, never one of its
///   ancestors or descendants, nor a fixed or sticky one (they move);
/// - a block wholly inside a picture's box and painted above it is
///   `over` it.
fn stack(dom: &Dom, ax: &Ax<'_>, page: &mut Page) {
    page.scroll_y = dom.scroll_y;
    page.view_height = dom.view_height;
    let n = dom.parent.len();
    let parent = |i: usize| usize::try_from(dom.parent[i]).ok().filter(|&p| p < i);
    let shell = shell_bars(dom);
    // Source semantics establish a surface independently of fixed/opaque boxes.
    // The inherited fixed root still includes the container around a nested dialog.
    let declared: Vec<_> = (0..n)
        .filter(|&i| {
            if !dom.is_element(i)
                || dom.concealed[i]
                || !dom.shows(i)
                || !dom
                    .rect(i)
                    .is_some_and(|rect| rect.width > 0.0 && rect.height > 0.0)
            {
                return false;
            }
            let role = dom.attr(i, "role").unwrap_or_default();
            role.split_whitespace().any(|role| {
                role.eq_ignore_ascii_case("dialog") || role.eq_ignore_ascii_case("alertdialog")
            }) || ax
                .get(dom.backend[i])
                .and_then(|node| node["role"]["value"].as_str())
                .is_some_and(|role| matches!(role, "dialog" | "alertdialog"))
                || dom.name[i] == "DIALOG" && dom.attr(i, "open").is_some()
        })
        .collect();
    let semantic: HashSet<_> = declared.iter().copied().collect();
    let mut root: Vec<Option<usize>> = vec![None; n];
    for i in 0..n {
        root[i] = parent(i).and_then(|p| root[p]).or_else(|| {
            (dom.is_element(i)
                && dom.layout[i].is_some()
                && (matches!(dom.style(i, 14), "fixed" | "sticky")
                    || shell.contains(&i)
                    || semantic.contains(&i)))
            .then_some(i)
        });
    }
    let fixed_at = |r: usize| dom.style(r, 14) == "fixed" || shell.contains(&r);
    let index: HashMap<i64, usize> = dom
        .backend
        .iter()
        .enumerate()
        .filter(|(_, b)| **b >= 0)
        .map(|(i, &b)| (b, i))
        .collect();
    // The layers, in the order of their tops on screen.
    let mut roots: Vec<(usize, f64)> = Vec::new();
    let mut seen = HashSet::new();
    for block in &page.blocks {
        if let Some(r) = index.get(&block.node).and_then(|&i| root[i])
            && seen.insert(r)
        {
            let rect = dom.rect(r).unwrap_or_default();
            let top = if fixed_at(r) {
                rect.y - dom.scroll_y
            } else if semantic.contains(&r) {
                rect.y
            } else {
                static_top(dom, r, rect)
            };
            roots.push((r, top));
        }
    }
    roots.sort_by(|a, b| a.1.total_cmp(&b.1));
    let view = dom.view_height;
    let quarter = if view > 0.0 {
        view / 4.0
    } else {
        f64::INFINITY
    };
    let mut pinned_to = 0.0f64;
    let mut layer_of = HashMap::new();
    for (r, top) in roots {
        let rect = dom.rect(r).unwrap_or_default();
        let fixed = fixed_at(r);
        let place = if fixed && view > 0.0 && (top >= view || top + rect.height <= 0.0) {
            Place::Off
        } else if (!fixed && semantic.contains(&r)) || rect.height > quarter {
            Place::Flow
        } else if top <= pinned_to + TOUCH {
            pinned_to = pinned_to.max(top + rect.height);
            Place::Pinned
        } else if fixed {
            Place::Docked
        } else {
            Place::Flow
        };
        let top = if fixed && place == Place::Flow {
            top.max(0.0)
        } else {
            top
        };
        layer_of.insert(r, page.layers.len());
        page.layers.push(Layer {
            node: dom.backend[r],
            fixed,
            sticky: !fixed && dom.style(r, 14) == "sticky",
            rect,
            top,
            place,
        });
    }
    // A role belongs to source semantics, never inferred from a rectangle.
    // Keep the fixed root as the composited surface, including descendants
    // around a nested dialog, and avoid duplicate surfaces for one root.
    let mut dialog_roots = HashSet::new();
    for i in declared {
        let ax_node = ax.get(dom.backend[i]);
        let Some(r) = root[i] else { continue };
        let Some(&layer) = layer_of.get(&r) else {
            continue;
        };
        if page.layers[layer].place == Place::Off || !dialog_roots.insert(r) {
            continue;
        }
        let modal = dom
            .attr(i, "aria-modal")
            .is_some_and(|v| v.eq_ignore_ascii_case("true"))
            || ax_node
                .and_then(|n| property(n, "modal"))
                .and_then(Value::as_bool)
                == Some(true);
        let name = ax_node
            .and_then(|n| ax_string(n, "name"))
            .or_else(|| dom.attr(i, "aria-label").map(clean))
            .unwrap_or_default();
        let colour = dom.style(r, 3).trim().to_ascii_lowercase();
        let mut node = Some(r);
        let mut solid = fully_opaque_color(&colour);
        while let Some(at) = node {
            if number(Some(dom.style(at, 8))).is_some_and(|alpha| alpha < 1.0) {
                solid = false;
            }
            node = parent(at);
        }
        let background = solid.then_some(colour);
        let paint_order = dom.layout[r]
            .and_then(|k| dom.paint.get(k))
            .copied()
            .unwrap_or_default();
        page.overlays.push(SourceOverlay {
            node: dom.backend[i],
            layer,
            dialog: true,
            modal,
            name,
            background,
            paint_order,
            foreground: Vec::new(),
        });
    }

    let is_descendant = |ancestor: usize, mut node: usize| {
        while let Some(next) = parent(node) {
            if next == ancestor {
                return true;
            }
            node = next;
        }
        false
    };
    // Large opaque fixed boxes without dialog semantics are visual layers,
    // but never gain modal focus or a dialog accessibility role from geometry.
    for (&r, &layer) in &layer_of {
        if dialog_roots.contains(&r) || !fixed_at(r) || page.layers[layer].place != Place::Flow {
            continue;
        }
        let colour = dom.style(r, 3).trim().to_ascii_lowercase();
        let mut solid = fully_opaque_color(&colour);
        let mut node = Some(r);
        while let Some(at) = node {
            if number(Some(dom.style(at, 8))).is_some_and(|alpha| alpha < 1.0) {
                solid = false;
            }
            node = parent(at);
        }
        if !solid {
            continue;
        }
        let paint_order = dom.layout[r]
            .and_then(|k| dom.paint.get(k))
            .copied()
            .unwrap_or_default();
        let rect = page.layers[layer].rect;
        let overlaps_lower = page.blocks.iter().any(|block| {
            let Some(&i) = index.get(&block.node) else {
                return false;
            };
            let Some(order) = dom.layout[i].and_then(|k| dom.paint.get(k)).copied() else {
                return false;
            };
            !is_descendant(r, i)
                && !is_descendant(i, r)
                && order < paint_order
                && block.rect.x < rect.right()
                && rect.x < block.rect.right()
                && block.rect.y < rect.bottom()
                && rect.y < block.rect.bottom()
        });
        if !overlaps_lower {
            continue;
        }
        page.overlays.push(SourceOverlay {
            node: dom.backend[r],
            layer,
            dialog: false,
            modal: false,
            name: String::new(),
            background: Some(colour),
            paint_order,
            foreground: Vec::new(),
        });
    }
    page.overlays.sort_by_key(|dialog| dialog.paint_order);
    let order = |i: usize| dom.layout[i].and_then(|k| dom.paint.get(k)).copied();
    let under = |a: usize, mut i: usize| {
        while let Some(p) = parent(i) {
            if p == a {
                return true;
            }
            i = p;
        }
        false
    };
    let area = |r: &Rect| r.width * r.height;
    let mut covers: Vec<(usize, Rect, i64)> = (0..n)
        .filter_map(|i| {
            if !dom.is_element(i)
                || root[i].is_some()
                || matches!(dom.name[i].as_str(), "HTML" | "BODY")
                || dom.concealed[i]
                || !dom.shows(i)
            {
                return None;
            }
            let (o, rect) = (order(i)?, dom.rect(i)?);
            let picture = PICTURE_TAGS.contains(&dom.name[i].as_str());
            (rect.width >= 4.0
                && rect.height >= 4.0
                && (picture || opaque(&dom.style(i, 3).trim().to_ascii_lowercase())))
            .then_some((i, rect, o))
        })
        .collect();
    covers.sort_by(|a, b| area(&b.1).total_cmp(&area(&a.1)));
    covers.truncate(MAX_COVERS);
    let media: Vec<(usize, Rect, Option<i64>)> = page
        .media
        .iter()
        .enumerate()
        .filter_map(|(m, media)| {
            let i = *index.get(&media.node)?;
            root[i].is_none().then(|| (m, media.rect, order(i)))
        })
        .collect();
    // Each node's innermost shelf, from the shelves' own nodes.
    let shelf_at: HashMap<usize, usize> = page
        .shelves
        .iter()
        .enumerate()
        .filter_map(|(k, s)| index.get(&s.node).map(|&i| (i, k)))
        .collect();
    let mut shelf_of: Vec<Option<usize>> = vec![None; n];
    for i in 0..n {
        shelf_of[i] = shelf_at
            .get(&i)
            .copied()
            .or_else(|| parent(i).and_then(|p| shelf_of[p]));
    }
    for block in &mut page.blocks {
        let Some(&i) = index.get(&block.node) else {
            continue;
        };
        block.stack.shelf = shelf_of[i];
        if let Some(r) = root[i] {
            block.stack.layer = layer_of.get(&r).copied();
            continue;
        }
        let (Some(o), rect) = (order(i), block.rect) else {
            continue;
        };
        if rect.width <= 0.0 || rect.height <= 0.0 {
            continue;
        }
        block.stack.covered = covers.iter().any(|&(c, by, co)| {
            co > o && c != i && holds(by, rect) && !under(c, i) && !under(i, c)
        });
        if block.stack.covered {
            continue;
        }
        block.stack.over = media
            .iter()
            .filter(|(m, by, mo)| {
                // As big as the picture counts, to holds' pixel (a
                // player's overlay frame is its video's box, rounded),
                // but only over one painted strictly before it: two boxes
                // as big as each other in one paint order would each lie
                // over the other, and neither would be drawn.
                let larger = area(by) > area(&rect);
                page.media[*m].node != block.node
                    && mo.is_some_and(|mo| if larger { mo <= o } else { mo < o })
                    && area(by) >= area(&rect) * 0.99
                    && holds(*by, rect)
            })
            // The smallest; of pictures as big, the one painted last: a
            // player's video over its poster image, not the poster it
            // hides (#890).
            .min_by(|a, b| area(&a.1).total_cmp(&area(&b.1)).then(b.2.cmp(&a.2)))
            .map(|(m, _, _)| *m);
    }
    // Preserve ordinary blocks above a fixed surface that can overlap it
    // horizontally while scrolling. They remain in the underlay; this bounded association allows
    // their visible cells and hit targets to be painted in source order.
    let mut foreground = Vec::new();
    for block in &page.blocks {
        let Some(&i) = index.get(&block.node) else {
            continue;
        };
        let Some(paint) = order(i) else { continue };
        if block.stack.layer.is_some() || block.stack.covered {
            continue;
        }
        let rect = block.rect;
        for (owner, overlay) in page.overlays.iter().enumerate() {
            let surface = page.layers[overlay.layer].rect;
            if paint > overlay.paint_order && rect.x < surface.right() && surface.x < rect.right() {
                foreground.push((owner, paint, block.node));
            }
        }
    }
    foreground.sort_by_key(|(_, paint, _)| *paint);
    for (owner, _, node) in foreground {
        page.overlays[owner].foreground.push(node);
    }
}

/// The bars of an app shell: a page that does not scroll itself (its
/// content fits the viewport) but scrolls its main box (`overflow-y: auto`
/// or `scroll`, the largest that overflows, at least a quarter of the
/// viewport) keeps the boxes above and under that box on screen, as if
/// fixed: a site's top bar and its bottom sign-up bar. They are the boxes
/// beside the main box's ancestors, wholly above or wholly under it.
fn shell_bars(dom: &Dom) -> HashSet<usize> {
    let view = dom.view_height;
    let mut bars = HashSet::new();
    let Some(page) = dom.rect(0) else {
        return bars;
    };
    if view <= 0.0 || dom.height > view + 1.0 {
        return bars;
    }
    let area = |r: Rect| r.width * r.height;
    let main = (0..dom.parent.len())
        .filter(|&i| dom.is_element(i) && matches!(dom.style(i, 10), "auto" | "scroll"))
        .filter_map(|i| Some((i, dom.rect(i)?)))
        .filter(|&(_, r)| area(r) >= area(page) / 4.0)
        .filter(|&(i, r)| {
            dom.descendants(i)
                .iter()
                .any(|&d| dom.rect(d).is_some_and(|b| b.bottom() > r.bottom() + 1.0))
        })
        .max_by(|a, b| area(a.1).total_cmp(&area(b.1)));
    let Some((main, rect)) = main else {
        return bars;
    };
    let mut on_chain = main;
    while let Some(up) = usize::try_from(dom.parent[on_chain])
        .ok()
        .filter(|&p| p < on_chain)
    {
        for &c in &dom.children[up] {
            if c == on_chain || !dom.is_element(c) || dom.stacked[c] {
                continue;
            }
            if let Some(b) = dom.rect(c)
                && b.height > 0.0
                && (b.bottom() <= rect.y + 1.0 || b.y >= rect.bottom() - 1.0)
            {
                bars.insert(c);
            }
        }
        on_chain = up;
    }
    bars
}

/// Where sticky box `r` sits in the flow when the page is at its top: as
/// reported when the page is not scrolled; else the top of the next box in
/// the flow under it less its height, or the bottom of the one before it,
/// or its parent's top; never under where it is now.
fn static_top(dom: &Dom, r: usize, rect: Rect) -> f64 {
    if dom.scroll_y <= 0.0 {
        return rect.y;
    }
    let Some(p) = usize::try_from(dom.parent[r]).ok().filter(|&p| p < r) else {
        return rect.y;
    };
    let in_flow = |s: usize| {
        s != r
            && dom.is_element(s)
            && !matches!(dom.style(s, 14), "absolute" | "fixed" | "sticky")
            && dom
                .rect(s)
                .is_some_and(|b| b.height > 0.0 && b.x < rect.right() && rect.x < b.right())
    };
    let siblings = &dom.children[p];
    let at = siblings.iter().position(|&s| s == r).unwrap_or(0);
    let top = if let Some(&next) = siblings[at..].iter().find(|&&s| in_flow(s)) {
        dom.rect(next).map_or(rect.y, |b| b.y - rect.height)
    } else if let Some(&before) = siblings[..at].iter().rev().find(|&&s| in_flow(s)) {
        dom.rect(before).map_or(rect.y, |b| b.bottom())
    } else {
        dom.rect(p).map_or(rect.y, |b| b.y)
    };
    top.min(rect.y)
}

/// The page in `snapshot`, its control revisions kept in `revisions`.
#[doc(hidden)]
pub fn build(snapshot: &PageSnapshot, revisions: &mut Revisions) -> Page {
    build_with(snapshot, revisions, &HashSet::new())
}

/// [`build`], with the scroll boxes the page has appended entries to,
/// as the engine saw them: they are live logs too.
#[doc(hidden)]
pub fn build_with(
    snapshot: &PageSnapshot,
    revisions: &mut Revisions,
    appended: &HashSet<NodeId>,
) -> Page {
    build_parts(snapshot, revisions, appended, false).0
}

/// Build an immutable page paired with its exact source relationships.
#[doc(hidden)]
pub fn build_source(snapshot: &PageSnapshot, revisions: &mut Revisions) -> SourcePage {
    build_source_with(snapshot, revisions, &HashSet::new())
}

/// [`build_source`], recognizing the engine's appended scroll boxes as live logs.
#[doc(hidden)]
pub fn build_source_with(
    snapshot: &PageSnapshot,
    revisions: &mut Revisions,
    appended: &HashSet<NodeId>,
) -> SourcePage {
    let (page, relations) = build_parts(snapshot, revisions, appended, true);
    SourcePage {
        page: Arc::new(page),
        relations: Arc::new(relations.unwrap()),
    }
}

fn build_parts(
    snapshot: &PageSnapshot,
    revisions: &mut Revisions,
    appended: &HashSet<NodeId>,
    source: bool,
) -> (Page, Option<source::SourceRelations>) {
    let dom = Dom::parse(&snapshot.dom);
    let ax = Ax::parse(&snapshot.ax);
    let root = dom.backend.first().copied().unwrap_or(-1);
    let document = revisions.document(&dom.url, root);
    let mut walker = Walker {
        source: source.then(Extraction::default),
        dom: &dom,
        ax: &ax,
        page: Page {
            url: truncate(&clean(&dom.url), 4096),
            title: truncate(&clean(&dom.title), 500),
            document,
            width: dom.width,
            height: dom.height,
            has_ax: !ax.by_node.is_empty(),
            background: page_background(&dom),
            ..Page::default()
        },
        runs: Vec::new(),
        rect: None,
        last: None,
        last_text: (false, 0),
        kept_origin: None,
        gap: false,
        contents: Vec::new(),
        marker: None,
        by_node: HashMap::new(),
        revisions,
        appended,
        icons: Vec::new(),
    };
    let top = Context {
        kind: BlockKind::Paragraph,
        frame: Rect::default(),
        node: root,
        bold: false,
        italic: false,
        code: false,
        pre: false,
        quote: 0,
        depth: 0,
        control: None,
        silent: false,
        region: None,
        aria_hidden: false,
        name_only: false,
        twin: None,
    };
    if !dom.parent.is_empty() {
        walker.walk(0, &top);
    }
    walker.flush(&top);
    let contents = std::mem::take(&mut walker.contents);
    let icons = std::mem::take(&mut walker.icons);
    let mut page = walker.page;
    // An icon inside a link or a button that has words of its own (text
    // of the page, beside the icon or under it) is decoration.
    // So is a drawing in a heading that has words of its own.
    let worded: HashSet<Holder> = page
        .blocks
        .iter()
        .flat_map(|b| {
            let heading = matches!(b.kind, BlockKind::Heading(_)).then_some(b.node);
            b.runs.iter().map(move |r| (heading, r))
        })
        .filter(|(_, r)| r.picture.is_none() && !r.text.trim().is_empty())
        .flat_map(|(heading, r)| {
            [
                r.control.map(Holder::Control),
                heading.filter(|_| r.control.is_none()).map(Holder::Heading),
            ]
        })
        .flatten()
        .collect();
    page.word_icons = icons
        .into_iter()
        .filter(|(_, holder)| worded.contains(holder))
        .map(|(media, _)| media)
        .collect();
    stack(&dom, &ax, &mut page);
    grounds(&dom, &mut page);
    page.article = article(&page, &contents);
    // A landmark with a field or a live log in it is not only links: it
    // never collapses.
    for block in &page.blocks {
        let busy = match &block.kind {
            BlockKind::Log(_) => true,
            BlockKind::Control(c) => page.controls[*c].role.is_text(),
            _ => false,
        };
        if let (true, Some(r)) = (busy, block.region) {
            page.regions[r].collapsible = false;
        }
    }
    let relations = walker.source.map(|s| s.finish(&dom, &page));
    (page, relations)
}

/// Of a log's boxes `mine`, the one its entries are in: the only one, or
/// the one with many children (eight or more, three for each box beside
/// it) where each other has a quarter as many or fewer, as a chat's
/// greeting or spacer sits beside the list of its messages. Else none:
/// `mine` are the entries. The isolated world's `live.root` decides the
/// same way.
fn holder(mine: &[usize], children: &dyn Fn(usize) -> usize) -> Option<usize> {
    if let [only] = mine {
        return Some(*only);
    }
    let counts: Vec<usize> = mine.iter().map(|&c| children(c)).collect();
    let most = counts.iter().copied().max()?;
    let unique = counts.iter().filter(|&&n| n == most).count() == 1;
    let small = counts.iter().all(|&n| n == most || n * 4 <= most);
    (most >= 8 && unique && small && most >= 3 * mine.len())
        .then(|| mine[counts.iter().position(|&n| n == most).unwrap()])
}

#[cfg(test)]
mod tests {
    include!("model/source_projection_tests.rs");
    use super::*;
    use serde_json::json;

    /// The nightly `noctiluca_model` fuzz target's finding (2026-12-07 to
    /// 2026-12-19): a snapshot with no nodes (JSON that is not a snapshot,
    /// a document with no `parentIndex`) asked for node 0's box, an index
    /// out of bounds. It is an empty page.
    #[test]
    fn a_snapshot_with_no_nodes_is_an_empty_page() {
        for dom in [
            json!(null),
            json!(0),
            json!("P"),
            json!([]),
            json!({}),
            json!({"documents": []}),
            json!({"documents": [{}], "strings": []}),
            json!({"documents": [{"nodes": {"parentIndex": []}}], "strings": []}),
            // Layout rows for nodes the snapshot does not have.
            json!({"documents": [{
                "nodes": {"nodeName": [0], "nodeType": [1]},
                "layout": {"nodeIndex": [0, 1], "bounds": [[0, 0, 10, 10]], "styles": [[0]]},
            }], "strings": ["block"]}),
        ] {
            let snapshot = PageSnapshot {
                dom: dom.clone(),
                ax: json!(null),
            };
            let page = build(&snapshot, &mut Revisions::new());
            assert!(page.blocks.is_empty(), "{dom}");
            assert_eq!(page.text(), "", "{dom}");
            assert_eq!(page.view_height, 0.0, "{dom}");
            let source = build_source(&snapshot, &mut Revisions::new());
            assert!(source.page.blocks.is_empty(), "{dom}");
        }
    }

    /// Found by the same target once the first finding was fixed
    /// (2026-12-20, locally): a parent index past the nodes, or one that
    /// is not before its child, was followed up the tree, out of bounds
    /// or round a cycle. Such a node has no parent.
    #[test]
    fn a_parent_that_is_not_before_its_child_is_no_parent() {
        let strings = json!(["#document", "FORM", "INPUT", "A", "/x"]);
        for parents in [
            json!([21, 0, 1, 1]),
            json!([-1, 9, 1, 1]),
            json!([-1, 2, 1, 1]),
            json!([-1, 1, 2, 3]),
            json!([0, 0, 3, 2]),
            json!([-1, 0, 1, i64::MAX]),
            json!([-1, 0, 1, i64::MIN]),
        ] {
            let dom = json!({"documents": [{
                "nodes": {
                    "parentIndex": parents,
                    "nodeType": [9, 1, 1, 1],
                    "nodeName": [0, 1, 2, 3],
                    "backendNodeId": [1, 2, 3, 4],
                    "attributes": [[], [], [], [3, 4]],
                },
                "layout": {
                    "nodeIndex": [0, 1, 2, 3],
                    "bounds": [[0, 0, 800, 600], [0, 0, 800, 40], [0, 0, 200, 20], [0, 20, 200, 20]],
                    "styles": [[], [], [], []],
                },
            }], "strings": strings});
            let snapshot = PageSnapshot {
                dom,
                ax: json!(null),
            };
            let page = build(&snapshot, &mut Revisions::new());
            let _ = page.text();
            let _ = build_source(&snapshot, &mut Revisions::new());
        }
    }

    #[test]
    fn scrollback_keeps_only_what_the_page_dropped_from_the_start() {
        let log = |keys: &[u64]| Log {
            node: 7,
            kind: LogKind::Log,
            rect: Rect::default(),
            label: String::new(),
            entries: keys
                .iter()
                .map(|&key| Entry {
                    key,
                    runs: vec![Run::plain(format!("line {key}"))],
                })
                .collect(),
            first_shown: None,
        };
        let keys = |log: &Log| log.entries.iter().map(|e| e.key).collect::<Vec<_>>();
        let before = log(&[1, 2, 3, 4]);
        // Trimmed from the start, a line added: the trimmed stay.
        let mut next = log(&[3, 4, 5]);
        keep_scrollback(&before, &mut next);
        assert_eq!(keys(&next), [1, 2, 3, 4, 5]);
        // One removed from the middle (a moderator's): it goes.
        let mut next = log(&[1, 2, 4, 5]);
        keep_scrollback(&before, &mut next);
        assert_eq!(keys(&next), [1, 2, 4, 5]);
        // The list made anew, its oldest dropped: its words line up.
        let mut next = log(&[13, 14]);
        next.entries[0].runs = vec![Run::plain("line 3")];
        next.entries[1].runs = vec![Run::plain("line 4")];
        keep_scrollback(&before, &mut next);
        assert_eq!(keys(&next), [1, 2, 13, 14]);
        // Older lines loaded above, or other lines: the page's.
        for page in [&[0, 1, 2, 3, 4][..], &[8, 9], &[]] {
            let mut next = log(page);
            keep_scrollback(&before, &mut next);
            assert_eq!(keys(&next), page);
        }
        // Another log: untouched.
        let mut other = log(&[3, 4]);
        other.node = 8;
        keep_scrollback(&before, &mut other);
        assert_eq!(keys(&other), [3, 4]);
        // At most MAX_ENTRIES, the newest.
        let long = log(&(0..MAX_ENTRIES as u64).collect::<Vec<_>>());
        let mut next = log(&(300..MAX_ENTRIES as u64).chain([9999]).collect::<Vec<_>>());
        keep_scrollback(&long, &mut next);
        assert_eq!(next.entries.len(), MAX_ENTRIES);
        assert_eq!(next.entries.last().unwrap().key, 9999);
        assert_eq!(next.entries[0].key, 1);
    }

    #[test]
    fn scrollback_kept_binds_no_control_of_the_new_page() {
        let entry = |key: u64, control: usize| Entry {
            key,
            runs: vec![Run {
                control: Some(control),
                ..Run::plain(format!("link {key}"))
            }],
        };
        let log = |entries: Vec<Entry>| Log {
            node: 7,
            kind: LogKind::Log,
            rect: Rect::default(),
            label: String::new(),
            entries,
            first_shown: None,
        };
        // Two linked messages; the first leaves the page, and the second's
        // link is control 0 of the new snapshot.
        let before = log(vec![entry(1, 0), entry(2, 1)]);
        let mut next = log(vec![entry(2, 0)]);
        keep_scrollback(&before, &mut next);
        let controls: Vec<_> = next.entries.iter().map(|e| e.runs[0].control).collect();
        assert_eq!(controls, [None, Some(0)]);
    }

    /// A snapshot as Chrome shapes one, from a list of nodes: (parent,
    /// type, name, value, attributes, layout: (display, bounds), text).
    struct Fake {
        strings: Vec<String>,
        parent: Vec<i64>,
        kind: Vec<i64>,
        name: Vec<i64>,
        value: Vec<i64>,
        backend: Vec<i64>,
        attrs: Vec<Vec<i64>>,
        layout: Vec<i64>,
        styles: Vec<Vec<i64>>,
        bounds: Vec<Vec<f64>>,
        text: Vec<i64>,
        input_value: (Vec<i64>, Vec<i64>),
    }

    impl Fake {
        fn new() -> Fake {
            let mut fake = Fake {
                strings: Vec::new(),
                parent: Vec::new(),
                kind: Vec::new(),
                name: Vec::new(),
                value: Vec::new(),
                backend: Vec::new(),
                attrs: Vec::new(),
                layout: Vec::new(),
                styles: Vec::new(),
                bounds: Vec::new(),
                text: Vec::new(),
                input_value: (Vec::new(), Vec::new()),
            };
            fake.node(-1, 9, "#document", None, &[], Some("block"));
            fake
        }

        fn s(&mut self, text: &str) -> i64 {
            if let Some(i) = self.strings.iter().position(|s| s == text) {
                return i as i64;
            }
            self.strings.push(text.to_string());
            self.strings.len() as i64 - 1
        }

        /// Add a node; `display` `None` means no layout box.
        fn node(
            &mut self,
            parent: i64,
            kind: i64,
            name: &str,
            value: Option<&str>,
            attrs: &[(&str, &str)],
            display: Option<&str>,
        ) -> i64 {
            let index = self.parent.len() as i64;
            self.parent.push(parent);
            self.kind.push(kind);
            let n = self.s(name);
            self.name.push(n);
            let v = value.map_or(-1, |v| self.s(v));
            self.value.push(v);
            self.backend.push(100 + index);
            let a = attrs
                .iter()
                .flat_map(|(k, v)| [*k, *v])
                .collect::<Vec<_>>()
                .into_iter()
                .map(|t| self.s(t))
                .collect();
            self.attrs.push(a);
            if let Some(display) = display {
                self.layout.push(index);
                let style = vec![
                    self.s(display),
                    self.s("visible"),
                    self.s(""),
                    self.s(""),
                    self.s("400"),
                    self.s("normal"),
                    self.s(""),
                    self.s("normal"),
                    self.s("1"),
                ];
                self.styles.push(style);
                // The document's own box is the window, as in a snapshot of
                // Chrome's: the size `snapshot` gives as the content's.
                self.bounds.push(if index == 0 {
                    vec![0.0, 0.0, 1000.0, 800.0]
                } else {
                    vec![0.0, index as f64 * 20.0, 100.0, 18.0]
                });
                let t = if kind == 3 { v } else { -1 };
                self.text.push(t);
            }
            index
        }

        fn el(&mut self, parent: i64, name: &str, attrs: &[(&str, &str)], display: &str) -> i64 {
            self.node(parent, 1, name, None, attrs, Some(display))
        }

        fn text(&mut self, parent: i64, text: &str) -> i64 {
            self.node(parent, 3, "#text", Some(text), &[], Some("inline"))
        }

        fn snapshot(&self) -> Value {
            json!({
                "strings": self.strings,
                "documents": [{
                    "documentURL": 0, "title": 0,
                    "contentWidth": 1000, "contentHeight": 800,
                    "nodes": {
                        "parentIndex": self.parent, "nodeType": self.kind,
                        "nodeName": self.name, "nodeValue": self.value,
                        "backendNodeId": self.backend, "attributes": self.attrs,
                        "inputValue": {"index": self.input_value.0, "value": self.input_value.1},
                        "inputChecked": {"index": []}, "optionSelected": {"index": []},
                    },
                    "layout": {"nodeIndex": self.layout, "styles": self.styles,
                               "bounds": self.bounds, "text": self.text},
                }],
            })
        }

        fn page(&self, ax: Value) -> Page {
            let snapshot = PageSnapshot {
                dom: self.snapshot(),
                ax,
            };
            build(&snapshot, &mut Revisions::new())
        }
    }

    /// The role of the one element `name` with `attrs` that the
    /// accessibility tree calls `ax_role`, inside `around` (an element's
    /// name and attributes) when given.
    fn settled(
        name: &str,
        attrs: &[(&str, &str)],
        ax_role: &str,
        around: Option<(&str, &[(&str, &str)])>,
    ) -> Vec<Role> {
        let mut f = Fake::new();
        let html = f.el(0, "HTML", &[], "block");
        let body = f.el(html, "BODY", &[], "block");
        let parent = match around {
            Some((name, attrs)) => f.el(body, name, attrs, "block"),
            None => body,
        };
        let node = f.el(parent, name, attrs, "inline-block");
        if !matches!(name, "INPUT" | "TEXTAREA" | "SELECT") {
            f.text(node, "Sort by");
        }
        let page = f.page(json!({"nodes": [{
            "backendDOMNodeId": 100 + node,
            "role": {"value": ax_role},
            "name": {"value": "Search"},
        }]}));
        page.controls.iter().map(|c| c.role.clone()).collect()
    }

    /// A block's text, its runs joined.
    fn texts(runs: &[Run]) -> String {
        runs.iter().map(|r| r.text.as_str()).collect()
    }

    #[test]
    fn a_box_in_a_line_keeps_a_space_and_a_block_inside_one_is_no_trouble() {
        // A kicker set as a box in the line, right against the headline.
        let mut f = Fake::new();
        let html = f.el(0, "HTML", &[], "block");
        let body = f.el(html, "BODY", &[], "block");
        let heading = f.el(body, "H3", &[], "block");
        let kicker = f.el(heading, "DIV", &[], "inline-block");
        f.text(kicker, "War briefing");
        let title = f.el(heading, "SPAN", &[], "inline");
        f.text(title, "Talks resume");
        let page = f.page(Value::Null);
        assert_eq!(texts(&page.blocks[0].runs), "War briefing Talks resume");
        // Letters set one a box are a word, not letters apart.
        let mut f = Fake::new();
        let html = f.el(0, "HTML", &[], "block");
        let body = f.el(html, "BODY", &[], "block");
        let p = f.el(body, "P", &[], "block");
        for letter in ["G", "l", "o", "w"] {
            let span = f.el(p, "SPAN", &[], "inline-block");
            f.text(span, letter);
        }
        assert_eq!(texts(&f.page(Value::Null).blocks[0].runs), "Glow");
        // A block inside such a box ends the line gathered before it: the
        // text before is a block of its own, and nothing is indexed past
        // it (a real page of this shape stopped the reader's thread).
        let mut f = Fake::new();
        let html = f.el(0, "HTML", &[], "block");
        let body = f.el(html, "BODY", &[], "block");
        let p = f.el(body, "DIV", &[], "block");
        f.text(p, "Before the box");
        let inline = f.el(p, "SPAN", &[], "inline-block");
        let inner = f.el(inline, "DIV", &[], "block");
        f.text(inner, "A block in it");
        f.text(inline, "and after");
        let page = f.page(Value::Null);
        let all: Vec<String> = page.blocks.iter().map(|b| texts(&b.runs)).collect();
        assert_eq!(all.concat().matches("A block in it").count(), 1, "{all:?}");
        assert!(all.iter().any(|t| t.contains("Before the box")), "{all:?}");
    }

    #[test]
    fn a_combo_box_is_what_its_element_is_used_as() {
        // An autocomplete search box (a video site's, a docs site's, every site
        // search): a text box with suggestions, typed in.
        assert_eq!(
            settled("INPUT", &[("role", "combobox")], "combobox", None),
            [Role::TextBox]
        );
        assert_eq!(
            settled("INPUT", &[("type", "text")], "combobox", None),
            [Role::TextBox]
        );
        // … a search box when its type or its form says so.
        assert_eq!(
            settled("INPUT", &[("type", "search")], "combobox", None),
            [Role::SearchBox]
        );
        assert_eq!(
            settled(
                "INPUT",
                &[("name", "q")],
                "combobox",
                Some(("FORM", &[("role", "search")]))
            ),
            [Role::SearchBox]
        );
        assert_eq!(
            settled("INPUT", &[], "combobox", Some(("SEARCH", &[]))),
            [Role::SearchBox]
        );
        // … or its name or its placeholder does (`search_query`).
        assert_eq!(
            settled("INPUT", &[("name", "search_query")], "combobox", None),
            [Role::SearchBox]
        );
        assert_eq!(
            settled(
                "INPUT",
                &[("placeholder", "Search the docs")],
                "combobox",
                None
            ),
            [Role::SearchBox]
        );
        // A plain text box in a search form is one as well.
        assert_eq!(
            settled(
                "INPUT",
                &[],
                "textbox",
                Some(("FORM", &[("role", "search")]))
            ),
            [Role::SearchBox]
        );
        assert_eq!(settled("TEXTAREA", &[], "combobox", None), [Role::TextBox]);
        // An editable box the page made its combo box.
        assert_eq!(
            settled("DIV", &[("contenteditable", "true")], "combobox", None),
            [Role::TextBox]
        );
        // A button that opens the page's own list: clicked.
        assert_eq!(
            settled("DIV", &[("role", "combobox")], "combobox", None),
            [Role::Button]
        );
        assert_eq!(
            settled("BUTTON", &[], "comboBoxMenuButton", None),
            [Role::Button]
        );
        // A real select keeps its options.
        assert_eq!(settled("SELECT", &[], "combobox", None), [Role::ComboBox]);
        assert_eq!(
            settled("SELECT", &[], "comboBoxSelect", None),
            [Role::ComboBox]
        );
        assert_eq!(
            settled("SELECT", &[("multiple", "")], "listbox", None),
            [Role::ListBox]
        );
        // The page's own list is read as what it holds; each of its
        // options (a suggestion) is chosen with a click.
        assert_eq!(settled("UL", &[("role", "listbox")], "listbox", None), []);
        assert_eq!(
            settled("LI", &[("role", "option")], "option", None),
            [Role::MenuItem]
        );
        // The plain roles are unchanged.
        assert_eq!(settled("INPUT", &[], "textbox", None), [Role::TextBox]);
        assert_eq!(
            settled("INPUT", &[("type", "search")], "searchbox", None),
            [Role::SearchBox]
        );
        assert_eq!(
            settled("INPUT", &[("type", "password")], "textbox", None),
            [Role::Password]
        );
    }

    /// A page with a menu, then a main part holding `articles` articles
    /// of `paragraphs` paragraphs each, then a footer.
    fn site(articles: usize, paragraphs: usize) -> Page {
        let mut f = Fake::new();
        let html = f.el(0, "HTML", &[], "block");
        let body = f.el(html, "BODY", &[], "block");
        let nav = f.el(body, "NAV", &[], "block");
        for name in ["World", "Science", "Weather"] {
            let link = f.el(nav, "A", &[("href", "/section")], "inline");
            f.text(link, name);
        }
        let main = f.el(body, "MAIN", &[], "block");
        let title = f.el(main, "H1", &[], "block");
        f.text(title, "The glowing coast");
        for a in 0..articles {
            let article = f.el(main, "ARTICLE", &[], "block");
            let heading = f.el(article, "H2", &[], "block");
            let link = f.el(heading, "A", &[("href", "/story")], "inline");
            f.text(link, &format!("Story {a}"));
            for p in 0..paragraphs {
                let paragraph = f.el(article, "P", &[], "block");
                f.text(
                    paragraph,
                    &format!(
                        "Paragraph {p} of story {a}: last night the bay lit up blue, and \
                         every wave that broke left a line of light along the whole of \
                         the beach, from the harbour wall to the point, until the tide \
                         turned and carried the bloom back out to sea before sunrise."
                    ),
                );
            }
        }
        let footer = f.el(body, "FOOTER", &[], "block");
        let small = f.el(footer, "P", &[], "block");
        f.text(small, "About this site");
        f.page(Value::Null)
    }

    #[test]
    fn the_article_is_the_box_that_holds_the_pages_prose() {
        let text = |page: &Page, (from, end): (usize, usize)| -> String {
            page.blocks[from..end]
                .iter()
                .flat_map(|b| b.runs.iter().map(|r| r.text.as_str()))
                .collect::<Vec<_>>()
                .join(" ")
        };
        // One article of several paragraphs: it, with the headline the
        // page put just outside its box; not the menu, not the footer.
        let page = site(1, 4);
        let article = text(&page, page.article.expect("an article"));
        assert!(article.starts_with("The glowing coast"), "{article}");
        assert!(article.contains("Paragraph 3 of story 0"));
        assert!(!article.contains("World") && !article.contains("About this site"));
        // A front page: many cards, each an `<article>` of a line or two.
        // None of them is the page's article, and its main part is not
        // an article's worth of prose either.
        assert_eq!(site(8, 0).article, None);
        // Several articles of prose in one main part (a feed): the main
        // part, since no one of them is most of it.
        let page = site(3, 2);
        let feed = text(&page, page.article.expect("the main part"));
        assert!(
            feed.contains("story 0") && feed.contains("story 2"),
            "{feed}"
        );
        assert!(!feed.contains("About this site"));
        // A page that says nothing of the kind has none.
        let mut f = Fake::new();
        let html = f.el(0, "HTML", &[], "block");
        let body = f.el(html, "BODY", &[], "block");
        let p = f.el(body, "P", &[], "block");
        f.text(p, &"Words and words. ".repeat(80));
        assert_eq!(f.page(Value::Null).article, None);
    }

    #[test]
    fn the_reader_shows_the_article_alone_at_a_measure() {
        use crate::layout::{Marks, Piece, READER_MEASURE, reader, reader_margin};
        let page = site(1, 4);
        let read = |marks: &Marks| -> Vec<String> {
            reader(&page, 200, marks)
                .into_iter()
                .flat_map(|piece| match piece {
                    Piece::Text(lines) => lines,
                    _ => Vec::new(),
                })
                .map(|line| line.plain())
                .collect()
        };
        let lines = read(&Marks::default());
        // Its headline first, then its paragraphs; no menu, no footer.
        assert_eq!(lines[0], "The glowing coast");
        assert!(lines.iter().any(|l| l.contains("Paragraph 3 of story 0")));
        assert!(!lines.iter().any(|l| l.contains("World")), "{lines:#?}");
        assert!(!lines.iter().any(|l| l.contains("About this site")));
        // In 200 columns its lines are still a reader's measure, and the
        // view leaves the margin that centres them.
        assert!(lines.iter().all(|l| l.chars().count() <= READER_MEASURE));
        assert!(
            lines
                .iter()
                .any(|l| l.chars().count() > READER_MEASURE - 12)
        );
        assert_eq!(reader_margin(200), 60);
        assert_eq!(reader_margin(80), 0);
        // With the adaptations off, the whole page, in its source's order.
        let whole = read(&Marks {
            adapt: crate::adapt::Adapt::none(),
            ..Marks::default()
        });
        assert!(whole.iter().any(|l| l.contains("World")));
        assert!(whole.iter().any(|l| l.contains("About this site")));
    }

    #[test]
    fn a_list_laid_out_as_a_table_reads_as_lines() {
        use crate::layout::{Marks, Piece, reader};
        // A rank, an arrow's empty cell and a title; then a row with only
        // its last cell filled; then a spacer row.
        let mut f = Fake::new();
        let html = f.el(0, "HTML", &[], "block");
        let body = f.el(html, "BODY", &[], "block");
        let table = f.el(body, "TABLE", &[], "table");
        for n in 1..=3 {
            let row = f.el(table, "TR", &[], "table-row");
            let rank = f.el(row, "TD", &[], "table-cell");
            f.text(rank, &format!("{n}."));
            f.el(row, "TD", &[], "table-cell");
            let title = f.el(row, "TD", &[], "table-cell");
            f.text(
                title,
                &format!("A story with a title of some length, number {n}"),
            );
            let row = f.el(table, "TR", &[], "table-row");
            f.el(row, "TD", &[("colspan", "2")], "table-cell");
            let sub = f.el(row, "TD", &[], "table-cell");
            f.text(sub, &format!("{n}0 points by someone"));
            let spacer = f.el(table, "TR", &[], "table-row");
            f.el(spacer, "TD", &[], "table-cell");
        }
        let page = f.page(Value::Null);
        let lines: Vec<String> = reader(&page, 60, &Marks::default())
            .into_iter()
            .flat_map(|piece| match piece {
                Piece::Text(lines) => lines,
                _ => Vec::new(),
            })
            .map(|line| line.plain())
            .collect();
        assert_eq!(
            lines,
            [
                "1. A story with a title of some length, number 1",
                "   10 points by someone",
                "2. A story with a title of some length, number 2",
                "   20 points by someone",
                "3. A story with a title of some length, number 3",
                "   30 points by someone",
            ],
            "{lines:#?}"
        );
    }

    #[test]
    fn a_link_in_the_hanging_column_stays_a_control() {
        use crate::layout::{Marks, Piece, reader};
        // A headerless ragged table whose first column is a short link.
        let mut f = Fake::new();
        let html = f.el(0, "HTML", &[], "block");
        let body = f.el(html, "BODY", &[], "block");
        let table = f.el(body, "TABLE", &[], "table");
        for n in 1..=2 {
            let row = f.el(table, "TR", &[], "table-row");
            let first = f.el(row, "TD", &[], "table-cell");
            let link = f.el(first, "A", &[("href", "/go")], "inline");
            f.text(link, "Go");
            f.el(row, "TD", &[], "table-cell");
            let title = f.el(row, "TD", &[], "table-cell");
            f.text(title, &format!("A place worth going to, number {n}"));
        }
        let page = f.page(Value::Null);
        let lines: Vec<_> = reader(&page, 60, &Marks::default())
            .into_iter()
            .flat_map(|piece| match piece {
                Piece::Text(lines) => lines,
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(lines[0].plain(), "Go A place worth going to, number 1");
        for line in &lines {
            let go = line
                .spans
                .iter()
                .find(|s| s.text == "Go")
                .expect("the link");
            assert!(go.control.is_some(), "{line:?}");
        }
    }

    #[test]
    fn an_article_inside_a_table_cell_names_no_blocks() {
        // The cell's blocks fold into its text, so the article's range
        // goes with them: the page reads, and has no article.
        let mut f = Fake::new();
        let html = f.el(0, "HTML", &[], "block");
        let body = f.el(html, "BODY", &[], "block");
        let table = f.el(body, "TABLE", &[], "table");
        let row = f.el(table, "TR", &[], "table-row");
        let cell = f.el(row, "TD", &[], "table-cell");
        let article = f.el(cell, "ARTICLE", &[], "block");
        for n in 0..3 {
            let p = f.el(article, "P", &[], "block");
            f.text(
                p,
                &format!("Paragraph {n}. {}", "Words and words. ".repeat(20)),
            );
        }
        let page = f.page(Value::Null);
        assert_eq!(page.article, None);
    }

    fn clip_style(f: &mut Fake, node: i64, at: usize, value: &str) {
        let k = f.layout.iter().position(|&n| n == node).unwrap();
        let empty = f.s("");
        let value = f.s(value);
        let count = f.styles[k].len().max(16).max(at + 1);
        f.styles[k].resize(count, empty);
        f.styles[k][at] = value;
    }

    fn clip_bounds(f: &mut Fake, node: i64, bounds: [f64; 4]) {
        let k = f.layout.iter().position(|&n| n == node).unwrap();
        f.bounds[k] = bounds.to_vec();
        clip_style(f, node, 14, "static");
    }

    fn clip_link(f: &mut Fake, parent: i64, text: &str, bounds: [f64; 4]) -> (i64, i64) {
        let link = f.el(parent, "A", &[("href", "/story")], "block");
        clip_bounds(f, link, bounds);
        let words = f.text(link, text);
        clip_bounds(f, words, bounds);
        let image = f.el(link, "IMG", &[("src", "/photo.png")], "block");
        clip_bounds(f, image, bounds);
        (100 + link, 100 + image)
    }

    #[test]
    fn overflow_clip_margin_requires_known_zero_before_rejecting_content() {
        for (margin, retained) in [
            (Some("40px"), true),
            (None, true),
            (Some(""), true),
            (Some("unknown"), true),
            (Some("border-box 40px"), true),
            (Some("0px"), false),
            (Some("border-box 0px"), false),
            (Some("padding-box 0px"), false),
            (Some("content-box 0px"), false),
        ] {
            for bounds in [[130.0, 40.0, 20.0, 18.0], [30.0, 100.0, 20.0, 18.0]] {
                for overflow in ["clip", "hidden"] {
                    let mut f = Fake::new();
                    let strip = f.el(0, "DIV", &[], "block");
                    clip_bounds(&mut f, strip, [20.0, 30.0, 100.0, 60.0]);
                    clip_style(&mut f, strip, 10, overflow);
                    clip_style(&mut f, strip, 15, overflow);
                    if let Some(margin) = margin {
                        clip_style(&mut f, strip, 16, margin);
                    }
                    let (link, image) = clip_link(&mut f, strip, "Margin", bounds);
                    let page = f.page(json!({"nodes": []}));
                    let visible = overflow == "clip" && retained;
                    assert_eq!(
                        page.controls.len(),
                        usize::from(visible),
                        "{overflow} {margin:?} {bounds:?}"
                    );
                    assert_eq!(page.media.len(), usize::from(visible));
                    if visible {
                        let c = &page.controls[0];
                        assert_eq!(page.check(&c.binding(&page)).unwrap().node, link);
                        assert_eq!(c.href.as_deref(), Some("/story"));
                        assert_eq!(page.media[0].node, image);
                    }
                    let marks = crate::layout::Marks {
                        hints: HashMap::from([(0, "m".into())]),
                        ..Default::default()
                    };
                    for columns in [40, 80, 120] {
                        let projected = crate::layout::project(&page, columns, (8.0, 18.0), &marks);
                        let spans: Vec<_> = projected.lines.iter().flat_map(|l| &l.spans).collect();
                        assert_eq!(spans.iter().any(|s| s.text.contains("Margin")), visible);
                        assert_eq!(
                            spans
                                .iter()
                                .any(|s| s.control == Some(0) && s.text.contains("[m]")),
                            visible
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn uncertain_clip_margin_does_not_mask_an_independent_hidden_clip() {
        for hidden_axis in [10, 15] {
            let mut f = Fake::new();
            let outer = f.el(0, "DIV", &[], "block");
            clip_bounds(&mut f, outer, [20.0, 30.0, 100.0, 60.0]);
            clip_style(&mut f, outer, hidden_axis, "hidden");
            clip_style(&mut f, outer, 16, "40px");
            let inner = f.el(outer, "DIV", &[], "block");
            clip_bounds(&mut f, inner, [20.0, 30.0, 100.0, 60.0]);
            clip_style(&mut f, inner, 10, "clip");
            clip_style(&mut f, inner, 15, "clip");
            clip_link(&mut f, inner, "Outside hidden", [130.0, 100.0, 20.0, 18.0]);
            let page = f.page(json!({"nodes": []}));
            assert!(page.controls.is_empty());
            assert!(page.media.is_empty());
            assert!(page.blocks.is_empty());
        }
    }

    #[test]
    fn overflow_clipped_content_is_absent_but_partial_and_other_axis_survive() {
        // An outer bound is a conservative clip edge; content touching it
        // from outside is hidden, but even a subpixel intersection survives.
        for (axis, hidden, partial, other_axis) in [
            (
                15,
                [120.0, 40.0, 20.0, 18.0],
                [119.375, 40.0, 20.0, 18.0],
                [30.0, 100.0, 20.0, 18.0],
            ),
            (
                10,
                [30.0, 90.0, 20.0, 18.0],
                [30.0, 89.375, 20.0, 18.0],
                [140.0, 40.0, 20.0, 18.0],
            ),
            (
                15,
                [0.0, 40.0, 20.0, 18.0],
                [0.625, 40.0, 20.0, 18.0],
                [30.0, 100.0, 20.0, 18.0],
            ),
            (
                10,
                [30.0, 12.0, 20.0, 18.0],
                [30.0, 12.625, 20.0, 18.0],
                [140.0, 40.0, 20.0, 18.0],
            ),
        ] {
            for overflow in ["hidden", "clip"] {
                let mut f = Fake::new();
                let strip = f.el(0, "DIV", &[], "block");
                clip_bounds(&mut f, strip, [20.0, 30.0, 100.0, 60.0]);
                clip_style(&mut f, strip, axis, overflow);
                clip_style(&mut f, strip, 16, "0px");
                let wrapper = f.node(strip, 1, "DIV", None, &[], None);
                let (hidden_link, hidden_image) = clip_link(&mut f, wrapper, "Concealed", hidden);
                let (partial_link, _) = clip_link(&mut f, wrapper, "Partial", partial);
                let (other_link, _) = clip_link(&mut f, wrapper, "Other axis", other_axis);
                let page = f.page(json!({"nodes": []}));
                assert_eq!(
                    page.controls.iter().map(|c| c.node).collect::<Vec<_>>(),
                    vec![partial_link, other_link]
                );
                assert_eq!(page.media.len(), 2);
                assert!(page.media.iter().all(|m| m.node != hidden_image));
                assert!(page.blocks.iter().all(|b| !b.text().contains("Concealed")));
                let marks = crate::layout::Marks {
                    hints: HashMap::from([(0, "p".into()), (1, "o".into())]),
                    ..Default::default()
                };
                for columns in [40, 80, 120] {
                    let projection = crate::layout::project(&page, columns, (8.0, 18.0), &marks);
                    let spans: Vec<_> = projection.lines.iter().flat_map(|l| &l.spans).collect();
                    assert!(spans.iter().all(|s| !s.text.contains("Concealed")));
                    assert!(
                        spans
                            .iter()
                            .any(|s| s.control == Some(0) && s.text.contains("Partial"))
                    );
                    assert!(
                        spans
                            .iter()
                            .any(|s| s.control == Some(0) && s.text.contains("[p]"))
                    );
                    assert!(
                        spans
                            .iter()
                            .filter_map(|s| s.control)
                            .all(|c| page.controls[c].node != hidden_link)
                    );
                    assert!(
                        projection
                            .regions
                            .iter()
                            .all(|r| page.media[r.media].node != hidden_image)
                    );
                }
                for c in &page.controls {
                    assert_eq!(c.href.as_deref(), Some("/story"));
                    assert_eq!(c.revision, 1);
                    assert_eq!(page.check(&c.binding(&page)).unwrap().node, c.node);
                }
            }
        }
    }

    #[test]
    fn overflow_clips_use_nested_current_bounds_without_reapplying_scroll() {
        let mut f = Fake::new();
        let outer = f.el(0, "DIV", &[], "block");
        clip_bounds(&mut f, outer, [20.0, 30.0, 100.0, 60.0]);
        clip_style(&mut f, outer, 15, "hidden");
        let inner = f.el(outer, "DIV", &[], "block");
        clip_bounds(&mut f, inner, [0.0, 30.0, 300.0, 60.0]);
        clip_style(&mut f, inner, 10, "hidden");
        clip_link(&mut f, inner, "Outside x", [130.0, 40.0, 20.0, 18.0]);
        clip_link(&mut f, inner, "Outside y", [30.0, 100.0, 20.0, 18.0]);
        let (kept, _) = clip_link(&mut f, inner, "Scrolled visible", [30.0, 40.0, 40.0, 18.0]);
        let mut snapshot = PageSnapshot {
            dom: f.snapshot(),
            ax: json!({"nodes": []}),
        };
        snapshot.dom["documents"][0]["scrollOffsetY"] = json!(200.0);
        snapshot.dom["documents"][0]["layout"]["scrollRects"] =
            json!(vec![[80.0, 200.0, 1000.0, 800.0]; f.layout.len()]);
        snapshot.dom["documents"][0]["layout"]["clientRects"] = json!(f.bounds);
        let page = build(&snapshot, &mut Revisions::new());
        assert_eq!(
            page.controls.iter().map(|c| c.node).collect::<Vec<_>>(),
            vec![kept]
        );
        assert_eq!(page.media.len(), 1);
        assert!(
            page.blocks
                .iter()
                .any(|b| b.text().contains("Scrolled visible"))
        );
    }

    #[test]
    fn overflow_clipped_static_ancestor_preserves_positioned_descendant_actions() {
        // A fixed box, and an absolute one with no positioned box between
        // it and the clip, are not placed in the clipping box: they
        // escape it. (A relative one stays in the flow and is clipped
        // with it: the test after this one.)
        for position in ["fixed", "absolute", ""] {
            for ancestor_is_link in [false, true] {
                let mut f = Fake::new();
                let strip = f.el(0, "DIV", &[], "block");
                clip_bounds(&mut f, strip, [20.0, 30.0, 100.0, 60.0]);
                clip_style(&mut f, strip, 15, "hidden");
                let ancestor = f.el(
                    strip,
                    if ancestor_is_link { "A" } else { "DIV" },
                    &[("href", "/ancestor")],
                    "block",
                );
                clip_bounds(&mut f, ancestor, [200.0, 30.0, 100.0, 60.0]);
                let clipped_text = f.text(ancestor, "Hidden ancestor words");
                clip_bounds(&mut f, clipped_text, [200.0, 30.0, 100.0, 18.0]);
                let positioned = f.el(ancestor, "DIV", &[], "block");
                clip_bounds(&mut f, positioned, [240.0, 40.0, 60.0, 40.0]);
                clip_style(&mut f, positioned, 14, position);
                let (link, image, href) = if ancestor_is_link {
                    let text = f.text(positioned, "Escaped");
                    clip_bounds(&mut f, text, [240.0, 40.0, 60.0, 18.0]);
                    let image = f.el(positioned, "IMG", &[("src", "/photo.png")], "block");
                    clip_bounds(&mut f, image, [240.0, 40.0, 60.0, 18.0]);
                    (100 + ancestor, 100 + image, "/ancestor")
                } else {
                    let (link, image) =
                        clip_link(&mut f, positioned, "Escaped", [240.0, 40.0, 60.0, 18.0]);
                    (link, image, "/story")
                };
                let page = f.page(json!({"nodes": []}));
                assert!(
                    page.blocks
                        .iter()
                        .all(|b| !b.text().contains("Hidden ancestor words"))
                );
                let c = page
                    .controls
                    .iter()
                    .find(|c| c.node == link)
                    .expect("escaped source link");
                assert_eq!(page.check(&c.binding(&page)).unwrap().node, link);
                assert_eq!(c.href.as_deref(), Some(href));
                assert_eq!(c.revision, 1);
                assert!(page.media.iter().any(|m| m.node == image));
                assert!(
                    page.blocks
                        .iter()
                        .flat_map(|b| &b.runs)
                        .any(|r| r.text == "Escaped"
                            && r.control.is_some_and(|c| page.controls[c].node == link))
                );
            }
        }
    }

    #[test]
    fn a_clip_holds_what_is_placed_inside_it_and_not_what_is_placed_outside() {
        // A strip that hides its overflow, a holder past its edge, and in
        // the holder a box with a link. `holder` and `inner` are the
        // positions of the two.
        let shows = |strip_position: &str, holder: &str, inner: &str| {
            let mut f = Fake::new();
            let strip = f.el(0, "DIV", &[], "block");
            clip_bounds(&mut f, strip, [20.0, 30.0, 100.0, 60.0]);
            clip_style(&mut f, strip, 15, "hidden");
            clip_style(&mut f, strip, 14, strip_position);
            let outer = f.el(strip, "DIV", &[], "block");
            clip_bounds(&mut f, outer, [200.0, 30.0, 100.0, 60.0]);
            clip_style(&mut f, outer, 14, holder);
            let positioned = f.el(outer, "DIV", &[], "block");
            clip_bounds(&mut f, positioned, [240.0, 40.0, 60.0, 40.0]);
            clip_style(&mut f, positioned, 14, inner);
            let (link, _) = clip_link(
                &mut f,
                positioned,
                "Past the edge",
                [240.0, 40.0, 60.0, 18.0],
            );
            let page = f.page(json!({"nodes": []}));
            page.controls.iter().any(|c| c.node == link)
        };
        // In the flow of the strip: clipped with it.
        assert!(!shows("static", "static", "relative"));
        assert!(!shows("static", "static", "sticky"));
        // Absolute, placed in a box that is itself inside the strip (the
        // strip, or a relative holder in it): the strip clips it.
        assert!(!shows("relative", "static", "absolute"));
        assert!(!shows("static", "relative", "absolute"));
        assert!(!shows("relative", "relative", "absolute"));
        // Absolute with nothing positioned up to the strip: placed in
        // the page, it escapes. Fixed: not judged.
        assert!(shows("static", "static", "absolute"));
        assert!(shows("relative", "static", "fixed"));
    }

    #[test]
    fn overflow_on_inline_or_table_row_does_not_hide_descendants() {
        for display in ["inline", "table-row"] {
            let mut f = Fake::new();
            let ancestor = f.el(0, "DIV", &[], display);
            clip_bounds(&mut f, ancestor, [20.0, 30.0, 100.0, 60.0]);
            clip_style(&mut f, ancestor, 10, "hidden");
            clip_style(&mut f, ancestor, 15, "hidden");
            let (link, _) = clip_link(&mut f, ancestor, "Unclipped", [200.0, 200.0, 60.0, 18.0]);
            let page = f.page(json!({"nodes": []}));
            assert_eq!(
                page.controls.iter().map(|c| c.node).collect::<Vec<_>>(),
                vec![link]
            );
            assert_eq!(page.media.len(), 1);
            assert!(page.blocks.iter().any(|b| b.text().contains("Unclipped")));
        }
    }

    #[test]
    fn overflow_clipped_price_pair_stays_absent_with_twins_on_or_off() {
        use crate::adapt::{Adapt, Rule};
        for group_x in [20.0, 200.0] {
            for spoken_x in [group_x, -10000.0] {
                let mut f = Fake::new();
                let strip = f.el(0, "DIV", &[], "block");
                clip_bounds(&mut f, strip, [0.0, 0.0, 120.0, 90.0]);
                clip_style(&mut f, strip, 15, "hidden");
                let row = f.el(strip, "DIV", &[], "block");
                clip_bounds(&mut f, row, [group_x, 30.0, 60.0, 30.0]);
                let spoken = f.el(row, "SPAN", &[], "block");
                clip_bounds(&mut f, spoken, [spoken_x, 30.0, 1.0, 1.0]);
                clip_style(&mut f, spoken, 14, "absolute");
                clip_style(&mut f, spoken, 12, "rect(0px, 0px, 0px, 0px)");
                clip_style(&mut f, spoken, 10, "hidden");
                let words = f.text(spoken, "$29.99");
                clip_bounds(&mut f, words, [spoken_x, 31.0, 40.0, 18.0]);
                let shown = f.el(row, "SPAN", &[("aria-hidden", "true")], "block");
                clip_bounds(&mut f, shown, [group_x, 30.0, 40.0, 18.0]);
                let parts = f.text(shown, "$2999");
                clip_bounds(&mut f, parts, [group_x, 30.0, 40.0, 18.0]);
                let page = f.page(json!({"nodes": []}));
                if group_x == 20.0 {
                    // The original canonical text survives even if its hidden
                    // source representation is positioned offscreen.
                    assert!(page.text().contains("$29.99"));
                }
                for twins in [true, false] {
                    let marks = crate::layout::Marks {
                        adapt: Adapt::default().with(Rule::ScreenReaderTwins, twins),
                        ..Default::default()
                    };
                    for columns in [40, 80, 120] {
                        let projection =
                            crate::layout::project(&page, columns, (8.0, 18.0), &marks);
                        let text = projection
                            .lines
                            .iter()
                            .map(|l| l.plain())
                            .collect::<Vec<_>>()
                            .join("\n");
                        if group_x == 200.0 {
                            assert!(!text.contains("29"), "clipped price: {text}");
                        } else if spoken_x == group_x || !twins {
                            // Relocating an independently blocked offscreen
                            // canonical representation is a separate layout concern.
                            let (wanted, excluded) = if twins {
                                ("$29.99", "$2999")
                            } else {
                                ("$2999", "$29.99")
                            };
                            assert!(
                                text.contains(wanted) && !text.contains(excluded),
                                "visible price: {text}"
                            );
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn overflow_clip_preserves_explicit_veil_semantic_twins() {
        let mut f = Fake::new();
        let row = f.el(0, "DIV", &[], "block");
        clip_bounds(&mut f, row, [20.0, 30.0, 100.0, 60.0]);
        let spoken = f.el(row, "SPAN", &[], "block");
        clip_bounds(&mut f, spoken, [20.0, 30.0, 1.0, 1.0]);
        clip_style(&mut f, spoken, 14, "absolute");
        clip_style(&mut f, spoken, 12, "rect(0px, 0px, 0px, 0px)");
        clip_style(&mut f, spoken, 10, "hidden");
        clip_style(&mut f, spoken, 15, "hidden");
        let words = f.text(spoken, "$29.99");
        clip_bounds(&mut f, words, [20.0, 31.0, 40.0, 18.0]);
        let shown = f.el(row, "SPAN", &[("aria-hidden", "true")], "block");
        clip_bounds(&mut f, shown, [20.0, 30.0, 40.0, 18.0]);
        let parts = f.text(shown, "$2999");
        clip_bounds(&mut f, parts, [20.0, 30.0, 40.0, 18.0]);
        let page = f.page(json!({"nodes": []}));
        assert!(
            page.blocks
                .iter()
                .flat_map(|b| &b.runs)
                .any(|r| { r.text == "$29.99" && r.twin == Some(Twin::Spoken) })
        );
        assert!(
            page.blocks
                .iter()
                .flat_map(|b| &b.runs)
                .any(|r| { r.text == "$2999" && r.twin == Some(Twin::Shown) })
        );
        assert!(page.text().contains("$29.99"));
        assert!(!page.text().contains("$2999"));
    }

    #[test]
    fn overflow_on_root_body_or_boxless_ancestor_does_not_clip_to_viewport() {
        for tag in ["HTML", "BODY", "DIV"] {
            let mut f = Fake::new();
            let ancestor = if tag == "DIV" {
                f.node(0, 1, tag, None, &[], None)
            } else {
                let n = f.el(0, tag, &[], "block");
                clip_bounds(&mut f, n, [0.0, 0.0, 100.0, 60.0]);
                clip_style(&mut f, n, 10, "hidden");
                clip_style(&mut f, n, 15, "hidden");
                n
            };
            let (link, _) = clip_link(&mut f, ancestor, "Adaptable", [200.0, 200.0, 60.0, 18.0]);
            let page = f.page(json!({"nodes": []}));
            assert_eq!(page.controls[0].node, link);
            assert_eq!(page.media.len(), 1);
            assert!(page.blocks.iter().any(|b| b.text().contains("Adaptable")));
        }
    }

    #[test]
    fn boxless_link_retains_visible_descendants_and_source_binding() {
        let mut f = Fake::new();
        let link = f.node(0, 1, "A", None, &[("href", "/story")], None);
        let wrapper = f.node(link, 1, "DIV", None, &[], None);
        let image = f.el(
            wrapper,
            "IMG",
            &[("src", "/photo.png"), ("alt", "Scene")],
            "block",
        );
        *f.bounds.last_mut().unwrap() = vec![16.0, 36.0, 160.0, 90.0];
        let text = f.text(wrapper, "Read the story");
        *f.bounds.last_mut().unwrap() = vec![16.0, 144.0, 160.0, 18.0];
        let hidden = f.text(wrapper, "Hidden extra words");
        let hidden_style = f.s("hidden");
        f.styles.last_mut().unwrap()[1] = hidden_style;
        *f.bounds.last_mut().unwrap() = vec![500.0, 500.0, 160.0, 18.0];
        let url = f.s("https://example.test/news/");
        let mut snapshot = PageSnapshot {
            dom: f.snapshot(),
            ax: json!({"nodes": [{"backendDOMNodeId": 100 + link,
                "role": {"value": "link"}, "name": {"value": "Read the full original story"}}]}),
        };
        snapshot.dom["documents"][0]["documentURL"] = json!(url);
        let mut revisions = Revisions::new();
        let page = build(&snapshot, &mut revisions);
        assert_eq!(page.media.len(), 1);
        assert_eq!(page.media[0].node, 100 + image);
        assert_eq!(page.media[0].src, "https://example.test/photo.png");
        assert!(page.media[0].in_label);
        assert_eq!(page.controls.len(), 1);
        let control = &page.controls[0];
        assert_eq!(control.node, 100 + link);
        assert_eq!(control.role, Role::Link);
        assert_eq!(control.name, "Read the full original story");
        assert_eq!(control.href.as_deref(), Some("https://example.test/story"));
        assert_eq!(control.rect, Rect::new(16.0, 36.0, 160.0, 126.0));
        assert_eq!(control.revision, 1);
        assert!(control.from_ax);
        let binding = control.binding(&page);
        assert_eq!(page.check(&binding).unwrap().node, 100 + link);
        let runs: Vec<_> = page.blocks.iter().flat_map(|b| &b.runs).collect();
        assert_eq!(runs.len(), 1);
        assert_eq!(runs[0].text, "Read the story");
        assert_eq!(runs[0].control, Some(0));
        let marks = crate::layout::Marks {
            hints: HashMap::from([(0, "a".into())]),
            ..Default::default()
        };
        for columns in [40, 80, 120] {
            let projection = crate::layout::project(&page, columns, (8.0, 18.0), &marks);
            let spans: Vec<_> = projection.lines.iter().flat_map(|l| &l.spans).collect();
            assert!(
                spans
                    .iter()
                    .any(|s| s.control == Some(0) && s.text.contains("Read"))
            );
            assert!(
                spans
                    .iter()
                    .any(|s| s.control == Some(0) && s.text.contains("[a]"))
            );
        }
        // A geometry-only change keeps the source action's revision.
        let text_layout = f.layout.iter().position(|&n| n == text).unwrap();
        snapshot.dom["documents"][0]["layout"]["bounds"][text_layout][1] = json!(180.0);
        let moved = build(&snapshot, &mut revisions);
        assert_eq!(moved.check(&binding).unwrap().revision, 1);
        // A new destination invalidates the old action, on the same source node.
        let destination = f.s("/other");
        snapshot.dom["strings"] = json!(f.strings);
        snapshot.dom["documents"][0]["nodes"]["attributes"][link as usize][1] = json!(destination);
        let changed = build(&snapshot, &mut revisions);
        assert_eq!(changed.controls[0].node, 100 + link);
        assert_eq!(changed.controls[0].revision, 2);
        assert!(changed.check(&binding).is_err());
        assert!(page.blocks.iter().all(|b| b.node != 100 + hidden));
        // An image-only link still exposes the original guarded action.
        snapshot.dom["documents"][0]["layout"]["styles"][text_layout][1] = json!(hidden_style);
        let image_only = build(&snapshot, &mut revisions);
        assert_eq!(image_only.media.len(), 1);
        let control = &image_only.controls[0];
        assert_eq!(control.rect, Rect::new(16.0, 36.0, 160.0, 90.0));
        assert_eq!(
            image_only
                .check(&control.binding(&image_only))
                .unwrap()
                .node,
            100 + link
        );
    }

    #[test]
    fn boxless_link_retains_picture_background_and_source_binding() {
        let mut f = Fake::new();
        let link = f.node(0, 1, "A", None, &[("href", "/story")], None);
        let picture = f.el(link, "PICTURE", &[], "block");
        *f.bounds.last_mut().unwrap() = vec![16.0, 36.0, 160.0, 90.0];
        let background = f.s("url(/photo.png)");
        f.styles.last_mut().unwrap().push(background);
        let url = f.s("https://example.test/news/");
        let mut snapshot = PageSnapshot {
            dom: f.snapshot(),
            ax: json!({"nodes": [{"backendDOMNodeId": 100 + link,
                "role": {"value": "link"}, "name": {"value": "Read the original story"}}]}),
        };
        snapshot.dom["documents"][0]["documentURL"] = json!(url);
        let page = build(&snapshot, &mut Revisions::new());
        assert_eq!(page.media.len(), 1);
        assert_eq!(page.media[0].node, 100 + picture);
        assert_eq!(page.media[0].kind, MediaKind::Image);
        assert_eq!(page.media[0].src, "https://example.test/photo.png");
        assert_eq!(page.media[0].rect, Rect::new(16.0, 36.0, 160.0, 90.0));
        assert!(page.media[0].in_label);
        assert_eq!(page.controls.len(), 1);
        let control = &page.controls[0];
        assert_eq!(control.node, 100 + link);
        assert_eq!(control.role, Role::Link);
        assert_eq!(control.name, "Read the original story");
        assert_eq!(control.href.as_deref(), Some("https://example.test/story"));
        assert_eq!(control.rect, Rect::new(16.0, 36.0, 160.0, 90.0));
        assert_eq!(control.revision, 1);
        assert!(control.from_ax);
        assert_eq!(
            page.check(&control.binding(&page)).unwrap().node,
            100 + link
        );
    }

    #[test]
    fn boxless_link_without_visible_content_emits_no_action_or_content() {
        for visibility in [
            "no-layout",
            "hidden",
            "transparent",
            "empty-wrapper",
            "empty-picture",
        ] {
            let mut f = Fake::new();
            let link = f.node(0, 1, "A", None, &[("href", "/story")], None);
            let wrapper = f.el(
                link,
                if visibility == "empty-picture" {
                    "PICTURE"
                } else {
                    "DIV"
                },
                &[],
                "block",
            );
            if !visibility.starts_with("empty-") {
                let display = (visibility != "no-layout").then_some("inline");
                f.node(wrapper, 1, "IMG", None, &[("src", "/photo.png")], display);
                f.node(wrapper, 3, "#text", Some("Not visible"), &[], display);
                if matches!(visibility, "hidden" | "transparent") {
                    let (offset, value) = if visibility == "hidden" {
                        (1, "hidden")
                    } else {
                        (8, "0")
                    };
                    let style = f.s(value);
                    for styles in &mut f.styles[1..] {
                        styles[offset] = style;
                    }
                }
            }
            let page = f.page(Value::Null);
            assert!(page.controls.is_empty(), "{visibility}");
            assert!(page.media.is_empty(), "{visibility}");
            assert!(page.blocks.is_empty(), "{visibility}");
        }
    }

    #[test]
    fn image_source_ignores_empty_selected_urls_and_preserves_real_selections() {
        const TINY: &str =
            "data:image/gif;base64,R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";
        for (selected, declared, expected) in [
            (
                Some(""),
                Some("../photo.png"),
                "https://example.test/photo.png",
            ),
            (
                Some(" \t\n"),
                Some("../photo.png"),
                "https://example.test/photo.png",
            ),
            (None, Some("../photo.png"), "https://example.test/photo.png"),
            (
                Some("https://images.test/responsive.png"),
                Some("../photo.png"),
                "https://images.test/responsive.png",
            ),
            (Some(TINY), Some("../photo.png"), TINY),
            (Some(""), Some(""), ""),
            (Some(" \t"), Some(" \t"), ""),
            (None, None, ""),
        ] {
            let mut f = Fake::new();
            let attrs: Vec<_> = declared.map(|src| ("src", src)).into_iter().collect();
            let image = f.el(0, "IMG", &attrs, "block");
            let url = f.s("https://example.test/news/");
            let selected = selected.map(|src| f.s(src));
            let mut snapshot = PageSnapshot {
                dom: f.snapshot(),
                ax: Value::Null,
            };
            snapshot.dom["documents"][0]["documentURL"] = json!(url);
            if let Some(selected) = selected {
                snapshot.dom["documents"][0]["nodes"]["currentSourceURL"] =
                    json!({"index": [image], "value": [selected]});
            }
            let page = build(&snapshot, &mut Revisions::new());
            assert_eq!(page.media.len(), 1);
            assert_eq!(
                page.media[0].src, expected,
                "selected={selected:?}, declared={declared:?}"
            );
            assert_eq!(page.media[0].pending, expected.is_empty());
        }
    }

    #[test]
    fn small_image_without_a_source_stays_absent_without_a_reservation() {
        for source in [None, Some(""), Some(" \t\n")] {
            let mut f = Fake::new();
            let attrs: Vec<_> = source.map(|src| ("src", src)).into_iter().collect();
            let image = f.el(0, "IMG", &attrs, "inline");
            *f.bounds.last_mut().unwrap() = vec![16.0, 36.0, 1.0, 1.0];
            f.text(0, "Adjacent content");
            let url = f.s("https://example.test/news/");
            let selected = source.map(|src| f.s(src));
            let mut snapshot = PageSnapshot {
                dom: f.snapshot(),
                ax: Value::Null,
            };
            snapshot.dom["documents"][0]["documentURL"] = json!(url);
            if let Some(selected) = selected {
                snapshot.dom["documents"][0]["nodes"]["currentSourceURL"] =
                    json!({"index": [image], "value": [selected]});
            }
            let page = build(&snapshot, &mut Revisions::new());
            assert_eq!(page.media.len(), 1);
            assert_eq!(page.media[0].src, "");
            assert!(!page.media[0].pending);
        }
    }

    #[test]
    fn source_flow_eligibility_requires_known_block_flow_and_position() {
        let mut f = Fake::new();
        let ordinary = f.el(0, "DIV", &[], "block");
        clip_style(&mut f, ordinary, 14, "static");
        let positioned = f.el(ordinary, "DIV", &[], "block");
        clip_style(&mut f, positioned, 14, "absolute");
        let grid = f.el(ordinary, "DIV", &[], "grid");
        clip_style(&mut f, grid, 14, "static");
        let flex = f.el(ordinary, "DIV", &[], "flex");
        clip_style(&mut f, flex, 14, "static");
        let boxless = f.node(ordinary, 1, "DIV", None, &[], None);
        let unknown_position = f.el(ordinary, "DIV", &[], "block");
        let source = build_source(
            &PageSnapshot {
                dom: f.snapshot(),
                ax: Value::Null,
            },
            &mut Revisions::new(),
        );
        assert!(source.relations.nodes[ordinary as usize].ordinary);
        assert_eq!(
            source.relations.nodes[grid as usize].position,
            source::SourcePosition::Flow
        );
        assert_eq!(
            source.relations.nodes[positioned as usize].position,
            source::SourcePosition::Positioned
        );
        assert_eq!(
            source.relations.nodes[unknown_position as usize].position,
            source::SourcePosition::Unknown
        );
        for node in [positioned, grid, flex, boxless, unknown_position] {
            assert!(
                !source.relations.nodes[node as usize].ordinary,
                "uncertain/nonordinary flow on {node}"
            );
        }
    }

    #[test]
    fn source_saved_snapshots_match_legacy_and_all_final_ranges_resolve() {
        let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
        let mut count = 0;
        for entry in std::fs::read_dir(directory).unwrap() {
            let path = entry.unwrap().path();
            if path.extension().is_none_or(|e| e != "json") {
                continue;
            }
            let snapshot = crate::testing::snapshot_file(&path).unwrap();
            let source = build_source(&snapshot, &mut Revisions::new());
            assert_eq!(
                source.page().as_ref(),
                &build(&snapshot, &mut Revisions::new()),
                "{}",
                path.display()
            );
            for range in &source.relations.runs {
                assert!(!range.text(source.page()).is_empty());
            }
            for piece in &source.relations.blocks {
                assert_eq!(
                    source.relations.nodes[piece.node].node,
                    source.page().blocks[piece.block].node
                );
            }
            count += 1;
        }
        assert!(count >= 24);
    }

    #[test]
    fn source_interactive_log_retains_control_and_media_ancestry() {
        let mut f = Fake::new();
        let log = f.el(0, "DIV", &[("role", "log")], "block");
        let entry = f.el(log, "DIV", &[], "block");
        let link = f.el(entry, "A", &[("href", "/guarded")], "inline");
        let image = f.el(link, "IMG", &[("src", "/a.png")], "block");
        let sibling = f.el(log, "DIV", &[], "block");
        f.text(sibling, "another entry");
        let source = build_source(
            &PageSnapshot {
                dom: f.snapshot(),
                ax: Value::Null,
            },
            &mut Revisions::new(),
        );
        assert_eq!(source.page().controls.len(), 1);
        assert_eq!(source.relations.media_controls, [Some(0)]);
        let index = |node| {
            source
                .relations
                .nodes
                .iter()
                .position(|n| n.node == node)
                .expect("interactive log source remains available")
        };
        assert!(
            source
                .relations
                .contains(index(100 + link), index(100 + image))
        );
        assert!(
            source
                .relations
                .contains(index(100 + log), index(100 + link))
        );
    }

    #[test]
    fn source_fixed_log_contents_do_not_change_outer_memberships() {
        let mut f = Fake::new();
        let log = f.el(0, "DIV", &[("role", "log")], "block");
        let entry = f.el(log, "DIV", &[], "block");
        f.text(entry, "first");
        let paragraph = f.el(0, "P", &[], "block");
        f.text(paragraph, "Outside");
        let a = build_source(
            &PageSnapshot {
                dom: f.snapshot(),
                ax: Value::Null,
            },
            &mut Revisions::new(),
        );
        let next = f.el(log, "DIV", &[], "block");
        f.text(next, "second");
        let b = build_source(
            &PageSnapshot {
                dom: f.snapshot(),
                ax: Value::Null,
            },
            &mut Revisions::new(),
        );
        assert_ne!(a.page().logs, b.page().logs);
        assert_eq!(
            a.relations, b.relations,
            "fixed log contents are an opaque layout unit"
        );
    }

    #[test]
    fn source_table_cell_ranges_follow_inline_folding_and_caption_trimming() {
        let mut f = Fake::new();
        let table = f.el(0, "TABLE", &[], "table");
        let caption = f.el(table, "CAPTION", &[], "table-caption");
        let caption_text = f.node(caption, 3, "#text", Some("  Résumé  "), &[], Some("inline"));
        let row = f.el(table, "TR", &[], "table-row");
        let cell = f.el(row, "TD", &[], "table-cell");
        let p = f.el(cell, "P", &[], "block");
        let first = f.node(p, 3, "#text", Some("  naïve  "), &[], Some("inline"));
        let strong = f.el(p, "STRONG", &[], "inline");
        let second = f.node(strong, 3, "#text", Some(" 世界 "), &[], Some("inline"));
        let p = f.el(cell, "P", &[], "block");
        let third = f.node(p, 3, "#text", Some(" fin "), &[], Some("inline"));
        let snapshot = PageSnapshot {
            dom: f.snapshot(),
            ax: Value::Null,
        };
        let source = build_source(&snapshot, &mut Revisions::new());
        assert_eq!(
            source.page().as_ref(),
            &build(&snapshot, &mut Revisions::new())
        );
        let read = |node| {
            source
                .relations
                .runs
                .iter()
                .filter(|r| r.node == node)
                .map(|r| r.text(source.page()))
                .collect::<Vec<_>>()
        };
        assert_eq!(read(caption_text as usize), ["Résumé"]);
        assert_eq!(read(first as usize), ["naïve "]);
        assert_eq!(read(second as usize), ["世界"]);
        assert_eq!(read(third as usize), ["fin"]);
    }

    #[test]
    fn source_replaced_table_caption_keeps_only_surviving_origins() {
        for (discarded, retained) in [
            ("  discarded é  ", " 世界 "),
            (" 界 ", " café Unicode "),
            ("old", " "),
        ] {
            let mut f = Fake::new();
            let table = f.el(0, "TABLE", &[], "table");
            let first = f.el(table, "CAPTION", &[], "table-caption");
            let discarded_node = f.node(first, 3, "#text", Some(discarded), &[], Some("inline"));
            let row = f.el(table, "TR", &[], "table-row");
            let cell = f.el(row, "TD", &[], "table-cell");
            let cell_node = f.node(cell, 3, "#text", Some("Cell survives"), &[], Some("inline"));
            let last = f.el(table, "CAPTION", &[], "table-caption");
            let retained_node = f.node(last, 3, "#text", Some(retained), &[], Some("inline"));
            let snapshot = PageSnapshot {
                dom: f.snapshot(),
                ax: Value::Null,
            };
            let source = build_source(&snapshot, &mut Revisions::new());
            let legacy = build(&snapshot, &mut Revisions::new());
            assert_eq!(source.page().as_ref(), &legacy);
            let BlockKind::Table(table) = &source.page().blocks[0].kind else {
                panic!("table expected")
            };
            assert_eq!(
                table.caption,
                retained.trim(),
                "legacy keeps the last caption"
            );
            assert!(
                source
                    .relations
                    .runs
                    .iter()
                    .all(|piece| piece.node != discarded_node as usize),
                "discarded caption has no final provenance"
            );
            let mut coverage = vec![0; table.caption.len()];
            for piece in source
                .relations
                .runs
                .iter()
                .filter(|piece| matches!(piece.location, RunLocation::Caption { block: 0 }))
            {
                assert_eq!(piece.node, retained_node as usize);
                assert!(
                    table.caption.get(piece.bytes.clone()).is_some(),
                    "caption addresses remain valid UTF-8 ranges"
                );
                for byte in &mut coverage[piece.bytes.clone()] {
                    *byte += 1;
                }
            }
            assert_eq!(
                coverage,
                vec![1; table.caption.len()],
                "every final caption byte has exactly one source"
            );
            let cell_text: String = source
                .relations
                .runs
                .iter()
                .filter(|piece| piece.node == cell_node as usize)
                .map(|piece| piece.text(source.page()))
                .collect();
            assert_eq!(cell_text, "Cell survives");
        }
    }

    #[test]
    fn source_tables_folded_inside_logs_leave_no_dangling_cell_addresses() {
        let mut f = Fake::new();
        let log = f.el(0, "DIV", &[("role", "log")], "block");
        let entry = f.el(log, "DIV", &[], "block");
        let table = f.el(entry, "TABLE", &[], "table");
        let row = f.el(table, "TR", &[], "table-row");
        let cell = f.el(row, "TD", &[], "table-cell");
        f.text(cell, "A cell");
        let second = f.el(entry, "TABLE", &[], "table");
        let row = f.el(second, "TR", &[], "table-row");
        let cell = f.el(row, "TD", &[], "table-cell");
        f.text(cell, "Another cell");
        let sibling = f.el(log, "DIV", &[], "block");
        f.text(sibling, "An ordinary entry");
        let snapshot = PageSnapshot {
            dom: f.snapshot(),
            ax: Value::Null,
        };
        let source = build_source(&snapshot, &mut Revisions::new());
        assert_eq!(
            source.page().as_ref(),
            &build(&snapshot, &mut Revisions::new())
        );
        assert!(source.relations.runs.is_empty());
    }

    #[test]
    fn source_retains_the_existing_twin_match_and_only_its_exact_run_ranges() {
        let mut f = Fake::new();
        let p = f.el(0, "P", &[], "block");
        f.text(p, "Before ");
        let spoken = f.el(p, "SPAN", &[], "inline");
        clip_style(&mut f, spoken, 8, "0");
        let said = f.node(spoken, 3, "#text", Some("$29.99"), &[], Some("inline"));
        let shown = f.el(p, "SPAN", &[("aria-hidden", "true")], "inline");
        let visual = f.node(shown, 3, "#text", Some("$2999"), &[], Some("inline"));
        f.text(p, " After");
        let source = build_source(
            &PageSnapshot {
                dom: f.snapshot(),
                ax: Value::Null,
            },
            &mut Revisions::new(),
        );
        assert_eq!(source.relations.twins, [(spoken as usize, shown as usize)]);
        let ranges = |node| {
            source
                .relations
                .runs
                .iter()
                .filter(|r| r.node == node)
                .map(|r| r.text(source.page()))
                .collect::<Vec<_>>()
        };
        assert_eq!(ranges(said as usize), ["$29.99"]);
        assert_eq!(ranges(visual as usize), ["$2999"]);
        assert!(source.page().text().contains("Before"));
        assert!(source.page().text().contains("After"));
    }

    #[test]
    fn source_pieces_survive_unicode_cleaning_merging_and_block_splits() {
        let mut f = Fake::new();
        let figure = f.el(0, "FIGURE", &[], "block");
        let p = f.el(figure, "P", &[], "block");
        let first = f.node(p, 3, "#text", Some("  café\u{1b}  "), &[], Some("inline"));
        let second = f.node(p, 3, "#text", Some(" 世界 "), &[], Some("inline"));
        let image = f.el(p, "IMG", &[("src", "/a.png")], "block");
        let third = f.node(p, 3, "#text", Some(" après "), &[], Some("inline"));
        let caption = f.el(figure, "FIGCAPTION", &[], "block");
        f.text(caption, "Caption");
        let snapshot = PageSnapshot {
            dom: f.snapshot(),
            ax: Value::Null,
        };
        let source = build_source(&snapshot, &mut Revisions::new());
        let legacy = build(&snapshot, &mut Revisions::new());
        assert_eq!(source.page().as_ref(), &legacy);
        let clone = source.clone();
        assert!(Arc::ptr_eq(source.page(), clone.page()));
        assert!(Arc::ptr_eq(&source.relations, &clone.relations));
        let pieces = &source.relations.runs;
        let texts = |node| {
            pieces
                .iter()
                .filter(|p| p.node == node)
                .map(|p| p.text(source.page()).to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(texts(first as usize), ["café "]);
        assert_eq!(texts(second as usize), ["世界"]);
        assert_eq!(texts(third as usize), ["après"]);
        let owned = &source.relations.figures[0];
        assert_eq!(owned.node, figure as usize);
        assert_eq!(owned.captions, [caption as usize]);
        assert!(owned.blocks.iter().any(|&b| matches!(source.page().blocks[b].kind, BlockKind::Media(m) if source.page().media[m].node == 100 + image)));
        assert_eq!(
            source
                .relations
                .blocks
                .iter()
                .filter(|b| b.node == p as usize)
                .count(),
            2
        );
    }

    #[test]
    fn source_relationship_only_changes_are_distinct_and_boxless_ownership_is_exact() {
        let mut f = Fake::new();
        let grid = f.el(0, "DIV", &[], "grid");
        let left = f.node(grid, 1, "DIV", None, &[], None);
        let right = f.node(grid, 1, "DIV", None, &[], None);
        let link = f.node(left, 1, "A", None, &[("href", "/original")], None);
        let figure = f.el(link, "FIGURE", &[], "block");
        let image = f.el(figure, "IMG", &[("src", "/a.png")], "block");
        let inner_grid = f.el(figure, "DIV", &[], "grid");
        let nested = f.el(inner_grid, "FIGURE", &[], "block");
        f.el(nested, "IMG", &[("src", "/b.png")], "block");
        let neighbor = f.el(inner_grid, "DIV", &[], "block");
        f.text(neighbor, "Unrelated neighbor");
        let caption = f.el(figure, "FIGCAPTION", &[], "block");
        f.text(caption, "Caption");
        let mut snapshot = PageSnapshot {
            dom: f.snapshot(),
            ax: Value::Null,
        };
        let a = build_source(&snapshot, &mut Revisions::new());
        assert_eq!(a.relations.grids[0].node, grid as usize);
        assert_eq!(a.relations.grids[0].items, [left as usize, right as usize]);
        assert_eq!(a.relations.grids[1].node, inner_grid as usize);
        assert_eq!(
            a.relations.grids[1].items,
            [nested as usize, neighbor as usize]
        );
        assert!(a.relations.contains(left as usize, inner_grid as usize));
        assert_eq!(a.relations.media_controls[0], Some(0));
        assert_eq!(a.page().media[0].node, 100 + image);
        assert_eq!(a.relations.figures[1].parent, Some(figure as usize));
        snapshot.dom["documents"][0]["nodes"]["parentIndex"][link as usize] = json!(right);
        let b = build_source(&snapshot, &mut Revisions::new());
        assert_eq!(a.page(), b.page());
        assert_ne!(a.relations, b.relations);
    }

    #[test]
    fn headings_paragraphs_and_hidden_text() {
        let mut f = Fake::new();
        f.s("about:x");
        let body = f.el(0, "BODY", &[], "block");
        let h1 = f.el(body, "H1", &[], "block");
        f.text(h1, "Hi");
        let p = f.el(body, "P", &[], "block");
        f.text(p, "One ");
        let b = f.el(p, "B", &[], "inline");
        f.text(b, "two");
        // display: none: no layout box for it or its text.
        let gone = f.node(body, 1, "P", None, &[], None);
        f.node(gone, 3, "#text", Some("hidden"), &[], None);
        let page = f.page(Value::Null);
        let texts: Vec<_> = page
            .blocks
            .iter()
            .map(|b| (b.kind.clone(), b.text()))
            .collect();
        assert_eq!(
            texts,
            [
                (BlockKind::Heading(1), "Hi".to_string()),
                (BlockKind::Paragraph, "One two".to_string())
            ]
        );
        assert!(page.blocks[1].runs[1].bold);
    }

    #[test]
    fn a_table_that_lays_out_tables_is_read_as_blocks() {
        // Hacker News: an outer table whose cell holds the stories' table.
        let mut f = Fake::new();
        let body = f.el(0, "BODY", &[], "block");
        let outer = f.el(body, "TABLE", &[], "table");
        let tr = f.el(outer, "TR", &[], "table-row");
        let td = f.el(tr, "TD", &[], "table-cell");
        let inner = f.el(td, "TABLE", &[], "table");
        let row = f.el(inner, "TR", &[], "table-row");
        let rank = f.el(row, "TD", &[], "table-cell");
        f.text(rank, "1.");
        let title = f.el(row, "TD", &[], "table-cell");
        f.text(title, "A story");
        let tr2 = f.el(outer, "TR", &[], "table-row");
        let foot = f.el(tr2, "TD", &[], "table-cell");
        f.text(foot, "Guidelines");
        // A table that says it lays out is read as blocks too.
        let said = f.el(body, "TABLE", &[("role", "presentation")], "table");
        let tr3 = f.el(said, "TR", &[], "table-row");
        let cell = f.el(tr3, "TD", &[], "table-cell");
        f.text(cell, "Laid out");
        let page = f.page(Value::Null);
        let tables: Vec<&Table> = page
            .blocks
            .iter()
            .filter_map(|b| match &b.kind {
                BlockKind::Table(t) => Some(t),
                _ => None,
            })
            .collect();
        assert_eq!(tables.len(), 1, "only the stories' table is a table");
        let cells: Vec<String> = tables[0].rows[0].iter().map(|c| plain(&c.runs)).collect();
        assert_eq!(cells, ["1.", "A story"]);
        let texts: Vec<String> = page
            .blocks
            .iter()
            .filter(|b| !matches!(b.kind, BlockKind::Table(_)))
            .map(|b| b.text())
            .collect();
        assert_eq!(texts, ["Guidelines", "Laid out"]);
    }

    #[test]
    fn a_box_with_no_area_does_not_move_its_block() {
        // A footer link far down the page, with an empty text box at the
        // origin beside its real one (as MDN's and GitHub's have).
        let mut f = Fake::new();
        let body = f.el(0, "BODY", &[], "block");
        let p = f.el(body, "P", &[], "block");
        f.text(p, "About");
        let k = f.bounds.len() - 1;
        f.bounds[k] = vec![10.0, 5000.0, 50.0, 18.0];
        f.text(p, " ");
        let k = f.bounds.len() - 1;
        f.bounds[k] = vec![0.0, 0.0, 0.0, 0.0];
        let page = f.page(Value::Null);
        assert_eq!(page.blocks.len(), 1);
        let rect = page.blocks[0].rect;
        assert_eq!((rect.x, rect.y), (10.0, 5000.0));
    }

    #[test]
    fn the_page_root_a_script_appends_to_is_not_a_log() {
        let mut f = Fake::new();
        let html = f.el(0, "HTML", &[], "block");
        let body = f.el(html, "BODY", &[], "block");
        let p = f.el(body, "P", &[], "block");
        f.text(p, "Headline");
        let chat = f.el(body, "DIV", &[], "block");
        let line = f.el(chat, "DIV", &[], "block");
        f.text(line, "hello");
        let backend = |n: i64| 100 + n;
        let appended: HashSet<NodeId> = [backend(html), backend(body), backend(chat)].into();
        let snapshot = PageSnapshot {
            dom: f.snapshot(),
            ax: Value::Null,
        };
        let page = build_with(&snapshot, &mut Revisions::new(), &appended);
        let kinds: Vec<_> = page
            .blocks
            .iter()
            .map(|b| matches!(b.kind, BlockKind::Log(_)))
            .collect();
        assert_eq!(kinds, [false, true], "the paragraph, then the chat's log");
        assert_eq!(page.logs.len(), 1);
    }

    #[test]
    fn lists_nest_and_keep_their_markers() {
        let mut f = Fake::new();
        let ul = f.el(0, "UL", &[], "block");
        let li = f.el(ul, "LI", &[], "list-item");
        f.node(li, 1, "::marker", Some("• "), &[], Some("inline-block"));
        let marker = f.text.len() - 1;
        let m = f.s("• ");
        f.text[marker] = m;
        f.text(li, "Outer");
        let inner = f.el(li, "UL", &[], "block");
        let li2 = f.el(inner, "LI", &[], "list-item");
        f.text(li2, "Inner");
        let page = f.page(Value::Null);
        assert_eq!(
            page.blocks
                .iter()
                .map(|b| (b.kind.clone(), b.text()))
                .collect::<Vec<_>>(),
            [
                (
                    BlockKind::ListItem {
                        depth: 1,
                        marker: "•".into()
                    },
                    "Outer".into()
                ),
                (
                    BlockKind::ListItem {
                        depth: 2,
                        marker: String::new()
                    },
                    "Inner".into()
                ),
            ]
        );
    }

    #[test]
    fn a_password_value_never_enters_the_model() {
        let mut f = Fake::new();
        let form = f.el(0, "FORM", &[], "block");
        let input = f.el(
            form,
            "INPUT",
            &[("type", "password"), ("value", "hunter2")],
            "inline-block",
        );
        f.input_value = (vec![input], vec![f.s("hunter2")]);
        let page = f.page(json!({"nodes": [
            {"nodeId": "1", "role": {"value": "textbox"}, "name": {"value": "Secret"},
             "value": {"value": "•••••••"}, "backendDOMNodeId": 100 + input}
        ]}));
        assert_eq!(page.controls.len(), 1);
        assert_eq!(page.controls[0].role, Role::Password);
        assert_eq!(page.controls[0].value, None);
        assert!(!format!("{page:?}").contains("hunter2"));
    }

    #[test]
    fn options_are_keyed_by_their_node_not_their_value() {
        let mut f = Fake::new();
        let select = f.el(0, "SELECT", &[("name", "m")], "inline-block");
        let a = f.node(select, 1, "OPTION", None, &[("value", "same")], None);
        f.node(a, 3, "#text", Some("First"), &[], None);
        let b = f.node(
            select,
            1,
            "OPTION",
            None,
            &[("value", "same"), ("disabled", "")],
            None,
        );
        f.node(b, 3, "#text", Some("Off"), &[], None);
        let page = f.page(Value::Null);
        let options = &page.controls[0].options;
        assert_eq!(options.len(), 2);
        assert_ne!(options[0].key, options[1].key);
        assert_eq!(
            (options[0].label.as_str(), options[1].disabled),
            ("First", true)
        );
    }

    #[test]
    fn a_meaning_change_moves_the_revision_and_stales_the_binding() {
        let make = |name: &str| {
            let mut f = Fake::new();
            let button = f.el(0, "BUTTON", &[], "inline-block");
            f.text(button, name);
            PageSnapshot {
                dom: f.snapshot(),
                ax: Value::Null,
            }
        };
        let mut revisions = Revisions::new();
        let first = build(&make("Send"), &mut revisions);
        let binding = first.controls[0].binding(&first);
        let same = build(&make("Send"), &mut revisions);
        assert!(same.check(&binding).is_ok());
        let renamed = build(&make("Delete everything"), &mut revisions);
        assert_eq!(
            renamed.check(&binding).unwrap_err(),
            "Stale control: its meaning changed."
        );
        assert_eq!(renamed.controls[0].revision, 2);
    }

    #[test]
    fn controls_come_from_the_accessibility_tree() {
        let mut f = Fake::new();
        let div = f.el(0, "DIV", &[("role", "button")], "inline-block");
        f.text(div, "ARIA action");
        let page = f.page(json!({"nodes": [
            {"nodeId": "1", "role": {"value": "button"}, "name": {"value": "ARIA\u{1b}[2J action"},
             "backendDOMNodeId": 100 + div}
        ]}));
        assert_eq!(page.controls[0].role, Role::Button);
        assert_eq!(page.controls[0].name, "ARIA[2J action");
        assert!(page.controls[0].from_ax);
        assert_eq!(page.find("BUTTON", "aria[2j action").len(), 1);
        assert!(matches!(page.blocks[0].kind, BlockKind::Control(0)));
    }

    #[test]
    fn whitespace_collapses_across_runs() {
        let mut runs = vec![Run::plain(" a  "), Run::plain("  b\n"), Run::plain(" c ")];
        tidy(&mut runs);
        assert_eq!(plain(&runs), "a b\nc");
    }

    #[test]
    fn a_tinted_cell_has_its_ground_laid_over_the_tables() {
        // A dark code host's diff: the table on #0d1117, the added line's
        // cells tinted with a translucent green, the removed line's row
        // with a translucent red; a context line paints nothing. The
        // tints, laid over the table's ground, are the cells' grounds.
        use crate::testing::PageBuilder;
        let mut builder = PageBuilder::new("https://example.test/diff", "diff", 640.0, 400.0);
        let body = builder.body();
        builder.set_style(body, "background-color", "rgb(13, 17, 23)");
        let table = builder.element(
            body,
            "TABLE",
            &[],
            &[("display", "table")],
            Some(Rect::new(0.0, 0.0, 640.0, 60.0)),
        );
        let lines = [
            ("", "", "  context();"),
            ("", "rgba(46, 160, 67, 0.15)", "+ added();"),
            ("rgba(248, 81, 73, 0.1)", "", "- removed();"),
        ];
        for (n, (row_ground, cell_ground, text)) in lines.into_iter().enumerate() {
            let y = 20.0 * n as f64;
            let mut styles = vec![("display", "table-row")];
            if !row_ground.is_empty() {
                styles.push(("background-color", row_ground));
            }
            let row = builder.element(
                table,
                "TR",
                &[],
                &styles,
                Some(Rect::new(0.0, y, 640.0, 20.0)),
            );
            let mut styles = vec![("display", "table-cell")];
            if !cell_ground.is_empty() {
                styles.push(("background-color", cell_ground));
            }
            let cell = builder.element(
                row,
                "TD",
                &[],
                &styles,
                Some(Rect::new(0.0, y, 640.0, 20.0)),
            );
            builder.text(cell, text, Rect::new(4.0, y + 2.0, 100.0, 16.0));
        }
        let page = build(&builder.snapshot(), &mut Revisions::new());
        let table = page
            .blocks
            .iter()
            .find_map(|b| match &b.kind {
                BlockKind::Table(t) => Some(t),
                _ => None,
            })
            .expect("a table");
        let grounds: Vec<Option<[u8; 3]>> = table.rows.iter().map(|r| r[0].ground).collect();
        assert_eq!(grounds[0], None);
        let [r, g, b] = grounds[1].expect("the added line's tint");
        assert!(g > r && g > b && g < 60, "{:?}", grounds[1]);
        let [r, g, b] = grounds[2].expect("the removed line's tint");
        assert!(r > g && r > b && r < 60, "{:?}", grounds[2]);
    }
}
