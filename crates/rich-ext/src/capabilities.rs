//! Terminal capability detection with provenance. No probes: every answer is
//! derived from environment variables and tty facts supplied through an
//! [`Environment`], so detection is deterministic under a [`MapEnvironment`].
//!
//! # Detection rules
//!
//! Each field of a [`Report`] is decided by the first rule that matches, in
//! this order: an explicit [`Overrides`] value, a `RICH_*` override variable,
//! then the heuristics below.
//!
//! * **colour** — non-empty `NO_COLOR` → none; `FORCE_COLOR` (`0`/`false` →
//!   none, `1` → 16, `2` → 256, `3` → truecolor, other values → at least 16,
//!   ignoring the tty check); not a terminal → none, unless a CI provider whose
//!   log viewer renders ANSI is detected (GitHub/Gitea Actions → truecolor;
//!   GitLab, Buildkite, CircleCI, Travis, AppVeyor, Drone, Azure Pipelines,
//!   TeamCity → 16, after the `supports-color` package's table); `TERM=dumb` →
//!   none; `COLORTERM=truecolor|24bit` → truecolor; `WT_SESSION` (Windows
//!   Terminal), kitty, `TERM_PROGRAM` iTerm.app/WezTerm/vscode/ghostty or a
//!   `TERM` naming `direct`/`truecolor` → truecolor; `TERM_PROGRAM=Apple_Terminal`
//!   or a `TERM` containing `256` → 256; Windows → truecolor (as core does);
//!   anything else → 16.
//! * **unicode** — the first non-empty of `LC_ALL`, `LC_CTYPE`, `LANG`: UTF-8 →
//!   yes, `C`/`POSIX` → yes (Python coerces the C locale to UTF-8, which is
//!   what upstream rich then sees), any other explicit charset → no;
//!   `WT_SESSION` → yes; otherwise yes by default, matching core's
//!   `ascii_only(false)` default.
//! * **hyperlinks** (OSC 8) — only for terminals known to support them and only
//!   on a tty: iTerm2, WezTerm, kitty, Windows Terminal, VS Code, ghostty, foot,
//!   contour, DomTerm and VTE ≥ 0.50 (`VTE_VERSION` ≥ 5000: GNOME Terminal,
//!   Tilix, Terminator…). Inside tmux/screen, on `TERM=dumb` or anywhere else:
//!   no. Alacritty (≥ 0.11) supports them but does not publish its version, so
//!   it is left out on purpose — override with `RICH_HYPERLINKS=1`.
//! * **graphics** — on a tty only: kitty (`TERM=xterm-kitty` or
//!   `KITTY_WINDOW_ID`) and Ghostty → kitty; `TERM_PROGRAM` iTerm.app or WezTerm → iTerm
//!   inline images; else the Sixel heuristic → sixel. **sixel** is reported
//!   separately (WezTerm speaks both): `WT_SESSION` (unless `TERM_PROGRAM`
//!   names another terminal, such as VS Code's, which inherits it from a
//!   Windows Terminal it was started in), a `TERM` containing
//!   `sixel`/`mlterm`/`foot`, or `TERM_PROGRAM` wezterm/mintty. These are
//!   guesses: a program that can ask the terminal
//!   ([`graphics::query_graphics`](crate::graphics::query_graphics), on Unix
//!   and on Windows) trusts its answer over them.
//!   Inside tmux or screen, graphics transport is unknown and defaults to none;
//!   an explicit override still takes precedence. rs-rich-art follows the
//!   same rules for a console that has no render environment; one table of
//!   cases (`tests/fixtures/graphics_detection.tsv`) is checked against both.
//! * **cell pixels** — `RICH_CELL_PIXELS=WxH`, then, on a terminal, its
//!   window size in pixels divided by its cells; else unknown.
//! * **width / height** — `RICH_WIDTH`/`RICH_HEIGHT`, then `COLUMNS`/`LINES`,
//!   then the terminal's reported size, then 80×25.
//! * **interactive** — stdout is a terminal.
//! * **animation** — interactive, not CI, not `TERM=dumb`, and no
//!   reduced-motion preference (`RICH_A11Y` containing `reduced-motion`,
//!   `no-animation` or `screen-reader`).
//!
//! # Override variables
//!
//! `RICH_COLOR=none|16|256|truecolor` (or `windows`, the legacy console),
//! `RICH_UNICODE=0|1`,
//! `RICH_HYPERLINKS=0|1`, `RICH_GRAPHICS=none|sixel|kitty|iterm`,
//! `RICH_SIXEL=0|1` (the CLI's existing variable, kept as an alias: `1` means
//! sixel graphics, `0` means no sixel), `RICH_ANIMATION=0|1`, `RICH_WIDTH`,
//! `RICH_HEIGHT`. Booleans also accept `true/false/yes/no/on/off`. Invalid values
//! are ignored and listed in [`Report::warnings`].
//!
//! # One detector
//!
//! This is the one capability detector: a [`Report`] becomes the
//! [`TargetCapabilities`] a [`RenderTarget`](crate::target::RenderTarget)
//! renders for with [`Report::to_target_capabilities`]. Until 0.1.0 the
//! `target` module had a second pipeline (`TargetObservations`,
//! `TargetOverrides`, `CapabilityOrigin`, `resolve_capabilities`); it is
//! merged here. Facts the caller observed itself, such as a
//! built console's resolved width and colour system, go into a report as
//! [`Origin::Observed`] fields: start from [`Report::default`], set the
//! fields, then [`Report::apply`] the [`Overrides`].
//!
//! ```
//! use rich_ext::capabilities::{ColorDepth, Field, Origin, Overrides, Report};
//! use rich_ext::environment::Support;
//!
//! let mut report = Report::default()
//!     .width(Field::new(100, Origin::Observed, "the console's width"))
//!     .color(Field::new(ColorDepth::Ansi256, Origin::Observed, "the console's colour system"));
//! report.apply(&Overrides::default().width(Some(60)));
//! let caps = report.to_target_capabilities();
//! assert_eq!((caps.width, caps.height), (60, 25));
//! assert_eq!(report.width.origin, Origin::Override);
//! assert_eq!(report.height.origin, Origin::Default);
//! assert_eq!(caps.sixel, Support::Unsupported);
//! ```

use crate::environment::{CellPixels, Support, TargetCapabilities};
use rich::{ColorSystem, Console, ConsoleOptions, Renderable, Segment, Table, Text};
use std::collections::BTreeMap;
use std::io::IsTerminal;

/// Environment facts detection reads. Implement it to feed detection from
/// anywhere; [`SystemEnvironment`] reads the process, [`MapEnvironment`] a map.
///
/// This trait is open: it is meant to be implemented outside rs-rich-ext, by
/// users and plugins. A method added to it later has a default body, so an
/// implementation keeps compiling.
pub trait Environment {
    /// An environment variable, `None` when unset or not Unicode.
    fn var(&self, name: &str) -> Option<String>;
    /// Whether stdout is a terminal.
    fn is_terminal(&self) -> bool;
    /// The terminal size in cells `(width, height)`, when known.
    fn size(&self) -> Option<(usize, usize)>;
    /// Whether this is Windows (core assumes truecolor there).
    fn is_windows(&self) -> bool {
        false
    }
    /// The size of one cell in pixels `(width, height)`, when the terminal
    /// reports its window size in pixels. Used by
    /// [`GraphicsEnvironment`](crate::graphics::GraphicsEnvironment).
    fn cell_pixels(&self) -> Option<(u16, u16)> {
        None
    }
}

/// The real process environment: `std::env`, stdout's tty status and the
/// size core's console detects.
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemEnvironment;

impl Environment for SystemEnvironment {
    fn var(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }
    fn is_terminal(&self) -> bool {
        std::io::stdout().is_terminal()
    }
    fn size(&self) -> Option<(usize, usize)> {
        // Core falls back to 80×25 when the size is unknown; only a terminal
        // has a size worth reporting.
        if !self.is_terminal() {
            return None;
        }
        let console = Console::builder().force_terminal(true).build();
        Some((console.width(), console.height()))
    }
    fn is_windows(&self) -> bool {
        cfg!(windows)
    }
    fn cell_pixels(&self) -> Option<(u16, u16)> {
        if !self.is_terminal() {
            return None;
        }
        let (cells, pixels) = crate::graphics::stdout_window()?;
        // `from_window` keeps each side within `CellPixels::MAX` (512).
        CellPixels::from_window(pixels, cells).map(|c| (c.width() as u16, c.height() as u16))
    }
}

/// A deterministic environment for tests and CI.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct MapEnvironment {
    /// The environment variables.
    pub vars: BTreeMap<String, String>,
    /// Whether stdout is a terminal.
    pub terminal: bool,
    /// The terminal's size as `(columns, rows)`, when known.
    pub size: Option<(usize, usize)>,
    /// Whether the platform is Windows.
    pub windows: bool,
    /// The cell size in pixels the terminal reports, if any.
    pub cell_pixels: Option<(u16, u16)>,
}

impl MapEnvironment {
    /// Set `vars`: the environment variables.
    #[must_use]
    pub fn vars(mut self, vars: BTreeMap<String, String>) -> Self {
        self.vars = vars;
        self
    }
}

impl MapEnvironment {
    /// An empty, non-terminal environment.
    pub fn new() -> Self {
        Self::default()
    }
    /// An empty terminal environment.
    pub fn tty() -> Self {
        Self {
            terminal: true,
            ..Self::default()
        }
    }
    /// Set a variable.
    #[must_use]
    pub fn var(mut self, name: &str, value: &str) -> Self {
        self.vars.insert(name.into(), value.into());
        self
    }
    /// Set the terminal flag.
    #[must_use]
    pub fn terminal(mut self, terminal: bool) -> Self {
        self.terminal = terminal;
        self
    }
    /// Set the reported size.
    #[must_use]
    pub fn size(mut self, width: usize, height: usize) -> Self {
        self.size = Some((width, height));
        self
    }
    /// Mark the environment as Windows.
    #[must_use]
    pub fn windows(mut self, windows: bool) -> Self {
        self.windows = windows;
        self
    }
    /// Set the cell size in pixels the terminal reports.
    #[must_use]
    pub fn cell_pixels(mut self, width: u16, height: u16) -> Self {
        self.cell_pixels = Some((width, height));
        self
    }
}

impl Environment for MapEnvironment {
    fn var(&self, name: &str) -> Option<String> {
        self.vars.get(name).cloned()
    }
    fn is_terminal(&self) -> bool {
        self.terminal
    }
    fn size(&self) -> Option<(usize, usize)> {
        self.size
    }
    fn is_windows(&self) -> bool {
        self.windows
    }
    fn cell_pixels(&self) -> Option<(u16, u16)> {
        self.cell_pixels
    }
}

/// Where a capability value came from.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[non_exhaustive]
pub enum Origin {
    /// An explicit [`Overrides`] value.
    Override,
    /// An environment variable, named.
    Environment(String),
    /// Nothing said anything; the documented default.
    Default,
    /// Derived from other facts (tty status, terminal identity, platform).
    Inferred,
    /// Observed by the caller and handed in, rather than read from the
    /// environment here: a built console's resolved width or colour
    /// system, say. (`target`'s `CapabilityOrigin::Detected` until 0.1.0.)
    Observed,
}

impl std::fmt::Display for Origin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Origin::Override => f.write_str("override"),
            Origin::Environment(name) => write!(f, "environment ({name})"),
            Origin::Default => f.write_str("default"),
            Origin::Inferred => f.write_str("inferred"),
            Origin::Observed => f.write_str("observed"),
        }
    }
}

/// A value with its provenance and a human reason (`"COLORTERM=truecolor"`).
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
pub struct Field<T> {
    /// The value.
    pub value: T,
    /// Where it came from.
    pub origin: Origin,
    /// Why, for people (`COLORTERM=truecolor`).
    pub reason: String,
}

impl<T> Field<T> {
    /// A value, where it came from, and why.
    pub fn new(value: T, origin: Origin, reason: impl Into<String>) -> Self {
        Self {
            value,
            origin,
            reason: reason.into(),
        }
    }
}

/// Colour depth, ordered from none to truecolor.
///
/// Each depth is one of core's colour systems ([`color_system`](Self::color_system)
/// and [`from_color_system`](Self::from_color_system) round-trip), so a
/// report carries a colour system unchanged to the
/// [`TargetCapabilities`] it gives.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
pub enum ColorDepth {
    /// No colour.
    None,
    /// The legacy Windows console: 16 colours written through the console
    /// API ([`ColorSystem::Windows`], which core renders differently from
    /// `Standard`). Never detected from the environment (on Windows the
    /// detector reports truecolor, as core does); it comes from what a
    /// caller observed or configured. Below `Ansi16` in the order.
    Windows,
    /// The 16 ANSI colours.
    Ansi16,
    /// The 256-colour palette.
    Ansi256,
    /// 24-bit colour.
    TrueColor,
}

impl ColorDepth {
    /// The core colour system, `None` for no colour.
    pub fn color_system(self) -> Option<ColorSystem> {
        match self {
            ColorDepth::None => None,
            ColorDepth::Windows => Some(ColorSystem::Windows),
            ColorDepth::Ansi16 => Some(ColorSystem::Standard),
            ColorDepth::Ansi256 => Some(ColorSystem::EightBit),
            ColorDepth::TrueColor => Some(ColorSystem::Truecolor),
        }
    }
    /// The depth of a core colour system.
    pub fn from_color_system(system: Option<ColorSystem>) -> Self {
        match system {
            None => ColorDepth::None,
            Some(ColorSystem::Standard) => ColorDepth::Ansi16,
            Some(ColorSystem::Windows) => ColorDepth::Windows,
            Some(ColorSystem::EightBit) => ColorDepth::Ansi256,
            Some(ColorSystem::Truecolor) => ColorDepth::TrueColor,
            // A colour system core adds later: assume the fewest colours.
            Some(_) => ColorDepth::Ansi16,
        }
    }
    /// Parse `none|16|256|truecolor` (also `0`, `24bit`, `8bit`), and
    /// `windows` for the legacy console.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "none" | "0" | "no" | "off" | "false" => Some(ColorDepth::None),
            "windows" => Some(ColorDepth::Windows),
            "16" | "standard" | "ansi" => Some(ColorDepth::Ansi16),
            "256" | "8bit" | "eightbit" => Some(ColorDepth::Ansi256),
            "truecolor" | "24bit" | "16m" => Some(ColorDepth::TrueColor),
            _ => None,
        }
    }
    /// `none`, `windows`, `16`, `256` or `truecolor`.
    pub fn name(self) -> &'static str {
        match self {
            ColorDepth::None => "none",
            ColorDepth::Windows => "windows",
            ColorDepth::Ansi16 => "16",
            ColorDepth::Ansi256 => "256",
            ColorDepth::TrueColor => "truecolor",
        }
    }
}

/// An inline graphics protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[cfg_attr(feature = "serde", serde(rename_all = "snake_case"))]
#[non_exhaustive]
pub enum Graphics {
    /// No inline graphics.
    None,
    /// Sixel graphics.
    Sixel,
    /// Kitty's graphics protocol.
    Kitty,
    /// iTerm2's inline images.
    Iterm,
}

impl Graphics {
    /// Parse `none|sixel|kitty|iterm`.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "none" | "0" | "no" | "off" | "false" => Some(Graphics::None),
            "sixel" => Some(Graphics::Sixel),
            "kitty" => Some(Graphics::Kitty),
            "iterm" | "iterm2" => Some(Graphics::Iterm),
            _ => None,
        }
    }
    /// `none`, `sixel`, `kitty` or `iterm`.
    pub fn name(self) -> &'static str {
        match self {
            Graphics::None => "none",
            Graphics::Sixel => "sixel",
            Graphics::Kitty => "kitty",
            Graphics::Iterm => "iterm",
        }
    }
}

/// Caller overrides, applied last with [`Origin::Override`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct Overrides {
    /// The colour depth.
    pub color: Option<ColorDepth>,
    /// Whether the terminal draws Unicode.
    pub unicode: Option<bool>,
    /// Whether the terminal shows OSC 8 hyperlinks.
    pub hyperlinks: Option<bool>,
    /// The inline graphics protocol.
    pub graphics: Option<Graphics>,
    /// Whether the terminal draws Sixel graphics.
    pub sixel: Option<bool>,
    /// Whether output may animate.
    pub animation: Option<bool>,
    /// Whether a person can answer prompts.
    pub interactive: Option<bool>,
    /// The width in cells.
    pub width: Option<usize>,
    /// The height in cells.
    pub height: Option<usize>,
}

impl Overrides {
    /// Set `color`: the colour depth.
    #[must_use]
    pub fn color(mut self, color: Option<ColorDepth>) -> Self {
        self.color = color;
        self
    }

    /// Set `unicode`: whether the terminal draws Unicode.
    #[must_use]
    pub fn unicode(mut self, unicode: Option<bool>) -> Self {
        self.unicode = unicode;
        self
    }

    /// Set `hyperlinks`: whether the terminal shows OSC 8 hyperlinks.
    #[must_use]
    pub fn hyperlinks(mut self, hyperlinks: Option<bool>) -> Self {
        self.hyperlinks = hyperlinks;
        self
    }

    /// Set `graphics`: the inline graphics protocol.
    #[must_use]
    pub fn graphics(mut self, graphics: Option<Graphics>) -> Self {
        self.graphics = graphics;
        self
    }

    /// Set `sixel`: whether the terminal draws Sixel graphics.
    #[must_use]
    pub fn sixel(mut self, sixel: Option<bool>) -> Self {
        self.sixel = sixel;
        self
    }

    /// Set `animation`: whether output may animate.
    #[must_use]
    pub fn animation(mut self, animation: Option<bool>) -> Self {
        self.animation = animation;
        self
    }

    /// Set `interactive`: whether a person can answer prompts.
    #[must_use]
    pub fn interactive(mut self, interactive: Option<bool>) -> Self {
        self.interactive = interactive;
        self
    }

    /// Set `width`: the width in cells.
    #[must_use]
    pub fn width(mut self, width: Option<usize>) -> Self {
        self.width = width;
        self
    }

    /// Set `height`: the height in cells.
    #[must_use]
    pub fn height(mut self, height: Option<usize>) -> Self {
        self.height = height;
        self
    }
}

/// The documented override variables, in report order.
pub const OVERRIDE_VARS: &[&str] = &[
    "RICH_COLOR",
    "RICH_UNICODE",
    "RICH_HYPERLINKS",
    "RICH_GRAPHICS",
    "RICH_SIXEL",
    "RICH_ANIMATION",
    "RICH_WIDTH",
    "RICH_HEIGHT",
];

/// Parse a boolean override (`0|1|true|false|yes|no|on|off`).
pub fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => Some(true),
        "0" | "false" | "no" | "off" => Some(false),
        _ => None,
    }
}

/// A detection result. Every field records its provenance.
#[derive(Clone, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize))]
#[non_exhaustive]
pub struct Report {
    /// The colour depth.
    pub color: Field<ColorDepth>,
    /// Whether the terminal draws Unicode.
    pub unicode: Field<bool>,
    /// Whether the terminal shows OSC 8 hyperlinks.
    pub hyperlinks: Field<bool>,
    /// The inline graphics protocol.
    pub graphics: Field<Graphics>,
    /// Whether the terminal draws Sixel graphics.
    pub sixel: Field<bool>,
    /// The width in cells.
    pub width: Field<usize>,
    /// The height in cells.
    pub height: Field<usize>,
    /// Whether a person can answer prompts.
    pub interactive: Field<bool>,
    /// Whether output may animate.
    pub animation: Field<bool>,
    /// The size of one cell in pixels, when known. Not part of the
    /// serialized report or of [`rows`](Self::rows).
    #[cfg_attr(feature = "serde", serde(skip))]
    pub cell_pixels: Field<Option<CellPixels>>,
    /// The identified terminal (`"iTerm.app"`, `"Windows Terminal"`…), if any.
    pub terminal: Option<String>,
    /// The identified CI provider, if any.
    pub ci: Option<String>,
    /// Override values that could not be parsed.
    pub warnings: Vec<String>,
}

impl Report {
    /// Set `color`: the colour depth.
    #[must_use]
    pub fn color(mut self, color: Field<ColorDepth>) -> Self {
        self.color = color;
        self
    }

    /// Set `unicode`: whether the terminal draws Unicode.
    #[must_use]
    pub fn unicode(mut self, unicode: Field<bool>) -> Self {
        self.unicode = unicode;
        self
    }

    /// Set `hyperlinks`: whether the terminal shows OSC 8 hyperlinks.
    #[must_use]
    pub fn hyperlinks(mut self, hyperlinks: Field<bool>) -> Self {
        self.hyperlinks = hyperlinks;
        self
    }

    /// Set `graphics`: the inline graphics protocol.
    #[must_use]
    pub fn graphics(mut self, graphics: Field<Graphics>) -> Self {
        self.graphics = graphics;
        self
    }

    /// Set `sixel`: whether the terminal draws Sixel graphics.
    #[must_use]
    pub fn sixel(mut self, sixel: Field<bool>) -> Self {
        self.sixel = sixel;
        self
    }

    /// Set `width`: the width in cells.
    #[must_use]
    pub fn width(mut self, width: Field<usize>) -> Self {
        self.width = width;
        self
    }

    /// Set `height`: the height in cells.
    #[must_use]
    pub fn height(mut self, height: Field<usize>) -> Self {
        self.height = height;
        self
    }

    /// Set `interactive`: whether a person can answer prompts.
    #[must_use]
    pub fn interactive(mut self, interactive: Field<bool>) -> Self {
        self.interactive = interactive;
        self
    }

    /// Set `animation`: whether output may animate.
    #[must_use]
    pub fn animation(mut self, animation: Field<bool>) -> Self {
        self.animation = animation;
        self
    }

    /// Set `cell_pixels`: the size of one cell in pixels, when known.
    #[must_use]
    pub fn cell_pixels(mut self, cell_pixels: Field<Option<CellPixels>>) -> Self {
        self.cell_pixels = cell_pixels;
        self
    }

    /// Set `terminal`: the identified terminal (`"iTerm.app"`, `"Windows Terminal"`…), if any.
    #[must_use]
    pub fn terminal(mut self, terminal: Option<String>) -> Self {
        self.terminal = terminal;
        self
    }

    /// Set `ci`: the identified CI provider, if any.
    #[must_use]
    pub fn ci(mut self, ci: Option<String>) -> Self {
        self.ci = ci;
        self
    }

    /// Set `warnings`: override values that could not be parsed.
    #[must_use]
    pub fn warnings(mut self, warnings: Vec<String>) -> Self {
        self.warnings = warnings;
        self
    }
}

/// Nothing known: an 80×25 destination that is not a terminal, with no
/// colour, hyperlinks, graphics or animation and with Unicode (core's
/// defaults), each field [`Origin::Default`]. The start of a report built
/// from what the caller observed (see the [module docs](self)).
impl Default for Report {
    fn default() -> Self {
        let nothing = |value| Field::new(value, Origin::Default, "nothing known");
        Report {
            color: Field::new(ColorDepth::None, Origin::Default, "nothing known"),
            unicode: nothing(true),
            hyperlinks: nothing(false),
            graphics: Field::new(Graphics::None, Origin::Default, "nothing known"),
            sixel: nothing(false),
            width: Field::new(80, Origin::Default, "default 80"),
            height: Field::new(25, Origin::Default, "default 25"),
            interactive: nothing(false),
            animation: nothing(false),
            cell_pixels: Field::new(None, Origin::Default, "nothing known"),
            terminal: None,
            ci: None,
            warnings: Vec::new(),
        }
    }
}

/// Capability detection. See the [module docs](self) for the rules.
#[derive(Clone, Copy, Debug, Default)]
pub struct Capabilities;

const CI_PROVIDERS: &[(&str, &str, ColorDepth)] = &[
    ("GITHUB_ACTIONS", "GitHub Actions", ColorDepth::TrueColor),
    ("GITEA_ACTIONS", "Gitea Actions", ColorDepth::TrueColor),
    ("GITLAB_CI", "GitLab CI", ColorDepth::Ansi16),
    ("BUILDKITE", "Buildkite", ColorDepth::Ansi16),
    ("CIRCLECI", "CircleCI", ColorDepth::Ansi16),
    ("TRAVIS", "Travis CI", ColorDepth::Ansi16),
    ("APPVEYOR", "AppVeyor", ColorDepth::Ansi16),
    ("DRONE", "Drone", ColorDepth::Ansi16),
    ("TF_BUILD", "Azure Pipelines", ColorDepth::Ansi16),
    ("TEAMCITY_VERSION", "TeamCity", ColorDepth::Ansi16),
    ("JENKINS_URL", "Jenkins", ColorDepth::None),
    (
        "BITBUCKET_BUILD_NUMBER",
        "Bitbucket Pipelines",
        ColorDepth::None,
    ),
];

struct Probe<'a> {
    env: &'a dyn Environment,
}

impl Probe<'_> {
    fn get(&self, name: &str) -> Option<String> {
        self.env.var(name).filter(|v| !v.is_empty())
    }
    fn term(&self) -> String {
        self.get("TERM").unwrap_or_default().to_ascii_lowercase()
    }
    fn program(&self) -> String {
        self.get("TERM_PROGRAM").unwrap_or_default()
    }
    fn kitty(&self) -> Option<String> {
        if self.term() == "xterm-kitty" {
            Some("TERM=xterm-kitty".into())
        } else {
            self.get("KITTY_WINDOW_ID")
                .map(|_| "KITTY_WINDOW_ID".into())
        }
    }
    fn ci(&self) -> Option<(&'static str, &'static str, ColorDepth)> {
        CI_PROVIDERS
            .iter()
            .find(|(var, _, _)| self.get(var).is_some_and(|v| v != "false"))
            .copied()
            .or_else(|| {
                self.get("CI")
                    .filter(|v| !matches!(v.to_ascii_lowercase().as_str(), "0" | "false"))
                    .map(|_| ("CI", "CI", ColorDepth::None))
            })
    }
    fn terminal(&self) -> Option<String> {
        if self.windows_terminal() {
            return Some("Windows Terminal".into());
        }
        if self.kitty().is_some() {
            return Some("kitty".into());
        }
        if let Some(p) = self.get("TERM_PROGRAM") {
            return Some(p);
        }
        self.get("VTE_VERSION").map(|v| format!("VTE {v}"))
    }
    /// Windows Terminal's `WT_SESSION`, unless `TERM_PROGRAM` names
    /// another terminal: a program started from Windows Terminal (VS Code)
    /// passes the variable on to the terminals it opens, which are not
    /// Windows Terminal.
    fn windows_terminal(&self) -> bool {
        self.get("WT_SESSION").is_some() && self.get("TERM_PROGRAM").is_none()
    }
    fn sixel(&self) -> Option<String> {
        if self.windows_terminal() {
            return Some("WT_SESSION".into());
        }
        let term = self.term();
        if ["sixel", "mlterm", "foot"].iter().any(|t| term.contains(t)) {
            return Some(format!("TERM={}", self.get("TERM").unwrap_or_default()));
        }
        let program = self.program().to_ascii_lowercase();
        if program.contains("wezterm") || program.contains("mintty") {
            return Some(format!("TERM_PROGRAM={}", self.program()));
        }
        None
    }
    fn reduced_motion(&self) -> Option<String> {
        let list = self.get("RICH_A11Y")?;
        list.split(',')
            .map(|item| item.trim().to_ascii_lowercase())
            .find(|item| {
                matches!(
                    item.as_str(),
                    "reduced-motion" | "no-animation" | "screen-reader"
                )
            })
            .map(|item| format!("RICH_A11Y={item}"))
    }
}

fn from_var(name: &str) -> Origin {
    Origin::Environment(name.into())
}

/// Independent Kitty features: selecting a protocol does not establish either.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub struct KittyFeatures {
    /// Kitty's Unicode placeholders, which keep an image in the text grid.
    pub unicode_placeholders: bool,
    /// Kitty's native animation (frames the terminal plays).
    pub native_animation: bool,
}

impl KittyFeatures {
    /// Set `unicode_placeholders`: Kitty's Unicode placeholders, which keep an
    /// image in the text grid.
    #[must_use]
    pub fn unicode_placeholders(mut self, unicode_placeholders: bool) -> Self {
        self.unicode_placeholders = unicode_placeholders;
        self
    }

    /// Set `native_animation`: Kitty's native animation (frames the terminal plays).
    #[must_use]
    pub fn native_animation(mut self, native_animation: bool) -> Self {
        self.native_animation = native_animation;
        self
    }
}

/// Graphics feature evidence, separate from the legacy literal-compatible report.
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct GraphicsFeatureReport {
    /// Whether Kitty's Unicode placeholders are available.
    pub unicode_placeholders: Field<bool>,
    /// Whether Kitty's native animation is available.
    pub native_animation: Field<bool>,
    /// Whether iTerm2's inline images are available.
    pub iterm: Field<bool>,
    /// Whether Sixel graphics are available.
    pub sixel: Field<bool>,
    /// What could not be read, for people.
    pub warnings: Vec<String>,
}

impl GraphicsFeatureReport {
    /// The Kitty features this report found.
    pub fn kitty_features(&self) -> KittyFeatures {
        KittyFeatures {
            unicode_placeholders: self.unicode_placeholders.value,
            native_animation: self.native_animation.value,
        }
    }
}

// Override variables, parsed once.
fn parsed<T>(
    p: &Probe<'_>,
    name: &str,
    parse: impl Fn(&str) -> Option<T>,
    warnings: &mut Vec<String>,
) -> Option<Field<T>> {
    let raw = p.get(name)?;
    match parse(&raw) {
        Some(value) => Some(Field::new(value, from_var(name), format!("{name}={raw}"))),
        None => {
            warnings.push(format!("ignored {name}={raw:?}: unrecognised value"));
            None
        }
    }
}

impl Capabilities {
    /// Resolve independent image features without terminal probes. Ghostty's
    /// native Kitty animation arrived in stable 1.4.0; unknown/development
    /// versions conservatively use software frames. Overrides are assertions,
    /// not evidence that a multiplexer transports a protocol.
    pub fn graphics_features(env: &dyn Environment) -> GraphicsFeatureReport {
        let p = Probe { env };
        let report = Self::detect(env);
        let ghostty = p.program().eq_ignore_ascii_case("ghostty") || p.term().contains("ghostty");
        let kitty = !ghostty && p.kitty().is_some();
        let direct = env.is_terminal() && p.get("TMUX").is_none() && p.get("STY").is_none();
        let identified = |value, reason| Field::new(value, Origin::Inferred, reason);
        let mut warnings = Vec::new();
        let placeholders = parsed(&p, "RICH_KITTY_PLACEHOLDERS", parse_bool, &mut warnings)
            .unwrap_or_else(|| {
                identified(
                    direct && (kitty || ghostty),
                    "direct Kitty/ Ghostty placeholder support",
                )
            });
        let version = p.get("TERM_PROGRAM_VERSION").and_then(|v| {
            let parts: Vec<_> = v.split('.').map(str::parse::<u32>).collect();
            match parts.as_slice() {
                [Ok(major), Ok(minor), Ok(patch)] => Some((*major, *minor, *patch)),
                _ => None,
            }
        });
        let animation = parsed(&p, "RICH_KITTY_ANIMATION", parse_bool, &mut warnings)
            .unwrap_or_else(|| {
                Field::new(
                    direct && (kitty || (ghostty && version.is_some_and(|v| v >= (1, 4, 0)))),
                    if ghostty {
                        from_var("TERM_PROGRAM_VERSION")
                    } else {
                        Origin::Inferred
                    },
                    "Kitty or stable Ghostty >= 1.4.0; unknown versions require software playback",
                )
            });
        GraphicsFeatureReport {
            unicode_placeholders: placeholders,
            native_animation: animation,
            iterm: identified(
                report.graphics.value == Graphics::Iterm,
                "selected iTerm image route",
            ),
            sixel: report.sixel,
            warnings,
        }
    }

    /// Detect from `env` with no caller overrides.
    pub fn detect(env: &dyn Environment) -> Report {
        Self::detect_with(env, &Overrides::default())
    }

    /// Detect from the real process environment.
    pub fn system() -> Report {
        Self::detect(&SystemEnvironment)
    }

    /// Detect from `env`, then apply `overrides`.
    pub fn detect_with(env: &dyn Environment, overrides: &Overrides) -> Report {
        let p = Probe { env };
        let mut warnings = Vec::new();
        let tty = env.is_terminal();
        let term = p.term();
        let program = p.program();
        let ci = p.ci();

        let size = |v: &str| v.trim().parse::<usize>().ok().filter(|v| *v > 0);

        // Colour.
        let color = parsed(&p, "RICH_COLOR", ColorDepth::parse, &mut warnings)
            .unwrap_or_else(|| detect_color(&p, tty, &term, &program, ci, env.is_windows()));

        // Unicode.
        let unicode = parsed(&p, "RICH_UNICODE", parse_bool, &mut warnings).unwrap_or_else(|| {
            for name in ["LC_ALL", "LC_CTYPE", "LANG"] {
                if let Some(value) = p.get(name) {
                    let lower = value.to_ascii_lowercase();
                    let charset = lower.split('@').next().unwrap_or("");
                    let reason = format!("{name}={value}");
                    return if charset.contains("utf-8") || charset.contains("utf8") {
                        Field::new(true, from_var(name), reason)
                    } else if matches!(charset, "c" | "posix") {
                        Field::new(true, from_var(name), format!("{reason} (coerced to UTF-8)"))
                    } else {
                        Field::new(false, from_var(name), format!("{reason} is not UTF-8"))
                    };
                }
            }
            if p.get("WT_SESSION").is_some() {
                return Field::new(true, from_var("WT_SESSION"), "Windows Terminal");
            }
            Field::new(true, Origin::Default, "no locale set; UTF-8 assumed")
        });

        // Hyperlinks.
        let hyperlinks = parsed(&p, "RICH_HYPERLINKS", parse_bool, &mut warnings)
            .unwrap_or_else(|| detect_hyperlinks(&p, tty, &term, &program));

        // Graphics and sixel.
        let sixel_alias = parsed(&p, "RICH_SIXEL", parse_bool, &mut warnings);
        let graphics_var = parsed(&p, "RICH_GRAPHICS", Graphics::parse, &mut warnings);
        let sixel = if let Some(g) = &graphics_var {
            Field::new(
                g.value == Graphics::Sixel,
                g.origin.clone(),
                g.reason.clone(),
            )
        } else if let Some(s) = &sixel_alias {
            s.clone()
        } else if !tty {
            Field::new(false, Origin::Inferred, "stdout is not a terminal")
        } else if p.get("TMUX").is_some() || p.get("STY").is_some() {
            Field::new(
                false,
                Origin::Inferred,
                "multiplexer graphics transport unknown",
            )
        } else if let Some(reason) = p.sixel() {
            let origin = from_var(reason.split('=').next().unwrap_or(&reason));
            Field::new(true, origin, reason)
        } else {
            Field::new(
                false,
                Origin::Default,
                "no sixel-capable terminal identified",
            )
        };
        let graphics = if let Some(g) = graphics_var {
            g
        } else if let Some(s) = sixel_alias {
            let value = if s.value {
                Graphics::Sixel
            } else {
                Graphics::None
            };
            Field::new(value, s.origin, s.reason)
        } else if !tty {
            Field::new(Graphics::None, Origin::Inferred, "stdout is not a terminal")
        } else if p.get("TMUX").is_some() || p.get("STY").is_some() {
            Field::new(
                Graphics::None,
                Origin::Inferred,
                "multiplexer graphics transport unknown",
            )
        } else if program.eq_ignore_ascii_case("ghostty") || term.contains("ghostty") {
            let reason = if program.eq_ignore_ascii_case("ghostty") {
                format!("TERM_PROGRAM={program}")
            } else {
                format!("TERM={term}")
            };
            Field::new(
                Graphics::Kitty,
                from_var(reason.split('=').next().unwrap_or("TERM")),
                reason,
            )
        } else if let Some(reason) = p.kitty() {
            let origin = from_var(reason.split('=').next().unwrap_or(&reason));
            Field::new(Graphics::Kitty, origin, reason)
        } else if program == "iTerm.app" || program.eq_ignore_ascii_case("wezterm") {
            Field::new(
                Graphics::Iterm,
                from_var("TERM_PROGRAM"),
                format!("TERM_PROGRAM={program}"),
            )
        } else if sixel.value {
            Field::new(Graphics::Sixel, sixel.origin.clone(), sixel.reason.clone())
        } else {
            Field::new(
                Graphics::None,
                Origin::Default,
                "no graphics protocol identified",
            )
        };

        // Dimensions.
        let dimension =
            |rich: &str, var: &str, index: usize, default: usize, w: &mut Vec<String>| {
                parsed(&p, rich, size, w)
                    .or_else(|| parsed(&p, var, size, w))
                    .unwrap_or_else(|| match env.size() {
                        Some(s) => {
                            let v = if index == 0 { s.0 } else { s.1 };
                            Field::new(v, Origin::Inferred, "terminal size")
                        }
                        None => Field::new(default, Origin::Default, format!("default {default}")),
                    })
            };
        let width = dimension("RICH_WIDTH", "COLUMNS", 0, 80, &mut warnings);
        let height = dimension("RICH_HEIGHT", "LINES", 1, 25, &mut warnings);

        let interactive = if tty {
            Field::new(true, Origin::Inferred, "stdout is a terminal")
        } else {
            Field::new(false, Origin::Inferred, "stdout is not a terminal")
        };

        let mut report = Report {
            color,
            unicode,
            hyperlinks,
            graphics,
            sixel,
            width,
            height,
            interactive,
            animation: Field::new(false, Origin::Default, ""),
            cell_pixels: cell_pixels_field(env, tty),
            terminal: p.terminal(),
            ci: ci.map(|(_, name, _)| name.to_owned()),
            warnings,
        };
        report.apply(overrides);
        let animation_var = parsed(&p, "RICH_ANIMATION", parse_bool, &mut report.warnings);
        report.animation = match (overrides.animation, animation_var) {
            (Some(v), _) => Field::new(v, Origin::Override, "override"),
            (None, Some(field)) => field,
            (None, None) => {
                if !report.interactive.value {
                    Field::new(false, Origin::Inferred, "not interactive")
                } else if let Some((var, name, _)) = ci {
                    Field::new(false, from_var(var), format!("running in {name}"))
                } else if term == "dumb" {
                    Field::new(false, from_var("TERM"), "TERM=dumb")
                } else if let Some(reason) = p.reduced_motion() {
                    Field::new(false, from_var("RICH_A11Y"), reason)
                } else {
                    Field::new(true, Origin::Inferred, "interactive terminal")
                }
            }
        };
        report.escape_controls();
        report
    }
}

/// How sure a protocol's `value` is, from its `origin`: `Confirmed` only
/// when the user said so or the caller observed it.
fn support(value: bool, origin: &Origin) -> Support {
    match (value, origin) {
        (false, _) => Support::Unsupported,
        (true, Origin::Override) => Support::Confirmed,
        (true, Origin::Environment(name)) if name.starts_with("RICH_") => Support::Confirmed,
        (true, Origin::Observed) => Support::Confirmed,
        (true, _) => Support::Inferred,
    }
}

/// The cell size: the `RICH_CELL_PIXELS=WxH` override, then, on a
/// terminal (`interactive`), the window size in pixels `env` reports.
pub(crate) fn cell_pixels_field(
    env: &dyn Environment,
    interactive: bool,
) -> Field<Option<CellPixels>> {
    match env.var("RICH_CELL_PIXELS").filter(|v| !v.is_empty()) {
        Some(value) => match CellPixels::parse(&value) {
            Some(cell) => Field::new(
                Some(cell),
                Origin::Environment("RICH_CELL_PIXELS".into()),
                format!("RICH_CELL_PIXELS={cell}"),
            ),
            None => Field::new(None, Origin::Default, "RICH_CELL_PIXELS is not WxH"),
        },
        None => match env
            .cell_pixels()
            .filter(|(w, h)| *w > 0 && *h > 0)
            .map(|(w, h)| CellPixels::new(w.into(), h.into()))
        {
            Some(cell) if interactive => Field::new(
                Some(cell),
                Origin::Inferred,
                "terminal window size in pixels",
            ),
            _ => Field::new(None, Origin::Default, "the terminal did not report pixels"),
        },
    }
}

/// `text` with control and bidi characters written as escapes (`\u{1b}`),
/// so an environment value quoted in a reason is inert wherever it is shown.
fn escape_controls(text: &str) -> String {
    if !text
        .chars()
        .any(|c| c.is_control() || crate::sanitize::is_bidi_control(c))
    {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len() + 8);
    for c in text.chars() {
        if c.is_control() || crate::sanitize::is_bidi_control(c) {
            out.push_str(&format!("\\u{{{:x}}}", c as u32));
        } else {
            out.push(c);
        }
    }
    out
}

impl Report {
    /// Escape the environment values that reasons and facts quote.
    fn escape_controls(&mut self) {
        for reason in [
            &mut self.color.reason,
            &mut self.unicode.reason,
            &mut self.hyperlinks.reason,
            &mut self.graphics.reason,
            &mut self.sixel.reason,
            &mut self.width.reason,
            &mut self.height.reason,
            &mut self.interactive.reason,
            &mut self.animation.reason,
            &mut self.cell_pixels.reason,
        ] {
            *reason = escape_controls(reason);
        }
        for warning in &mut self.warnings {
            *warning = escape_controls(warning);
        }
        for value in [&mut self.terminal, &mut self.ci].into_iter().flatten() {
            *value = escape_controls(value);
        }
    }
}

fn detect_color(
    p: &Probe<'_>,
    tty: bool,
    term: &str,
    program: &str,
    ci: Option<(&str, &str, ColorDepth)>,
    windows: bool,
) -> Field<ColorDepth> {
    use ColorDepth::*;
    if let Some(v) = p.get("NO_COLOR") {
        return Field::new(None, from_var("NO_COLOR"), format!("NO_COLOR={v}"));
    }
    // An empty FORCE_COLOR is ignored, as force-color.org specifies.
    let force = p.get("FORCE_COLOR");
    if let Some(force) = &force {
        let reason = format!("FORCE_COLOR={force}");
        match force.trim().to_ascii_lowercase().as_str() {
            "0" | "false" => return Field::new(None, from_var("FORCE_COLOR"), reason),
            "1" => return Field::new(Ansi16, from_var("FORCE_COLOR"), reason),
            "2" => return Field::new(Ansi256, from_var("FORCE_COLOR"), reason),
            "3" => return Field::new(TrueColor, from_var("FORCE_COLOR"), reason),
            _ => {}
        }
    }
    if !tty && force.is_none() {
        if let Some((var, name, depth)) = ci.filter(|c| c.2 != None) {
            return Field::new(depth, from_var(var), format!("{name} renders ANSI logs"));
        }
        return Field::new(None, Origin::Inferred, "stdout is not a terminal");
    }
    if term == "dumb" {
        return Field::new(None, from_var("TERM"), "TERM=dumb");
    }
    let terminal = detect_terminal_depth(p, term, program, windows);
    if let Some(force) = force {
        // FORCE_COLOR with no level: at least 16 colours.
        let depth = terminal.value.max(Ansi16);
        let reason = if terminal.value >= Ansi16 && terminal.origin != Origin::Default {
            terminal.reason
        } else {
            format!("FORCE_COLOR={force}")
        };
        return Field::new(depth, from_var("FORCE_COLOR"), reason);
    }
    terminal
}

fn detect_terminal_depth(
    p: &Probe<'_>,
    term: &str,
    program: &str,
    windows: bool,
) -> Field<ColorDepth> {
    use ColorDepth::*;
    if let Some(v) = p.get("COLORTERM") {
        let lower = v.to_ascii_lowercase();
        if lower.contains("truecolor") || lower.contains("24bit") {
            return Field::new(TrueColor, from_var("COLORTERM"), format!("COLORTERM={v}"));
        }
    }
    if p.get("WT_SESSION").is_some() {
        return Field::new(TrueColor, from_var("WT_SESSION"), "Windows Terminal");
    }
    if let Some(reason) = p.kitty() {
        let origin = from_var(reason.split('=').next().unwrap_or(&reason));
        return Field::new(TrueColor, origin, reason);
    }
    if ["iTerm.app", "WezTerm", "vscode", "ghostty"]
        .iter()
        .any(|t| program.eq_ignore_ascii_case(t))
    {
        return Field::new(
            TrueColor,
            from_var("TERM_PROGRAM"),
            format!("TERM_PROGRAM={program}"),
        );
    }
    let raw_term = p.get("TERM").unwrap_or_default();
    if term.contains("direct") || term.contains("truecolor") {
        return Field::new(TrueColor, from_var("TERM"), format!("TERM={raw_term}"));
    }
    if program == "Apple_Terminal" {
        return Field::new(
            Ansi256,
            from_var("TERM_PROGRAM"),
            "TERM_PROGRAM=Apple_Terminal",
        );
    }
    if term.contains("256") {
        return Field::new(Ansi256, from_var("TERM"), format!("TERM={raw_term}"));
    }
    if windows {
        return Field::new(TrueColor, Origin::Inferred, "Windows console");
    }
    if !term.is_empty() {
        return Field::new(Ansi16, from_var("TERM"), format!("TERM={raw_term}"));
    }
    Field::new(Ansi16, Origin::Default, "terminal with no TERM")
}

fn detect_hyperlinks(p: &Probe<'_>, tty: bool, term: &str, program: &str) -> Field<bool> {
    if !tty {
        return Field::new(false, Origin::Inferred, "stdout is not a terminal");
    }
    if term == "dumb" {
        return Field::new(false, from_var("TERM"), "TERM=dumb");
    }
    if p.get("TMUX").is_some() || term.starts_with("screen") || term.starts_with("tmux") {
        let origin = if p.get("TMUX").is_some() {
            from_var("TMUX")
        } else {
            from_var("TERM")
        };
        return Field::new(false, origin, "inside a multiplexer");
    }
    if p.get("WT_SESSION").is_some() {
        return Field::new(true, from_var("WT_SESSION"), "Windows Terminal");
    }
    if let Some(reason) = p.kitty() {
        let origin = from_var(reason.split('=').next().unwrap_or(&reason));
        return Field::new(true, origin, reason);
    }
    if [
        "iTerm.app",
        "WezTerm",
        "vscode",
        "ghostty",
        "contour",
        "DomTerm",
    ]
    .iter()
    .any(|t| program.eq_ignore_ascii_case(t))
    {
        return Field::new(
            true,
            from_var("TERM_PROGRAM"),
            format!("TERM_PROGRAM={program}"),
        );
    }
    if let Some(v) = p.get("VTE_VERSION") {
        let ok = v.trim().parse::<u32>().is_ok_and(|n| n >= 5000);
        let reason = format!("VTE_VERSION={v}");
        return Field::new(ok, from_var("VTE_VERSION"), reason);
    }
    if ["foot", "contour", "xterm-ghostty"]
        .iter()
        .any(|t| term.starts_with(t))
    {
        return Field::new(true, from_var("TERM"), format!("TERM={term}"));
    }
    if p.get("DOMTERM").is_some() {
        return Field::new(true, from_var("DOMTERM"), "DOMTERM");
    }
    Field::new(
        false,
        Origin::Default,
        "terminal not known to support OSC 8",
    )
}

impl Report {
    /// Apply caller overrides with [`Origin::Override`].
    pub fn apply(&mut self, o: &Overrides) {
        fn set<T>(field: &mut Field<T>, value: Option<T>) {
            if let Some(value) = value {
                *field = Field::new(value, Origin::Override, "override");
            }
        }
        set(&mut self.color, o.color);
        set(&mut self.unicode, o.unicode);
        set(&mut self.hyperlinks, o.hyperlinks);
        if let Some(g) = o.graphics {
            set(&mut self.graphics, Some(g));
            if o.sixel.is_none() {
                set(&mut self.sixel, Some(g == Graphics::Sixel));
            }
        }
        set(&mut self.sixel, o.sixel);
        set(&mut self.animation, o.animation);
        set(&mut self.interactive, o.interactive);
        set(&mut self.width, o.width);
        set(&mut self.height, o.height);
    }

    /// The core capabilities this report describes, for a
    /// [`RenderTarget`](crate::target::RenderTarget). A graphics protocol
    /// (Sixel from [`sixel`](Self::sixel), Kitty and iTerm2 from
    /// [`graphics`](Self::graphics)) is `Confirmed` only when the user said
    /// so (an override or a `RICH_*` variable) or the caller observed it
    /// ([`Origin::Observed`]); a heuristic's yes is `Inferred`. The colour
    /// system is the report's [`ColorDepth`]'s, the legacy console's
    /// `Windows` included; the cell size is [`cell_pixels`](Self::cell_pixels).
    pub fn to_target_capabilities(&self) -> TargetCapabilities {
        TargetCapabilities::default()
            .width(self.width.value)
            .height(self.height.value)
            .color_system(self.color.value.color_system())
            .interactive(self.interactive.value)
            .unicode(self.unicode.value)
            .hyperlinks(self.hyperlinks.value)
            .sixel(support(self.sixel.value, &self.sixel.origin))
            .kitty(support(
                self.graphics.value == Graphics::Kitty,
                &self.graphics.origin,
            ))
            .iterm(support(
                self.graphics.value == Graphics::Iterm,
                &self.graphics.origin,
            ))
            .cell_pixels(self.cell_pixels.value)
    }

    /// `(capability, value, origin, reason)` rows in a fixed order.
    pub fn rows(&self) -> Vec<(&'static str, String, &Origin, &str)> {
        let yes = |b: bool| if b { "yes" } else { "no" }.to_owned();
        vec![
            (
                "color",
                self.color.value.name().into(),
                &self.color.origin,
                &self.color.reason,
            ),
            (
                "unicode",
                yes(self.unicode.value),
                &self.unicode.origin,
                &self.unicode.reason,
            ),
            (
                "hyperlinks",
                yes(self.hyperlinks.value),
                &self.hyperlinks.origin,
                &self.hyperlinks.reason,
            ),
            (
                "graphics",
                self.graphics.value.name().into(),
                &self.graphics.origin,
                &self.graphics.reason,
            ),
            (
                "sixel",
                yes(self.sixel.value),
                &self.sixel.origin,
                &self.sixel.reason,
            ),
            (
                "width",
                self.width.value.to_string(),
                &self.width.origin,
                &self.width.reason,
            ),
            (
                "height",
                self.height.value.to_string(),
                &self.height.origin,
                &self.height.reason,
            ),
            (
                "interactive",
                yes(self.interactive.value),
                &self.interactive.origin,
                &self.interactive.reason,
            ),
            (
                "animation",
                yes(self.animation.value),
                &self.animation.origin,
                &self.animation.reason,
            ),
        ]
    }
}

/// A table of a [`Report`]: capability | value | source.
#[derive(Debug)]
pub struct CapabilityReport<'a> {
    report: &'a Report,
}

impl<'a> CapabilityReport<'a> {
    /// A view of `report`.
    pub fn new(report: &'a Report) -> Self {
        Self { report }
    }
}

impl Renderable for CapabilityReport<'_> {
    fn rich_render(&self, console: &Console, options: &ConsoleOptions) -> Vec<Segment> {
        let mut table = Table::new();
        table.add_column("Capability");
        table.add_column("Value");
        table.add_column("Source");
        for (name, value, origin, reason) in self.report.rows() {
            let source = if reason.is_empty() || reason == "override" {
                origin.to_string()
            } else {
                format!("{origin}: {reason}")
            };
            // Values come from the environment, so they are data, not markup.
            table.add_row_text(vec![Text::new(name), Text::new(value), Text::new(source)]);
        }
        let facts = [("terminal", &self.report.terminal), ("ci", &self.report.ci)];
        for (name, value) in facts {
            if let Some(value) = value {
                table.add_row_text(vec![
                    Text::new(name),
                    Text::new(value.as_str()),
                    Text::new("inferred"),
                ]);
            }
        }
        for warning in &self.report.warnings {
            table.add_row_text(vec![
                Text::new("warning"),
                Text::new(""),
                Text::new(warning.as_str()),
            ]);
        }
        table.rich_render(console, options)
    }
}
