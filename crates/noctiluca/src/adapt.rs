//! Terminal adaptations: named, generic rules about constructs and cells,
//! applied to every page alike ([`docs/design/browser.md`](https://buchochelliq-labs.github.io/rs-rich-cli/design/browser/), "Terminal
//! adaptations"). None of them knows a site: each reads only what the
//! [model](crate::model) has from the snapshot and the accessibility tree.
//!
//! Each rule can be switched off on its own, in the config's `[adapt]`
//! table and on the command line (`--adapt=-decorative-images,-collapse-nav`);
//! `--no-adapt` switches all of them off, and a key toggles between the
//! adapted and the faithful projection while browsing. A rule that changes
//! what the page means is off until asked for; the others are on.
//!
//! Some rules are applied here and in the [layout](crate::layout); the
//! picture rules are applied where pictures are drawn, and the bandwidth
//! rule by the media scheduler. They all read the one [`Adapt`] set.

use crate::engine::Rect;
use crate::model::Media;

/// A terminal adaptation.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Rule {
    /// A spacer or tracking pixel (under [`DECORATIVE_PX`] a side), an
    /// icon-sized picture marked `alt=""`, `aria-hidden` or
    /// `role=presentation`, and a nameless icon inside a link or a button
    /// that has words of its own, is not a media region.
    DecorativeImages,
    /// An image at most two rows tall in a line of text stays in its line.
    InlinePictures,
    /// A picture is at most [`MAX_PICTURE_ROWS`] rows tall; what is under
    /// it in its columns moves up by the rows saved.
    CapPictures,
    /// A picture with alt text and no caption gets an `Image: …` line
    /// under it. Off by default: no browser shows alt text beside a
    /// picture that loaded, and a card grid's rows double with it. Off,
    /// the alt text stands in the picture's box until the picture is drawn
    /// over it, and where none is drawn.
    Captions,
    /// A button reads as its accessible name in brackets, an icon-only
    /// one too; an icon-only one whose name, or whose icon's name, is a
    /// known icon's is drawn as its glyph (`[⋯]` for "More actions",
    /// `[✕]` for "Close").
    IconButtons,
    /// A grid's or a wrapping flex row's alike cards, when Chrome gave
    /// them fewer than [`FITTED_GRID_CELLS`] cells each, flow into fewer
    /// columns of at least [`MIN_GRID_CELLS`]. A grid Chrome fitted, and
    /// one whose items differ in width (a designed arrangement), stays as
    /// Chrome arranged it.
    SnapGrids,
    /// On a terminal narrower than [`NARROW_COLUMNS`], a navigation or
    /// complementary landmark (with no field and no live log in it)
    /// collapses to one row of its links.
    CollapseNav,
    /// A picture of text (in a heading, a link or a button, or a wide,
    /// short banner) with alt text is drawn as that text.
    TextOverPictures,
    /// A live log (`role=log`, `aria-live`, or a scroll box the page
    /// appends to) shows its newest entries and holds still while the
    /// user has scrolled it up.
    LiveTail,
    /// Each moving region's frame rate and tier step down when the
    /// terminal is short of bandwidth.
    Bandwidth,
    /// The page's text colours, for the terminal: saturated colours stay
    /// (a red "LIVE", an author's name), greys and colours near the
    /// foreground follow the terminal's own, and every kept colour is
    /// made readable on the terminal's background. A bar, a button or a
    /// badge the page paints in a saturated colour keeps that ground (a
    /// news site's orange bar, a red Subscribe), its text black or white
    /// on it, whichever reads.
    PageColors,
    /// Rows that are blank in every column (the place of a box that draws
    /// nothing: an empty ad slot, a hidden menu, a spacer) collapse to one
    /// blank row between what is above and what is below, as a reader
    /// collapses margins. And the space between two boxes is the page's:
    /// a box Chrome set apart from the one above it keeps one blank row
    /// when the rows above it grew.
    CollapseGaps,
    /// Of a pair of [screen-reader twins](crate::model::Twin) (a price
    /// shown in parts, `aria-hidden`, beside the whole price in visually
    /// hidden text) the whole one is drawn: `$29.99`, not `$2999`. Off,
    /// the parts, as the page shows them.
    ScreenReaderTwins,
    /// A [meter, progress bar or rating](crate::model::Indicator) the page
    /// states on a canvas or a drawing is drawn as a native bar, dial or
    /// stars in its place; off, the picture is.
    Indicators,
    /// A [shelf](crate::model::Shelf) (a box that scrolls sideways over
    /// alike items) has a strip under it, intuiTUIve's carousel's arrows
    /// and count, `‹ 1–3 of 6 ›`, and the shelf keys page it. Off, it
    /// shows the items in view, as Chrome does, with nothing to page it.
    Shelves,
    /// Stack genuine source figures, captions and surrounding ordinary flow by measured terminal height.
    FigureFlow,
    /// Wrap complete action names in the terminal and source popups.
    WrapActionLabels,
    /// A picture of at most three cells in front of a line's text, whose
    /// alt text needs more (a chat's badge before the author: two cells
    /// for `moderator`), reads as that text, dimmed. So does a small
    /// drawing with a short name, standing alone (an icon in a rail or a
    /// bar: [`icon_of_name`]). Off, each is drawn as the picture, like an
    /// emote among the words.
    BadgeText,
    /// A top or bottom bar Chrome draws as one row (a cookie banner, a
    /// toolbar) stays one row: its text takes the cells it needs, pushing
    /// what follows on the row right, and is cut with `…` at the edge.
    OneRowBars,
    /// A short label alone on its row (`Sponsored`, `New`: two words at
    /// most, [`MAX_LABEL_CELLS`] cells) right above a title (a heading or
    /// a link) at its left edge goes in front of it: `Sponsored · Title`.
    FoldLabels,
    /// A word is never broken over rows while the screen has the cells
    /// for it: a box narrower than its longest word takes the cells it
    /// needs, and what is at its right starts later or goes under it. Off,
    /// a box keeps Chrome's columns and a long word is cut at its edge
    /// (`Subscriptio` / `ns`).
    WholeWords,
    /// Text runs beside a floated box (an encyclopedia's infobox, a
    /// thumbnail in an article) by the terminal's rows: a paragraph that
    /// starts while the float's rows last is wrapped to the columns beside
    /// it, and what it has left under the float to the whole width. Off,
    /// each box keeps Chrome's columns, and a float taller in rows than
    /// Chrome drew it is pulled apart by the text under it.
    Floats,
}

/// A label [folded](Rule::FoldLabels) into the title under it is at most
/// this many cells.
pub const MAX_LABEL_CELLS: usize = 16;

/// What a rule is, for the config, the command line and the about page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RuleInfo {
    /// The rule this describes.
    pub rule: Rule,
    /// Its name in the config and on the command line.
    pub name: &'static str,
    /// What it does, in a line.
    pub what: &'static str,
    /// Whether it is on by default: off only when it changes what the
    /// page means.
    pub default: bool,
}

/// Every rule, in the about page's order.
pub const RULES: &[RuleInfo] = &[
    RuleInfo {
        rule: Rule::DecorativeImages,
        name: "decorative-images",
        what: "drop spacers, tracking pixels and icons marked decorative",
        default: true,
    },
    RuleInfo {
        rule: Rule::InlinePictures,
        name: "inline-pictures",
        what: "keep small pictures (emotes, badges, icons) in their line",
        default: true,
    },
    RuleInfo {
        rule: Rule::CapPictures,
        name: "cap-pictures",
        what: "cap picture heights; what is under them moves up",
        default: true,
    },
    RuleInfo {
        rule: Rule::Captions,
        name: "captions",
        what: "an Image: line under a picture with alt text; browsers show none",
        default: false,
    },
    RuleInfo {
        rule: Rule::IconButtons,
        name: "icon-buttons",
        what: "show buttons as [ label ] from their name; known icons as glyphs [✕]",
        default: true,
    },
    RuleInfo {
        rule: Rule::SnapGrids,
        name: "snap-grids",
        what: "snap grids to the width, columns from the cells there are",
        default: true,
    },
    RuleInfo {
        rule: Rule::CollapseNav,
        name: "collapse-nav",
        what: "collapse navigation and sidebars to a row on narrow terminals",
        default: true,
    },
    RuleInfo {
        rule: Rule::CollapseGaps,
        name: "collapse-gaps",
        what: "collapse rows blank across the page to one blank row",
        default: true,
    },
    RuleInfo {
        rule: Rule::TextOverPictures,
        name: "text-over-pictures",
        what: "draw a picture of text as its text (changes meaning: off)",
        default: false,
    },
    RuleInfo {
        rule: Rule::LiveTail,
        name: "live-tail",
        what: "live logs show their newest entries unless scrolled up",
        default: true,
    },
    RuleInfo {
        rule: Rule::PageColors,
        name: "page-colors",
        what: "keep saturated text colours, readable; greys follow the terminal",
        default: true,
    },
    RuleInfo {
        rule: Rule::ScreenReaderTwins,
        name: "screen-reader-twins",
        what: "a price shown in parts reads as its screen-reader text ($29.99)",
        default: true,
    },
    RuleInfo {
        rule: Rule::Indicators,
        name: "indicators",
        what: "meters and ratings drawn on a canvas or SVG as native bars and dials",
        default: true,
    },
    RuleInfo {
        rule: Rule::Shelves,
        name: "shelves",
        what: "sideways shelves get a strip that pages them: ‹ 1–3 of 6 ›",
        default: true,
    },
    RuleInfo {
        rule: Rule::Bandwidth,
        name: "bandwidth",
        what: "lower frame rate and tier when the terminal is short of bandwidth",
        default: true,
    },
    RuleInfo {
        rule: Rule::FigureFlow,
        name: "figure-flow",
        what: "stack source figures and captions with surrounding ordinary flow",
        default: true,
    },
    RuleInfo {
        rule: Rule::WrapActionLabels,
        name: "wrap-action-labels",
        what: "wrap complete action names; Shift+F1 lists names in compact mode",
        default: true,
    },
    RuleInfo {
        rule: Rule::BadgeText,
        name: "badge-text",
        what: "a tiny badge before a line's text, or a small icon with a name, reads as that name",
        default: true,
    },
    RuleInfo {
        rule: Rule::OneRowBars,
        name: "one-row-bars",
        what: "a one-row bar (a cookie banner) stays one row, its text cut",
        default: true,
    },
    RuleInfo {
        rule: Rule::WholeWords,
        name: "whole-words",
        what: "never break a word over rows; what is beside it moves",
        default: true,
    },
    RuleInfo {
        rule: Rule::Floats,
        name: "floats",
        what: "run text beside a floated box by the terminal's rows",
        default: true,
    },
    RuleInfo {
        rule: Rule::FoldLabels,
        name: "fold-labels",
        what: "a short label above a title goes in front of it: Sponsored · …",
        default: true,
    },
];

impl Rule {
    /// What the rule is: its entry in [`RULES`].
    pub fn info(self) -> &'static RuleInfo {
        RULES
            .iter()
            .find(|r| r.rule == self)
            .expect("every rule is listed")
    }

    /// Its name in the config and on the command line (`fold-labels`).
    pub fn name(self) -> &'static str {
        self.info().name
    }

    /// The rule with this name.
    pub fn parse(name: &str) -> Option<Rule> {
        RULES
            .iter()
            .find(|r| r.name.eq_ignore_ascii_case(name.trim()))
            .map(|r| r.rule)
    }

    fn bit(self) -> u32 {
        1 << (self as u32)
    }
}

/// Which rules are on.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Adapt(u32);

impl Default for Adapt {
    /// The defaults: every rule that keeps the page's meaning.
    fn default() -> Self {
        let mut adapt = Adapt::none();
        for rule in RULES.iter().filter(|r| r.default) {
            adapt.set(rule.rule, true);
        }
        adapt
    }
}

impl std::fmt::Debug for Adapt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_set()
            .entries(self.active().map(Rule::name))
            .finish()
    }
}

impl Adapt {
    /// No rule: the faithful projection.
    pub const fn none() -> Adapt {
        Adapt(0)
    }

    /// Whether `rule` is on.
    pub fn on(self, rule: Rule) -> bool {
        self.0 & rule.bit() != 0
    }

    /// Turn `rule` on or off.
    pub fn set(&mut self, rule: Rule, on: bool) {
        if on {
            self.0 |= rule.bit();
        } else {
            self.0 &= !rule.bit();
        }
    }

    #[must_use]
    /// These rules, with `rule` turned on or off.
    pub fn with(mut self, rule: Rule, on: bool) -> Adapt {
        self.set(rule, on);
        self
    }

    /// Whether no rule is on: the faithful projection.
    pub fn is_none(self) -> bool {
        self.0 == 0
    }

    /// The rules that are on, in [`RULES`]' order.
    pub fn active(self) -> impl Iterator<Item = Rule> {
        RULES.iter().map(|r| r.rule).filter(move |r| self.on(*r))
    }

    /// `self` changed by a list as the command line takes it:
    /// `-name` switches a rule off, `+name` or `name` on, `none` all off,
    /// `default` back to the defaults; commas or spaces between.
    pub fn apply(mut self, list: &str) -> Result<Adapt, String> {
        for item in list
            .split([',', ' '])
            .map(str::trim)
            .filter(|i| !i.is_empty())
        {
            let (on, name) = match item.strip_prefix('-') {
                Some(name) => (false, name),
                None => (true, item.strip_prefix('+').unwrap_or(item)),
            };
            match name {
                "none" if on => self = Adapt::none(),
                "default" if on => self = Adapt::default(),
                "all" => {
                    for rule in RULES {
                        self.set(rule.rule, on);
                    }
                }
                _ => match Rule::parse(name) {
                    Some(rule) => self.set(rule, on),
                    None => {
                        return Err(format!(
                            "{name:?} is not an adaptation (they are {})",
                            RULES.iter().map(|r| r.name).collect::<Vec<_>>().join(", ")
                        ));
                    }
                },
            }
        }
        Ok(self)
    }
}

/// An image smaller than this many CSS pixels a side is a spacer or a
/// tracking pixel.
pub const DECORATIVE_PX: f64 = 8.0;
/// A marked picture at most this many CSS pixels tall (under a terminal
/// row) is an icon; an 18 px comment avatar is not.
pub const ICON_PX: f64 = 16.0;
/// A drawing with no name at most this many CSS pixels a side, inside a
/// link or a button that has words of its own, is an icon beside them.
pub const WORD_ICON_PX: f64 = 32.0;
/// The most rows a picture takes when pictures are capped.
pub const MAX_PICTURE_ROWS: usize = 14;
/// Below this many columns a terminal is narrow: navigation collapses.
pub const NARROW_COLUMNS: u16 = 100;
/// Text runs beside a float when the columns beside it are at least this
/// many; with fewer, the float has rows of its own.
pub const MIN_BESIDE_FLOAT: usize = 24;
/// A grid card is at least this many cells wide when grids snap.
pub const MIN_GRID_CELLS: usize = 32;
/// A grid whose cards Chrome gave at least this many cells each is left
/// as Chrome arranged it: grids snap only when a card is narrower.
pub const FITTED_GRID_CELLS: usize = 24;
/// A picture of text is a banner at least this many times wider than
/// tall.
pub const BANNER_RATIO: f64 = 4.0;

/// Whether `media` is decorative: a spacer or a tracking pixel (under
/// [`DECORATIVE_PX`] a side), or an icon-sized picture (at most
/// [`ICON_PX`] tall) marked `alt=""`, `aria-hidden` or
/// `role=presentation`. An empty-alt picture of real size (a card's
/// thumbnail, a comment's avatar, titled by the text beside it) is kept.
/// Video, audio, canvases and frames never are.
pub fn decorative(media: &Media) -> bool {
    media.kind == crate::model::MediaKind::Image
        && is_decorative(
            media.rect.width,
            media.rect.height,
            media.empty_alt || media.aria_hidden,
        )
}

/// Whether the page's media `index` is decoration: [`decorative`] by its
/// size and marks, or an icon beside its own words
/// ([`Page::word_icons`](crate::model::Page)).
pub fn decoration(page: &crate::model::Page, index: usize) -> bool {
    page.media.get(index).is_some_and(decorative) || page.word_icons.binary_search(&index).is_ok()
}

/// Whether `media` has nothing to show: a picture (an image, a drawing)
/// whose load ended empty ([`Media::empty`]). Without a name it takes no
/// cells; with one it reads as its name. A picture whose load is still
/// pending keeps its box. A canvas (drawn later by a script), video,
/// audio and frames never are.
pub fn nothing_to_show(media: &Media) -> bool {
    use crate::model::MediaKind;
    media.empty && matches!(media.kind, MediaKind::Image | MediaKind::Svg)
}

/// [`decorative`] from a picture's size and whether it is marked
/// decorative (`alt=""`, `aria-hidden`, `role=presentation`).
pub fn is_decorative(width: f64, height: f64, marked: bool) -> bool {
    width < DECORATIVE_PX || height < DECORATIVE_PX || (marked && height <= ICON_PX)
}

/// Whether `media` is a picture of text: an image with alt text that
/// stands for a heading, a link or a button, or a wide, short banner.
pub fn picture_of_text(media: &Media, cell_height: f64) -> bool {
    media.kind == crate::model::MediaKind::Image
        && !media.alt.trim().is_empty()
        && (media.in_label
            || (media.rect.width >= BANNER_RATIO * media.rect.height
                && media.rect.height <= 3.0 * cell_height))
}

/// Whether `media` is an icon that reads as its name: a small drawing
/// (an inline SVG, or an image whose source is one; at most
/// [`WORD_ICON_PX`] a side: four cells by two) with a short name (at most
/// [`ICON_NAME_CELLS`]), where pictures are drawn in cells (`graphics`
/// off). A handful of cells cannot show a house or a bell, only a smear
/// of its ink; its name, or the name of the link that wraps it alone,
/// says what it is. With a graphics protocol the icon is drawn. A photo
/// (a raster image: an avatar) keeps its cells, as does a picture whose
/// name the text beside it already says, or whose name is a sentence.
pub fn icon_of_name(media: &Media, graphics: bool) -> bool {
    use crate::model::MediaKind;
    let drawing = match media.kind {
        MediaKind::Svg => true,
        MediaKind::Image => {
            let src = media.src.trim_start().to_ascii_lowercase();
            src.starts_with("data:image/svg")
                || src
                    .split(['?', '#'])
                    .next()
                    .is_some_and(|path| path.ends_with(".svg"))
        }
        _ => false,
    };
    let name = media.alt.trim();
    !graphics
        && drawing
        && !name.is_empty()
        && rich::cells::cell_len(name) <= ICON_NAME_CELLS
        && !media.captioned
        && media.rect.width <= WORD_ICON_PX
        && media.rect.height <= WORD_ICON_PX
}

/// The most cells of a name an icon reads as: `Subscriptions`, not a
/// sentence.
pub const ICON_NAME_CELLS: usize = 14;

/// How many rows a picture of `rect` takes, `cell_height` CSS pixels a
/// row, and how many columns of its `columns`: capped, it keeps its
/// aspect ratio, narrower.
pub fn picture_cells(
    rect: Rect,
    columns: usize,
    cell_height: f64,
    adapt: Adapt,
    max_rows: usize,
) -> (usize, usize) {
    let rows = ((rect.height / cell_height.max(1.0)).round() as usize).clamp(1, max_rows);
    if !adapt.on(Rule::CapPictures) || rows <= MAX_PICTURE_ROWS {
        return (rows, columns.max(1));
    }
    let width = (columns as f64 * MAX_PICTURE_ROWS as f64 / rows as f64).round() as usize;
    (MAX_PICTURE_ROWS, width.clamp(1, columns.max(1)))
}

/// The terminal's background, light or dark.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Background {
    /// Light text on a dark background.
    Dark,
    /// Dark text on a light background.
    Light,
}

/// The terminal's background as `COLORFGBG` says it (`15;0`: light text
/// on black), a convention many terminals set; dark when unknown.
pub fn background() -> Background {
    static FOUND: std::sync::OnceLock<Background> = std::sync::OnceLock::new();
    *FOUND.get_or_init(|| {
        let bg = std::env::var("COLORFGBG")
            .ok()
            .and_then(|v| v.rsplit(';').next()?.trim().parse::<u8>().ok());
        match bg {
            Some(7 | 9..=15) => Background::Light,
            _ => Background::Dark,
        }
    })
}

/// How far from grey a colour must be (its chroma, 0 to 1) to keep it.
pub const MIN_CHROMA: f64 = 0.25;

/// A page's CSS colour (`rgb(255, 0, 0)`, `rgba(…)`) for the terminal,
/// by the [page colours](Rule::PageColors) rule: `None` for a grey, a
/// colour near black or white, or a transparent one (the terminal's own
/// foreground then); a saturated one as a rich colour, lifted or darkened
/// until it reads on `background`, keeping its hue.
pub fn page_color(css: &str, background: Background) -> Option<String> {
    let css = css.trim();
    let inner = css
        .strip_prefix("rgba(")
        .or_else(|| css.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<f64> = inner
        .split([',', ' ', '/'])
        .filter(|p| !p.is_empty())
        .map(|p| p.trim().parse::<f64>())
        .collect::<Result<_, _>>()
        .ok()?;
    if parts.len() < 3 || parts.get(3).is_some_and(|a| *a < 0.1) {
        return None;
    }
    let (mut r, mut g, mut b) = (
        parts[0].clamp(0.0, 255.0),
        parts[1].clamp(0.0, 255.0),
        parts[2].clamp(0.0, 255.0),
    );
    let chroma = (r.max(g).max(b) - r.min(g).min(b)) / 255.0;
    if chroma < MIN_CHROMA {
        return None;
    }
    let luma = |r: f64, g: f64, b: f64| (0.2126 * r + 0.7152 * g + 0.0722 * b) / 255.0;
    // Mix toward white (on dark) or black (on light) until it reads.
    for _ in 0..8 {
        let l = luma(r, g, b);
        match background {
            Background::Dark if l < 0.45 => {
                r += (255.0 - r) * 0.2;
                g += (255.0 - g) * 0.2;
                b += (255.0 - b) * 0.2;
            }
            Background::Light if l > 0.55 => {
                r *= 0.8;
                g *= 0.8;
                b *= 0.8;
            }
            _ => break,
        }
    }
    Some(format!(
        "rgb({},{},{})",
        r.round() as u8,
        g.round() as u8,
        b.round() as u8
    ))
}

/// The parts of a CSS colour (`rgb(…)`, `rgba(…)`): red, green and blue,
/// 0 to 255; `None` for another form or a transparent one.
pub(crate) fn rgb_of(css: &str) -> Option<(f64, f64, f64)> {
    let css = css.trim();
    let inner = css
        .strip_prefix("rgba(")
        .or_else(|| css.strip_prefix("rgb("))?
        .strip_suffix(')')?;
    let parts: Vec<f64> = inner
        .split([',', ' ', '/'])
        .filter(|p| !p.is_empty())
        .map(|p| p.trim().parse::<f64>())
        .collect::<Result<_, _>>()
        .ok()?;
    if parts.len() < 3 || parts.get(3).is_some_and(|a| *a < 0.1) {
        return None;
    }
    Some((
        parts[0].clamp(0.0, 255.0),
        parts[1].clamp(0.0, 255.0),
        parts[2].clamp(0.0, 255.0),
    ))
}

/// Black or white, whichever reads on a ground of `rgb` (a contrast of 4.5
/// to 1 at least against any ground): the ink of [`on_ground`], and of
/// text with no colour of its own on a page's backdrop.
pub fn ink(rgb: [u8; 3]) -> &'static str {
    let channel = |c: u8| {
        let c = f64::from(c) / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let luminance = 0.2126 * channel(rgb[0]) + 0.7152 * channel(rgb[1]) + 0.0722 * channel(rgb[2]);
    // Black's contrast against it is (L + 0.05) / 0.05, white's
    // 1.05 / (L + 0.05): the larger wins.
    // (As colours, not the terminal's `black` and `white`: a palette's
    // black is often a grey, and bold black a lighter one.)
    if (luminance + 0.05) / 0.05 >= 1.05 / (luminance + 0.05) {
        "rgb(0,0,0)"
    } else {
        "rgb(255,255,255)"
    }
}

/// The style of text on a ground the page paints (`rgb`: a bar's orange,
/// a button's red), for the terminal: the ground as the page has it, and
/// black or white text on it, whichever reads (a contrast of 4.5 to 1 at
/// least against any ground). `attributes` (`bold underline`) are kept;
/// the text's own colour is not, since it was chosen for the page's
/// ground at the page's lightness.
pub fn on_ground(attributes: &str, rgb: [u8; 3]) -> String {
    let ink = ink(rgb);
    let kept: Vec<&str> = attributes
        .split_whitespace()
        .filter(|word| {
            matches!(
                *word,
                "bold" | "italic" | "underline" | "strike" | "dim" | "reverse"
            )
        })
        .filter(|word| *word != "reverse" && *word != "dim")
        .collect();
    let mut style = kept.join(" ");
    if !style.is_empty() {
        style.push(' ');
    }
    style.push_str(&format!("{ink} on rgb({},{},{})", rgb[0], rgb[1], rgb[2]));
    style
}

/// A page's CSS colour as it is, with the [page colours](Rule::PageColors)
/// rule off: as written on a light terminal (on the page's white
/// [backdrop](backdrop)); on a dark one, with its lightness inverted in
/// OKLab (`L` to `1 - L`, hue and chroma kept), so near-black text becomes
/// near-white and a red stays red (inverting RGB would make it cyan).
/// `None` for a transparent colour or another form.
pub fn raw_color(css: &str, background: Background) -> Option<String> {
    let (r, g, b) = rgb_of(css)?;
    let (r, g, b) = match background {
        Background::Light => (r, g, b),
        Background::Dark => {
            let (l, a, bb) = oklab(r, g, b);
            from_oklab(1.0 - l, a, bb)
        }
    };
    Some(format!(
        "rgb({},{},{})",
        r.round() as u8,
        g.round() as u8,
        b.round() as u8
    ))
}

/// The least chroma (OKLab) a [tint] is drawn with.
const TINT_CHROMA: f64 = 0.06;

/// A tint the page paints under a cell (a diff's added or removed line)
/// for the terminal's `background`, by the [page colours](Rule::PageColors)
/// rule: its hue and chroma kept, its lightness (OKLab) put on the
/// terminal's side, a dark tint on a dark terminal, a pale one on a light
/// one, so the terminal's own text reads on it. A pale green on a white
/// page is a dark green on black; a dark page's dark red stays dark.
pub fn tint(rgb: [u8; 3], background: Background) -> [u8; 3] {
    let (l, a, b) = oklab(f64::from(rgb[0]), f64::from(rgb[1]), f64::from(rgb[2]));
    let l = match background {
        Background::Dark => l.min(1.0 - l).clamp(0.28, 0.34),
        Background::Light => l.max(1.0 - l).clamp(0.88, 0.94),
    };
    // A pale tint's little colour, at the other lightness, would be grey:
    // its hue is given chroma enough to show.
    let chroma = a.hypot(b);
    let (a, b) = if chroma > 0.005 && chroma < TINT_CHROMA {
        (a * TINT_CHROMA / chroma, b * TINT_CHROMA / chroma)
    } else {
        (a, b)
    };
    let (r, g, bb) = from_oklab(l, a, b);
    [r, g, bb].map(|c| c.round().clamp(0.0, 255.0) as u8)
}

/// The background drawn behind the projected page with the page colours
/// rule off: white on a light terminal, so the page reads as designed;
/// black on a dark one, under its inverted colours. A rich style.
pub fn backdrop(background: Background) -> &'static str {
    match background {
        Background::Light => "on rgb(255,255,255)",
        Background::Dark => "on rgb(0,0,0)",
    }
}

/// The background drawn behind the projected page with the page colours
/// rule off. A source background uses the same [`raw_color`] transform as
/// its foreground, preserving their contrast on both light and dark pages.
/// Without a source background, use [`backdrop`] unless `transparent` asks
/// for the terminal's own surface. Inverting a dark page's light text onto
/// an unrelated black fallback would make both text and surface dark.
pub fn page_backdrop(
    page: Option<&str>,
    transparent: bool,
    background: Background,
) -> Option<String> {
    page.and_then(|css| raw_color(css, background))
        .map(|colour| format!("on {colour}"))
        .or_else(|| (!transparent).then(|| backdrop(background).to_string()))
}

/// sRGB (0 to 255) to OKLab.
fn oklab(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let linear = |c: f64| {
        let c = c / 255.0;
        if c <= 0.04045 {
            c / 12.92
        } else {
            ((c + 0.055) / 1.055).powf(2.4)
        }
    };
    let (r, g, b) = (linear(r), linear(g), linear(b));
    let l = (0.412_221_470_8 * r + 0.536_332_536_3 * g + 0.051_445_992_9 * b).cbrt();
    let m = (0.211_903_498_2 * r + 0.680_699_545_1 * g + 0.107_396_956_6 * b).cbrt();
    let s = (0.088_302_461_9 * r + 0.281_718_837_6 * g + 0.629_978_700_5 * b).cbrt();
    (
        0.210_454_255_3 * l + 0.793_617_785_0 * m - 0.004_072_046_8 * s,
        1.977_998_495_1 * l - 2.428_592_205_0 * m + 0.450_593_709_9 * s,
        0.025_904_037_1 * l + 0.782_771_766_2 * m - 0.808_675_766_0 * s,
    )
}

/// OKLab to sRGB (0 to 255), clamped into the gamut.
fn from_oklab(l: f64, a: f64, b: f64) -> (f64, f64, f64) {
    let l_ = (l + 0.396_337_777_4 * a + 0.215_803_757_3 * b).powi(3);
    let m_ = (l - 0.105_561_345_8 * a - 0.063_854_172_8 * b).powi(3);
    let s_ = (l - 0.089_484_177_5 * a - 1.291_485_548_0 * b).powi(3);
    let r = 4.076_741_662_1 * l_ - 3.307_711_591_3 * m_ + 0.230_969_929_2 * s_;
    let g = -1.268_438_004_6 * l_ + 2.609_757_401_1 * m_ - 0.341_319_396_5 * s_;
    let b = -0.004_196_086_3 * l_ - 0.703_418_614_7 * m_ + 1.707_614_701_0 * s_;
    let gamma = |c: f64| {
        let c = c.clamp(0.0, 1.0);
        let c = if c <= 0.003_130_8 {
            12.92 * c
        } else {
            1.055 * c.powf(1.0 / 2.4) - 0.055
        };
        c * 255.0
    };
    (gamma(r), gamma(g), gamma(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parts(rich: &str) -> (f64, f64, f64) {
        rgb_of(rich.replace(',', ", ").as_str()).unwrap()
    }

    /// A colour's hue in degrees, from OKLab.
    fn hue(rgb: (f64, f64, f64)) -> f64 {
        let (_, a, b) = oklab(rgb.0, rgb.1, rgb.2);
        b.atan2(a).to_degrees()
    }

    #[test]
    fn raw_colours_invert_lightness_on_a_dark_terminal_and_keep_their_hue() {
        // Near-black page text comes out near-white on a dark terminal...
        let text = parts(&raw_color("rgb(17, 17, 17)", Background::Dark).unwrap());
        assert!(
            text.0 > 185.0 && text.1 > 185.0 && text.2 > 185.0,
            "{text:?}"
        );
        // ...and stays as written on a light one.
        assert_eq!(
            raw_color("rgb(17, 17, 17)", Background::Light).as_deref(),
            Some("rgb(17,17,17)")
        );
        // A saturated red keeps its hue in both modes (RGB inversion would
        // make it cyan).
        let red = (220.0, 20.0, 20.0);
        for background in [Background::Dark, Background::Light] {
            let out = parts(&raw_color("rgb(220, 20, 20)", background).unwrap());
            assert!(
                out.0 > out.1 + 60.0 && out.0 > out.2 + 60.0,
                "{background:?} {out:?}"
            );
            assert!((hue(out) - hue(red)).abs() < 12.0, "{background:?} {out:?}");
        }
        assert_eq!(raw_color("rgba(0, 0, 0, 0)", Background::Dark), None);
        // White behind the page on a light terminal, black on a dark one.
        assert_eq!(
            page_backdrop(None, false, Background::Dark).as_deref(),
            Some("on rgb(0,0,0)")
        );
        assert_eq!(page_backdrop(None, true, Background::Dark), None);
        assert_eq!(
            page_backdrop(Some("rgb(255, 255, 255)"), true, Background::Light).as_deref(),
            Some("on rgb(255,255,255)")
        );
        assert_eq!(backdrop(Background::Light), "on rgb(255,255,255)");
        assert_eq!(backdrop(Background::Dark), "on rgb(0,0,0)");
        // OKLab round-trips.
        let (l, a, b) = oklab(12.0, 200.0, 99.0);
        let back = from_oklab(l, a, b);
        assert!((back.0 - 12.0).abs() < 0.5 && (back.1 - 200.0).abs() < 0.5);
    }

    #[test]
    fn text_on_a_pages_ground_is_black_or_white_whichever_reads() {
        // An orange bar: black reads (7 to 1), white does not (3 to 1).
        assert_eq!(
            on_ground("bold underline bright_blue", [255, 102, 0]),
            "bold underline rgb(0,0,0) on rgb(255,102,0)"
        );
        // A dark red button: white.
        assert_eq!(
            on_ground("", [140, 0, 0]),
            "rgb(255,255,255) on rgb(140,0,0)"
        );
        // Whatever the ground, the ink's contrast is 4.5 to 1 or more.
        let channel = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        for r in (0..=255).step_by(15) {
            for g in (0..=255).step_by(15) {
                for b in (0..=255).step_by(15) {
                    let rgb = [r as u8, g as u8, b as u8];
                    let l = 0.2126 * channel(rgb[0])
                        + 0.7152 * channel(rgb[1])
                        + 0.0722 * channel(rgb[2]);
                    let contrast = if on_ground("", rgb).starts_with("rgb(0,0,0)") {
                        (l + 0.05) / 0.05
                    } else {
                        1.05 / (l + 0.05)
                    };
                    assert!(contrast >= 4.5, "{rgb:?}: {contrast}");
                }
            }
        }
        // Dim and reverse would undo it: dropped.
        assert_eq!(
            on_ground("dim reverse italic", [0, 0, 200]),
            "italic rgb(255,255,255) on rgb(0,0,200)"
        );
    }

    #[test]
    fn defaults_keep_meaning() {
        let adapt = Adapt::default();
        assert!(adapt.on(Rule::DecorativeImages) && adapt.on(Rule::LiveTail));
        assert!(!adapt.on(Rule::TextOverPictures));
        // No browser shows alt text beside a picture that loaded.
        assert!(!adapt.on(Rule::Captions));
        assert!(adapt.on(Rule::WholeWords));
        assert!(Adapt::none().is_none());
        assert_eq!(RULES.len(), 22);
        for info in RULES {
            assert_eq!(Rule::parse(info.name), Some(info.rule));
        }
    }

    #[test]
    fn lists_switch_rules_off_and_on() {
        let adapt = Adapt::default()
            .apply("-decorative-images,-collapse-nav")
            .unwrap();
        assert!(!adapt.on(Rule::DecorativeImages) && !adapt.on(Rule::CollapseNav));
        assert!(adapt.on(Rule::IconButtons));
        let adapt = adapt
            .apply("+text-over-pictures decorative-images")
            .unwrap();
        assert!(adapt.on(Rule::TextOverPictures) && adapt.on(Rule::DecorativeImages));
        assert!(Adapt::default().apply("none").unwrap().is_none());
        assert!(Adapt::default().apply("-all").unwrap().is_none());
        assert_eq!(Adapt::none().apply("default").unwrap(), Adapt::default());
        assert!(
            Adapt::default()
                .apply("-nope")
                .unwrap_err()
                .contains("decorative-images")
        );
    }

    #[test]
    fn saturated_colours_stay_readable_and_greys_follow_the_terminal() {
        // A red "LIVE" and a coral author's name stay; light enough already.
        assert_eq!(
            page_color("rgb(255, 127, 80)", Background::Dark).as_deref(),
            Some("rgb(255,127,80)")
        );
        // Greys and near-black or near-white text take the terminal's own.
        for grey in [
            "rgb(17, 17, 17)",
            "rgb(102, 102, 102)",
            "rgb(240, 240, 245)",
        ] {
            assert_eq!(page_color(grey, Background::Dark), None, "{grey}");
        }
        assert_eq!(page_color("rgba(255, 0, 0, 0)", Background::Dark), None);
        // A dark blue is lifted on a dark terminal, darkened stays on light.
        let lifted = page_color("rgb(20, 40, 160)", Background::Dark).unwrap();
        assert_ne!(lifted, "rgb(20,40,160)");
        assert_eq!(
            page_color("rgb(20, 40, 160)", Background::Light).as_deref(),
            Some("rgb(20,40,160)")
        );
        // A yellow is darkened on a light terminal.
        assert_ne!(
            page_color("rgb(255, 215, 0)", Background::Light).as_deref(),
            Some("rgb(255,215,0)")
        );
    }

    #[test]
    fn capped_pictures_keep_their_shape() {
        let rect = Rect::new(0.0, 0.0, 400.0, 28.0 * 18.0);
        assert_eq!(
            picture_cells(rect, 50, 18.0, Adapt::default(), 200),
            (MAX_PICTURE_ROWS, 25)
        );
        assert_eq!(picture_cells(rect, 50, 18.0, Adapt::none(), 200), (28, 50));
    }

    #[test]
    fn a_tint_is_put_on_the_terminals_side_with_its_hue() {
        // A light page's pale green, and a dark page's dark red.
        let green = tint([221, 255, 221], Background::Dark);
        assert!(
            green[1] > green[0] && green[1] > green[2] && green[1] < 90,
            "{green:?}"
        );
        let red = tint([40, 18, 20], Background::Light);
        assert!(red[0] > red[1] && red[1] > 180, "{red:?}");
    }
}
