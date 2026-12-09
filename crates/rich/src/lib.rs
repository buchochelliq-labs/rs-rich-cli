//! # rich
//!
//! A **faithful** Rust port of the Python [`rich`](https://github.com/Textualize/rich)
//! terminal-rendering library. This crate mirrors upstream module-for-module.
//! Its version is independent SemVer; the upstream release it reflects
//! (currently `rich` 15.0.0) is recorded in [`UPSTREAM.toml`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-v0.1.0/UPSTREAM.toml).
//!
//! **Guide:** [the guide's core
//! section](https://buchochelliq-labs.github.io/rs-rich-cli/guide/core/) on the
//! rs-rich site shows it in use; these pages are the API reference.
//!
//! Local features and the plugin registry live in the separate `rich-ext` crate
//! — do **not** add non-upstream behavior here. See [`AGENTS.md`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-v0.1.0/AGENTS.md).
//!
//! ## Example
//!
//! A [`Console`] prints console markup and any renderable, such as a
//! [`Table`]. This one captures its output as plain text, 50 columns wide,
//! so the example can check it; `Console::builder().build()` writes to the
//! terminal.
//!
//! ```
//! use rich::{Console, Table};
//!
//! let console = Console::builder().width(50).build();
//! let text = console.export_text(|console| {
//!     console.print_str("Hello, [bold magenta]World[/bold magenta]!");
//!
//!     let mut table = Table::new().title("Star Wars Movies");
//!     table.add_column("Released");
//!     table.add_column("Title");
//!     table.add_row(&["May 25, 1977", "Star Wars Ep. IV: A New Hope"]);
//!     console.print(&table);
//! });
//! assert!(text.starts_with("Hello, World!\n"));
//! assert!(text.contains("│ May 25, 1977 │ Star Wars Ep. IV: A New Hope │"));
//! ```
//!
//! Each main type has an example of its own, taken from upstream's docs
//! where it has one: [`Console`], [`Text`], [`Table`], [`Panel`], [`Tree`],
//! [`Progress`], [`Syntax`], [`Markdown`](markdown::Markdown), [`Columns`],
//! [`Layout`] and [`Live`].
//!
//! ## What is ported
//!
//! - Console and styling: [`console`], [`style`], [`color`], [`segment`],
//!   [`markup`], [`theme`], [`control`], [`screen`], [`export`].
//! - Text: [`text`], [`cells`], [`wrap`], [`emoji`], [`highlighter`], [`ansi`].
//! - Renderables: [`panel`], [`table`], [`tree`], [`layout`], [`columns`],
//!   [`align`], [`padding`], [`constrain`], [`rule`], [`bar`], [`markdown`],
//!   [`syntax`], [`json`], [`pretty`], [`scope`], [`log_render`].
//!   (`rich_ext::traceback` renders Rust errors; it is not a port.)
//! - Live output: [`live`], [`progress`] (with [`track`]), [`progress_bar`],
//!   [`spinner`], [`status`].
//! - Input and paging: [`prompt`], [`pager`].
//! - Extension points: [`protocol`], [`measure`].
//!
//! ## Cargo features
//!
//! - `syntax` *(default)*: [`syntax`] with syntect as the code highlighter
//!   used when none is given. Implies `code`.
//! - `markdown` *(default)*: [`markdown`], parsed with pulldown-cmark.
//!   Implies `code`, not `syntax`.
//! - `code`: [`syntax`] and the [`CodeHighlighter`] plumbing without syntect.
//!   A `Syntax` or Markdown code block highlights with its own highlighter or
//!   the console's default ([`ConsoleCodeHighlighting`]); with neither it
//!   renders as plain code in the same layout. Use
//!   `default-features = false, features = ["code", "markdown"]` to keep
//!   `Syntax` and `Markdown` without syntect and its dependencies.
//! - `onig`: Oniguruma (C) as syntect's regex engine, an opt-in divergence
//!   ([`docs/DIVERGENCES.md`](https://buchochelliq-labs.github.io/rs-rich-cli/DIVERGENCES/#26-optional-oniguruma-regex-engine-onig) §26). The parse cache and escape-safe JSON that
//!   were core features before 0.1.0 are rs-rich-ext's now.
//!
//! ## Public dependencies
//!
//! Two foreign types are part of this crate's API, so their major versions
//! are this crate's to follow:
//!
//! - [`compact_str`](https://docs.rs/compact_str)'s [`CompactString`], re-exported
//!   as `rich::CompactString`: the type of [`Segment::text`] and
//!   [`Color::name`], taken by [`Segment::new`] and [`Segment::control`]. Core follows
//!   `compact_str`'s major version: a new major of `compact_str` is a new
//!   major of this crate.
//! - [`serde_json`](https://docs.rs/serde_json)'s `Value`, taken by
//!   [`Json::from_data`] and `PrettyValue::from(&Value)`. Core follows
//!   `serde_json` 1.x.
//!
//! The `syntax` and `markdown` features use syntect and pulldown-cmark
//! internally only: none of their types is in the API.
//!
//! ## Threads
//!
//! [`Renderable`] and [`Highlighter`] have `Send + Sync` as supertraits,
//! so every renderable and highlighter is `Send` and `Sync`: [`Text`],
//! [`Segment`], [`Table`], [`Tree`], the renderables that wrap another one
//! ([`Panel`], [`Padding`], [`Align`], [`VerticalCenter`], [`Constrain`],
//! [`Styled`], [`Layout`], [`Screen`], [`LiveRender`]), which hold a plain
//! `Box<dyn Renderable>`, and the animated ones ([`Progress`], [`Status`],
//! [`Spinner`]), whose render-time state is atomic or behind a lock.
//! [`Console`], [`Style`], [`Color`] and [`Theme`] are `Send` and `Sync`
//! too; [`LogRender`] is `Send` only.
//! [`tests/auto_traits.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-v0.1.0/crates/rich/tests/auto_traits.rs) asserts this at compile time, so losing either
//! trait on a type is caught as a breaking change.
//!
//! Most modules are partial ports of their upstream counterpart; the per-module
//! status and parity evidence are in [`docs/PORTING.md`](https://buchochelliq-labs.github.io/rs-rich-cli/PORTING/).

#![deny(missing_docs)]
#![deny(missing_debug_implementations)]
// docs.rs badges each feature-gated item with the feature it needs.
#![cfg_attr(docsrs, feature(doc_cfg))]

pub mod align;
pub mod ansi;
pub mod bar;
pub mod r#box;
mod cell_widths;
pub mod cells;
pub mod color;
mod color_names;
pub mod columns;
pub mod console;
pub mod constrain;
pub mod containers;
pub mod control;
pub mod emoji;
mod emoji_codes;
pub mod errors;
pub mod export;
pub mod file_proxy;
pub mod filesize;
pub mod highlighter;
pub mod json;
pub mod layout;
pub mod live;
pub mod live_render;
pub mod log_render;
#[cfg(feature = "markdown")]
pub mod markdown;
#[cfg(feature = "markdown")]
mod markdown_url;
pub mod markup;
pub mod measure;
pub mod padding;
pub mod pager;
pub mod panel;
pub mod pretty;
pub mod progress;
pub mod progress_bar;
pub mod prompt;
pub mod protocol;
mod pyformat;
pub mod ratio;
pub mod region;
mod render_state;
mod repr_patterns;
pub mod rule;
pub mod scope;
pub mod screen;
pub mod segment;
pub mod spinner;
mod spinner_data;
pub mod status;
pub mod style;
pub mod styled;
pub mod svg;
#[cfg(feature = "code")]
pub mod syntax;
pub mod table;
pub mod terminal_theme;
pub mod text;
pub mod theme;
pub mod tree;
pub mod wrap;

/// The string type of rich's per-cell text: [`Segment::text`] and
/// [`Color::name`]. Inline up to 24 bytes (so a short run or a colour's
/// name allocates nothing), and a `&str` when read. Re-exported from
/// [`compact_str`](https://docs.rs/compact_str), whose major version this
/// crate follows (see [Public dependencies](crate#public-dependencies)).
pub use compact_str::CompactString;

/// Python's `repr(float)`: the shortest string that round-trips, in Python's
/// spelling (`1e+16`, `inf`, `nan`). A port helper for `Json` and `Pretty`,
/// reachable for rs-rich-ext only; not part of the public API.
#[doc(hidden)]
pub use crate::pyformat::float_repr;

// A small, curated prelude mirroring the most-used names from `rich`'s top level.
pub use crate::align::{Align, HorizontalAlign, VerticalAlign, VerticalCenter};
pub use crate::ansi::AnsiDecoder;
pub use crate::bar::Bar;
pub use crate::color::{Color, ColorSystem, ColorTriplet};
pub use crate::columns::Columns;
pub use crate::console::{
    Console, ConsoleDimensions, ConsoleOptions, ExportHtmlOptions, ExportSvgOptions, Justify,
    LogObject, LogOptions, Overflow, RenderHook, RenderStrOptions, ScreenContext, ScreenUpdate,
    ThemeContext,
};
pub use crate::constrain::Constrain;
pub use crate::control::{Control, ControlType};
pub use crate::emoji::EmojiVariant;
pub use crate::errors::{Result, RichError};
pub use crate::file_proxy::{FileProxy, ProxyStream, ProxyTarget};
pub use crate::highlighter::{
    ISO8601Highlighter, JSONHighlighter, NullHighlighter, RegexHighlighter, ReprHighlighter,
};
pub use crate::json::Json;
pub use crate::layout::{Layout, LayoutRender, Splitter};
pub use crate::live::{AutoLive, Live, LiveHandle, LiveOptions, LivePanic};
pub use crate::live_render::{LiveRender, VerticalOverflow};
pub use crate::log_render::{LogLevel, LogRecord, LogRender, level_text};
pub use crate::padding::Padding;
pub use crate::pager::{Pager, SystemPager};
pub use crate::panel::Panel;
pub use crate::pretty::{Pretty, PrettyValue};
pub use crate::progress::{
    BarColumn, CustomColumn, CustomProgressColumn, LiveProgress, Progress, ProgressColumn,
    ProgressReader, SpinnerColumn, Task, TaskId, TaskUpdate, TextColumn, TimeRemainingColumn,
    Track, TrackStdout, track,
};
pub use crate::progress_bar::ProgressBar;
pub use crate::protocol::{
    CodeHighlighter, CodeHighlighting, ConsoleCodeHighlighting, FenceRenderer, HighlightError,
    HighlightSpan, HighlightedCode, HighlightedLine, Highlighter, LineRenderable, Renderable,
};
pub use crate::region::Region;
pub use crate::rule::Rule;
pub use crate::scope::render_scope;
pub use crate::screen::Screen;
pub use crate::segment::Segment;
pub use crate::spinner::Spinner;
pub use crate::status::{LiveStatus, Status};
pub use crate::style::{Meta, MetaValue, Style, StyleType};
pub use crate::styled::Styled;
#[cfg(feature = "code")]
pub use crate::syntax::Syntax;
#[cfg(feature = "syntax")]
pub use crate::syntax::SyntectHighlighter;
pub use crate::table::{Cell, ColumnOptions, Table};
pub use crate::terminal_theme::{
    DEFAULT_TERMINAL_THEME, DIMMED_MONOKAI, MONOKAI, NIGHT_OWLISH, SVG_EXPORT_THEME, TerminalTheme,
};
pub use crate::text::Text;
pub use crate::theme::Theme;
pub use crate::tree::Tree;

/// The README's example, compiled and run as a doctest (#967 D7).
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
