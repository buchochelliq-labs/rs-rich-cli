//! # rich-ext
//!
//! Extensions layered on top of the faithful [`rich`] core, plus the internal
//! plugin registry. **Anything that is not a faithful port of upstream `rich`
//! belongs here**, so the core stays a clean, easily-synced mirror.
//!
//! This crate carries its own independent SemVer (it does not track any upstream
//! version). See [`AGENTS.md`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-ext-v0.1.0/AGENTS.md) → Versioning and [`docs/PLUGINS.md`](https://buchochelliq-labs.github.io/rs-rich-cli/PLUGINS/).
//!
//! ## Modules
//!
//! - Errors and logs: [`diagnostic`], [`dashboard`], [`stacktrace`],
//!   [`hyperlink`], [`log_handler`] (`RichHandler`, `SpanView`), [`adapters`]
//!   (`EventSink`; `LogAdapter` and `EventLayer` with the `log` / `tracing`
//!   features), [`event`], [`log_stream`] (log records parsed, filtered,
//!   collapsed and grouped, and [`ChannelSink`](log_stream::ChannelSink)).
//! - Data and authoring: `data` and `schema` (JSON Schema trees and diffs,
//!   and the format-neutral schema model), behind the `data` feature, and
//!   `deps` (Cargo dependency trees and supply-chain reports), behind its
//!   own `deps` feature;
//!   [`derive`](mod@derive), the macros (`rich_table!`, `rich_dbg!`, …; the
//!   `macros` feature re-exports rs-rich-macros: `richf!`, `markup!`,
//!   `style!`, `theme_key!`, `#[derive(RichRecord)]`,
//!   `#[derive(Inspectable)]` and `#[inspect]`, and adds the print macros),
//!   [`stdio`] (the print helpers they call),
//!   [`inspect`](mod@inspect) (`rich.inspect` from `#[derive(Inspectable)]`), [`cli_doc`]
//!   (`clap` feature for `clap::Command`).
//! - Diffs and testing: [`diff`], `testing` (render snapshots and the
//!   highlighter conformance kit; `testing` feature) and `qa` (QA tooling
//!   and `diff::assert`; `qa` feature, which turns on `testing`).
//! - Terminals: [`capabilities`], [`fidelity`], [`a11y`], [`target`],
//!   [`ansi_explain`], [`sanitize`], [`encoding`], [`clipboard`] (OSC 52).
//! - Workflows: [`workflow`], [`transfer`], [`countdown`], [`notify`],
//!   [`cancel`], [`table`], [`badge`], [`size_bar`], [`format`](mod@format), [`redact`]
//!   (experimental).
//! - Charts: [`chart`] (sparklines, bars, histograms, line and scatter plots,
//!   gauges, heatmaps, status matrices, KPI cards and timelines; ratatui's
//!   chart, canvas with a world map, and gauges).
//! - Colour: [`palette`] (Tailwind's and Material's palettes; HSL, HSV,
//!   Okhsv and Oklab colours, blends and gradients).
//! - Inspectors: [`source_view`], [`hex`], [`unicode_inspect`],
//!   [`env_inspect`].
//! - Documents: `document` (Org, AsciiDoc and man pages beside Markdown and
//!   `rst`, with format detection; `syntax` feature).
//! - Layout and live output: [`layout`], [`live`], [`surface`] (positioned
//!   drawing that writes only what changed).
//! - Pipelines: [`transform`], and `data::transform` (`jsonpath` feature).
//!
//! The user guide (<https://buchochelliq-labs.github.io/rs-rich-cli/guide/ext/>)
//! covers each module with compiled examples.
//!
//! ```
//! use rich::{Console, ColorSystem};
//! use rich_ext::ConsoleExt;
//!
//! let mut console = Console::builder()
//!     .force_terminal(true)
//!     .color_system(Some(ColorSystem::Truecolor))
//!     .build();
//! console.install_extensions(); // registers the number highlighter, etc.
//! let out = console.render_str_to_string("count=7");
//! assert!(out.contains("\x1b[1;36m7\x1b[0m"));
//! ```
//!
//! ## Features
//!
//! | feature | adds | pulls in |
//! |---|---|---|
//! | `syntax` (default) | core's syntect `Syntax`; `document`, the `syntect` registry entry, the `syntax` warm-up and the highlighter conformance kit | `code`, syntect (through rs-rich) |
//! | `markdown` (default) | core's `Markdown`; `cli_doc::markdown_view` | `code`, pulldown-cmark (through rs-rich) |
//! | `code` | core's syntect-free code blocks; `rst` | nothing |
//! | `syntax-cache` | `syntax_cache::CachingSyntectHighlighter` | `syntax`, syntect |
//! | `json-escape-safe` | `json::EscapeSafeJson` | nothing |
//! | `sql` | `sql::SqlHighlighter`, a SQL highlighter without syntect | `code` |
//! | `macros` | the rs-rich-macros macros and derives, re-exported, and the print macros | rs-rich-macros |
//! | `anyhow` | `Diagnostic::from_anyhow` | anyhow |
//! | `log` | `adapters::LogAdapter` | log |
//! | `tracing` | `adapters::EventLayer` | tracing, tracing-subscriber |
//! | `clap` | `cli_doc::clap`, the clap adapter | clap |
//! | `serde` | `Serialize` on the capability, fidelity and graphics reports, accessibility findings, ANSI explanations and redaction previews | serde |
//! | `data` | `data` (structured data: the model, views, JSON, INI and dotenv) and `schema` | serde, serde_json |
//! | `deps` | `deps` (Cargo dependency trees and supply-chain reports) | `data` |
//! | `jsonpath` | the JSONPath backend of `data::select`, and `data::transform` | `data` |
//! | `yaml` | YAML in `data` | `data`, saphyr-parser |
//! | `toml` | TOML in `data` | `data`, toml |
//! | `xml` | XML in `data` | `data`, quick-xml |
//! | `testing` | `testing`: render snapshots and the highlighter conformance kit | serde, serde_json |
//! | `qa` | `qa` (the tooling behind `rich qa`) and `diff::assert` | `testing` |
//! | `test-report` | `diff::test_report`: JUnit XML and libtest JSON results | serde, serde_json, quick-xml |
//! | `dylib-plugins` | loading native plugins in `plugin_loading` | libloading |
//! | `wasm-plugins` | loading sandboxed WASM plugins in `plugin_loading` | wasmi, wasmparser |
//! | `local-socket` | `local_socket`, a socket private to one user | nothing |
//! | `qr` | `qr::QrCode` | qrcodegen |
//!
//! `testing`, `qa` and `test-report` derive `Serialize` and `Deserialize` on
//! their own types whether or not `serde` is on. A build without the defaults
//! (`default-features = false`) has no syntect and no pulldown-cmark.
//!
//! ## One path per item
//!
//! Each public item has one path: where a module re-exports
//! everything a submodule has, the submodule is private; otherwise the
//! module does not re-export it. The exceptions are the root's entry
//! points, whose root path is the canonical one: [`ConsoleExt`],
//! [`ExtensionRegistry`] and [`install_defaults`] (also in [`registry`]),
//! [`Inspect`], [`inspect()`] and [`Inspectable`] (also in
//! [`inspect`](mod@inspect)), [`RichRecord`] (also in
//! [`derive`](mod@derive)), [`RichHandler`] (also in [`log_handler`]),
//! [`extended_theme`] (also in [`theme`]), [`Traceback`] and
//! [`NumberHighlighter`].
//!
//! ## Enums
//!
//! A public enum is `#[non_exhaustive]` unless its set of variants is
//! complete by definition: a new format, kind, status or rule is then a
//! minor release, and a `match` outside this crate needs a `_` arm. These
//! stay exhaustive, and a new variant in one of them is a major release:
//!
//! - directions, sides and alignments: `chart::Orientation`,
//!   `chart::Direction`, `layout::Axis`, `layout::Alignment`,
//!   `document::model::Align`, `diff::Side`, `transfer::Direction`;
//! - complete sets: `diff::git::LineKind`, `diff::engine::Op`, `diff::Pick`,
//!   the two `ChangeKind`s (`data::ChangeKind`, `schema::ChangeKind`),
//!   `table::sort::Order`, `table::rules::ColumnRef`, `data::PathSegment`,
//!   `schema::Composition`, `document::model::Checkbox`, `dsp::Edge`,
//!   `workflow::Stream`, `countdown::WaitOutcome`, `ansi_explain::Terminator`,
//!   `size_bar::Units`, `inspect::Shape`, `qr::ErrorCorrection` (QR's four
//!   levels), `capabilities::ColorDepth`, `rst::Node`,
//!   `log_stream::Assembled` and `document::NameMatch`;
//! - the event model's `event::Message`, `event::SpanEvent` and
//!   `event::Severity`;
//! - the three dynamic values, `event::Value`, `data::Value` and
//!   `table::Value`, matched as `serde_json::Value` is.
//!
//! ## Structs and setters
//!
//! An options or input struct is `#[non_exhaustive]`: start from its
//! `Default` or constructor and chain by-value setters named after the
//! fields they set (`Overrides::default().width(Some(60))`); its fields stay
//! readable. A record this crate produces is `#[non_exhaustive]` with
//! readable fields. Plain data that is complete by definition (`surface::Rect`,
//! `data::Position`, …) keeps public fields. Where a getter already has the
//! field's name (`schema::Field::description()`), its setter keeps the
//! `with_` prefix (`with_description`).
//!
//! ## The crates whose majors are this crate's
//!
//! rs-rich-ext's public API names types of three crates of this
//! repository, so a major release of any of them is a major release of
//! rs-rich-ext:
//!
//! - **rs-rich**: its types are everywhere in this API (`Console`,
//!   `Renderable`, `Text`, `Style`, `Table`, …). rs-rich is not re-exported
//!   (there is no `rich_ext::rich`; `__private` below is not API): depend on
//!   the rs-rich version rs-rich-ext requires.
//! - **rs-rich-plugin-api**: re-exported whole as [`plugin`], and its
//!   `environment` module as [`environment`], and named in
//!   [`ExtensionRegistry`]'s signatures.
//! - **rs-rich-macros**: required at exactly one version (`=`), its macros
//!   re-exported at the root with the `macros` feature; a change to them
//!   ships as an rs-rich-ext release.
//!
//! ## Third-party types in the API
//!
//! Some features put another crate's types in this API. Each follows that
//! crate's major version: an incompatible major of any of them is a major
//! release of rs-rich-ext, and [tests/dependencies.rs](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-ext-v0.1.0/crates/rich-ext/tests/dependencies.rs) pins the list.
//!
//! | feature | types | follows |
//! |---|---|---|
//! | `anyhow` | `anyhow::Error` (`Diagnostic::from_anyhow`) | anyhow 1 |
//! | `clap` | `clap::{Command, ArgMatches, Error}` (`cli_doc`'s clap adapter) | clap 4 |
//! | `log` | `log::{Log, LevelFilter, Metadata, Record}` (`LogAdapter`) | log 0.4 |
//! | `tracing` | `tracing_subscriber::{Layer, layer::Context, registry::LookupSpan}` and `tracing_core::{Event, Subscriber, span::*}` (`EventLayer`) | tracing-subscriber 0.3, tracing 0.1 |
//! | `data`, `deps`, `testing`, `test-report` | `serde_json::Value` (the parsers and reports that read JSON) | serde_json 1 |
//! | `toml` | `toml::Value` (`StyleRules::from_toml_value`) | toml 1 |
//! | `serde`, `data`, `testing`, `test-report` | `serde::{Serialize, Deserialize}` on the reports and records, and the `data` serde helpers | serde 1 |
//!
//! No other dependency is public. If one of the 0.x crates (log,
//! tracing, tracing-subscriber) makes a breaking release, the new version
//! can be added beside the old under a feature of its own, which is a minor
//! release.
//!
//! ## Serialized forms
//!
//! What a type writes through serde (with the `serde` feature, or always
//! for `testing`, `test-report` and `qa`'s records) is part of the promise
//! within a major release: field names and enum tags do not change, and new
//! fields may appear, so a reader should ignore fields it does not know.
//! `testing::RenderSnapshot`, a file format on disk, changes only through
//! its `schema_version`, and every earlier schema keeps reading back.
//!
//! ## Hidden items
//!
//! `#[doc(hidden)]` items, `__private` among them, are what macros expand
//! to: rs-rich-macros's expansions reach core through `rich_ext::__private`
//! so that a user needs no direct rs-rich dependency, and `rich_dbg!` builds
//! its line with `__private::dbg_line`. They are outside the
//! SemVer promise and may change in any release; do not name them. The
//! public items the expansions build on, such as [`derive::Field`]'s
//! constructor and setters and [`inspect`](mod@inspect)'s `const fn`
//! builders, are inside it.

// Every public item is documented (#952 item 23).
#![deny(missing_docs)]
#![deny(missing_debug_implementations)]
// docs.rs shows which feature each gated item needs.
#![cfg_attr(docsrs, feature(doc_cfg))]
// A builder method that returns `Self` is `#[must_use]`: dropping its
// result drops the value (CONTRIBUTING.md, "API conventions").
#![warn(clippy::return_self_not_must_use)]

// An opaque error that carries a message: `message()`, `Display` (the
// message) and `Error`, built with `new` at the visibility given (#952
// item 22: the errors that were a `String`).
macro_rules! message_error {
    ($(#[$attr:meta])* $name:ident, $new_vis:vis) => {
        $(#[$attr])*
        #[derive(Clone, Debug, PartialEq, Eq)]
        pub struct $name(String);

        impl $name {
            /// An error saying `message`.
            #[allow(dead_code)]
            $new_vis fn new(message: impl Into<String>) -> Self {
                $name(message.into())
            }

            /// What went wrong, as [`Display`](std::fmt::Display) writes it.
            pub fn message(&self) -> &str {
                &self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl std::error::Error for $name {}
    };
}

pub mod a11y;
pub mod ansi_explain;
pub mod badge;
pub mod cancel;
pub mod capabilities;
pub mod chart;
pub mod clipboard;
// Rendered lines or a screen selection as Markdown, HTML or text (#370).
pub mod copy_as;
// Documentation formats (Markdown, reStructuredText, Org, AsciiDoc, man).
#[cfg(feature = "syntax")]
#[cfg_attr(docsrs, doc(cfg(feature = "syntax")))]
pub mod document;
// FFT, Hann window and spectrum.
pub mod dsp;
pub mod encoding;
pub mod env_inspect;
// The render environment: defined in the plugin contract (so plugin crates
// read it without depending on ext), re-exported here unchanged.
pub use rich_plugin_api::environment;
pub mod fidelity;
pub mod format;
pub mod frame;
// Text coloured along a gradient of two or more colours.
pub mod gradient;
pub mod graphics;
pub mod hex;
mod highlighter;
#[cfg(feature = "json-escape-safe")]
#[cfg_attr(docsrs, doc(cfg(feature = "json-escape-safe")))]
pub mod json;
#[cfg(all(feature = "local-socket", any(unix, windows)))]
#[cfg_attr(docsrs, doc(cfg(all(feature = "local-socket", any(unix, windows)))))]
pub mod local_socket;
pub mod markdown_export;
pub mod palette;
pub mod plugin_loading;
// QR codes drawn with half blocks.
#[cfg(feature = "qr")]
#[cfg_attr(docsrs, doc(cfg(feature = "qr")))]
pub mod qr;
pub mod redact;
pub mod registry;
#[cfg(feature = "code")]
#[cfg_attr(docsrs, doc(cfg(feature = "code")))]
pub mod rst;
pub mod sanitize;
pub mod size_bar;
pub mod source_view;
// A pure-Rust SQL highlighter (no syntect), with Jinja blocks for dbt.
#[cfg(feature = "sql")]
#[cfg_attr(docsrs, doc(cfg(feature = "sql")))]
pub mod sql;
pub mod surface;
// Warming up syntax highlighting on a worker thread.
#[cfg(feature = "syntax")]
#[cfg_attr(docsrs, doc(cfg(feature = "syntax")))]
pub mod syntax;
#[cfg(feature = "syntax-cache")]
#[cfg_attr(docsrs, doc(cfg(feature = "syntax-cache")))]
pub mod syntax_cache;
pub mod table;
pub mod target;
pub mod theme;
pub mod transform;
pub mod unicode_inspect;
pub mod workflow;

pub use highlighter::NumberHighlighter;
pub use registry::{ExtensionRegistry, install_defaults};
/// The plugin contract, re-exported so a host needs only `rich_ext`.
pub use rich_plugin_api as plugin;
pub use theme::extended_theme;

use rich::Console;

/// Ergonomic extension methods on the core [`Console`].
///
/// Defined here (not in core) so the core remains free of our additions.
///
/// This trait is sealed: only rs-rich-ext implements it (on core's
/// `Console`), so methods can be added to it without a breaking change.
pub trait ConsoleExt: sealed::Sealed {
    /// Install this crate's default extensions onto the console.
    fn install_extensions(&mut self) -> &mut Self;
}

// The extension traits on core's types (`ConsoleExt`, `table::{OwnedTableRows,
// PlainRows, PlainTree}`) are sealed: only this crate implements them.
mod sealed {
    pub trait Sealed {}
    impl Sealed for rich::Console {}
    impl Sealed for rich::Table {}
    impl Sealed for rich::Tree {}
}

impl ConsoleExt for Console {
    fn install_extensions(&mut self) -> &mut Self {
        install_defaults(self);
        self
    }
}

#[cfg(feature = "testing")]
pub mod testing;

// QA tooling: screenshots, stress, lint, explain, profile, fuzz, matrix,
// bench. Its own feature since 0.1.0 (#952 item 4).
#[cfg(feature = "qa")]
#[cfg_attr(docsrs, doc(cfg(feature = "qa")))]
pub mod qa;

pub mod layout;

// The macros' expansions name this crate as `::rich_ext`, the name a
// dependent has for it (#951 item 4); this makes the path resolve inside the
// crate too.
extern crate self as rich_ext;

pub mod event;

pub mod diagnostic;

pub mod dashboard;

pub mod derive;
// The trait beside its derive (`macros`), as with `Inspectable` below: one
// `use rich_ext::RichRecord` brings both (#951 item 13).
pub use derive::RichRecord;

mod macros;
// Printing renderables to stdout and stderr: what the print macros call.
pub mod stdio;

#[cfg(feature = "macros")]
#[cfg_attr(docsrs, doc(cfg(feature = "macros")))]
pub use rich_macros::{RichRecord, markup, richf, style, theme_key};

// `rich.inspect` from compile-time data (#796): the report is always here;
// `#[derive(Inspectable)]` and `#[inspect]` on impl blocks need `macros`.
pub mod inspect;
pub use inspect::{Inspect, Inspectable, inspect};
#[cfg(feature = "macros")]
#[cfg_attr(docsrs, doc(cfg(feature = "macros")))]
pub use rich_macros::{Inspectable, inspect};

/// The README's examples, compiled and run as doctests (#967 D7). The
/// second is `data`'s.
#[cfg(all(doctest, feature = "data"))]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;

/// Paths the macros expand to. Not a public API.
#[doc(hidden)]
pub mod __private {
    pub use rich;

    /// The line `rich_dbg!` prints: a dim location, the expression, and the
    /// value through `Pretty`.
    pub fn dbg_line(
        file: &str,
        line: u32,
        column: u32,
        expression: &str,
        value: &dyn std::fmt::Debug,
    ) -> rich::Text {
        use rich::Highlighter;
        let mut text = rich::Text::styled(format!("[{file}:{line}:{column}] "), "dim");
        text.append(expression, Some("bold".into()));
        text.append(" = ", None);
        let mut rendered = rich::Text::new(format!("{value:#?}"));
        rich::ReprHighlighter::new().highlight(&mut rendered);
        text.append_text(&rendered)
    }
}

pub mod hyperlink;

pub mod stacktrace;

// Rust errors as a panel with their `Caused by:` chain (DIVERGENCES §19).
mod traceback;
pub use traceback::Traceback;

pub mod log_handler;
pub use log_handler::RichHandler;

// Log streams: parsing, filtering, collapsing and grouping records (#724).
pub mod log_stream;

// `EventSink` always; `LogAdapter` and `EventLayer` behind `log` and `tracing`.
pub mod adapters;

pub mod live;

#[cfg(feature = "data")]
#[cfg_attr(docsrs, doc(cfg(feature = "data")))]
pub mod data;

// Real sources drawn as trees: Cargo dependency graphs (their own feature,
// #952 item 2) and JSON Schemas.
#[cfg(feature = "deps")]
#[cfg_attr(docsrs, doc(cfg(feature = "deps")))]
pub mod deps;
#[cfg(feature = "data")]
#[cfg_attr(docsrs, doc(cfg(feature = "data")))]
pub mod schema;

// CLI authoring: help, errors, completions, docs, config reference and
// precedence from one command description.
pub mod cli_doc;

// Diffs: engine, views, source/patch renderers, test reports and assertions.
pub mod diff;

// Transfers, retry/rate-limit countdowns and transient notifications.
pub mod countdown;
pub mod notify;
pub mod transfer;
