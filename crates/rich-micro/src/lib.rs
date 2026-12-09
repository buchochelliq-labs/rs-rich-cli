//! Micro assets for rs-rich (#565): emoji-sized inline images and
//! animations, written `Deploying :micro:rocket:`.
//!
//! **Guide:** [the guide's micro assets
//! section](https://buchochelliq-labs.github.io/rs-rich-cli/guide/micro/) on
//! the rs-rich site shows it in use; these pages are the API reference.
//!
//! Not a port of anything upstream: an rs-rich addition, outside core. Core
//! is unchanged: `:micro:name:` is not an emoji code, so it passes through
//! core untouched, and every seam here goes through core's public API (style
//! metadata, [`Renderable`](rich::Renderable)) or rs-rich-ext's.
//!
//! - [`MicroAsset`]: a name, a kind, a size in cells (2×1 by default, up
//!   to 4×2: 1 to 4 columns, 1 or 2 rows), images, mandatory alt text, an
//!   emoji or text fallback, and where it came from.
//! - [`package`]: `.richmicro` packages and packs, read under hard
//!   [`PackageLimits`].
//! - [`MicroRegistry`]: built-in < user < trusted project < inline, with
//!   aliases, collisions and [`explain`](MicroRegistry::explain)
//!   ([Registry](#registry)).
//! - `:micro:name:` in markup and text, and in Markdown
//!   ([`PreparedMarkup`], [`PreparedMarkdown`]); [`MicroExt`] and
//!   [`MicroAssetRef`] in code ([Markup](#markup)).
//! - The placeholder representation, and the [`MicroRenderer`] seam that
//!   terminal graphics plug into ([Placeholders and
//!   renderers](#placeholders-and-renderers)).
//! - Assets two rows high (a 2×2 icon, a 3×2 animation): [`MicroRows`]
//!   reserves the row below the line each one sits on, in wrapped text,
//!   table cells and panels ([Two-row assets](#two-row-assets)).
//! - Drawing on a terminal: [`select`] picks Kitty, iTerm2, Sixel,
//!   half-blocks or the text fallback, and [`MicroGraphics`] draws with it,
//!   in printed output and through the graphics side channel of
//!   `rich-ext`'s live regions and the interactive painter ([Drawing on a
//!   terminal](#drawing-on-a-terminal)).
//! - [`cache`]: decoded images fitted to their cells, cached in memory and
//!   on disk.
//! - [`pipeline`]: any picture or animation to an asset's images: fitted,
//!   adjusted, sharpened, with its transparency decided; [`create`] writes
//!   the package.
//! - [`builtin`]: the built-in library (status, dev and fun sets), drawn for
//!   this project; [`MicroRegistry::builtin`] loads it.
//!
//! Each type has one path: the crate root, or the module it belongs to for
//! [`package`], [`pipeline`], [`create`], [`cache`] and [`builtin`], which
//! are namespaces for their own functions, constants and types.
//!
//! ```
//! use rich::Console;
//! use rich_micro::{render_markup, FallbackPreference, Layer, MicroAsset, MicroRegistry};
//!
//! let mut registry = MicroRegistry::new();
//! registry.add(Layer::Inline, MicroAsset::new("ship", "rocket")?.with_emoji("🚀")?)?;
//! let console = Console::builder().width(40).build();
//! let (text, diagnostics) =
//!     render_markup(&console, "Deploying :micro:ship: :fire:", &registry, FallbackPreference::Emoji);
//! assert_eq!(text.plain(), "Deploying 🚀 🔥");
//! assert!(diagnostics.is_empty());
//! # Ok::<(), rich_micro::MicroError>(())
//! ```

//!
//! # Environment
//!
//! The variables rs-rich-micro reads. Their names and the meaning of their
//! values hold for 1.x; new values are added in minor releases, and a value
//! it does not know is ignored with a warning ([`Selection::warning`]).
//!
//! | variable | read by | what |
//! |---|---|---|
//! | `RICH_MICRO` | [`select`] | `kitty`, `iterm`, `sixel`, `blocks` or `text`: the drawing mode, where the terminal can show it |
//! | `RICH_CACHE_DIR` | [`cache::user_cache_dir`] | the disk cache's root (`micro/` in it) |
//! | `XDG_CACHE_HOME` | [`cache::user_cache_dir`] | the disk cache under `rich/micro/`, when absolute (a relative value is ignored) |
//! | `LOCALAPPDATA` | [`cache::user_cache_dir`] | the disk cache on Windows |
//! | `XDG_CONFIG_HOME` | [`MicroRoots::user_dir_from_env`] | the user layer, `rich/micro/` in it, when absolute (a relative value is ignored); the `rich` CLI's config file moves with it |
//! | `HOME`, else `USERPROFILE` | [`MicroRoots::user_dir_from_env`], [`cache::user_cache_dir`] | the user layer, `.config/rich/micro/`, and the disk cache's default |
//!
//! `RICH_A11Y=reduced-motion` and `RICH_ANIMATION=0` show still frames, and
//! [`select`] reads rs-rich-ext's terminal detection
//! ([`GraphicsEnvironment`](rich_ext::graphics::GraphicsEnvironment)) and the
//! variables it reads.
//!
//! The layers are, lowest precedence first: built-in, user, project (only
//! when the caller says the project is trusted), inline. That order and the
//! trust rule are promised for 1.x.
//!
//! # Dependencies and SemVer
//!
//! Its public dependencies are rs-rich, rs-rich-ext, rs-rich-plugin-api and
//! rs-rich-art, whose types appear in its API: a major release of any of
//! them is a major release of rs-rich-micro, and a major release of
//! rs-rich-micro is one of rs-rich-interact's and rs-rich-intuituive's
//! `micro` features. Everything else (`image` for pixel work, `serde_json`,
//! `pulldown-cmark`, `zip`, `flate2`, `sha2`, `libc`) is private:
//! [`PackageSpec::manifest`](create::PackageSpec::manifest) gives the
//! manifest's bytes. [`tests/dependencies.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-micro-v0.1.0/crates/rich-micro/tests/dependencies.rs) keeps the list. It turns on
//! rs-rich-art's `image`, `image-interop`, `animation`, `sixel`, `kitty` and
//! `iterm` features, which Cargo adds to a program's own rs-rich-art.
//!
//! # Features
//!
//! None. A `create` feature (the pipeline and the writer) was considered and
//! not added: rs-rich-intuituive's sprites, rs-rich-py and the `rich` CLI all
//! use the pipeline, so it would be on for every dependent. A default-on
//! feature can be added later without a breaking change.
//!
//! # Types and traits
//!
//! Every public type is `Send + Sync` (`MicroView<R>`, `MarkdownView<R>` and
//! `MicroRows<R>` when `R` is), and [`tests/auto_traits.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-micro-v0.1.0/crates/rich-micro/tests/auto_traits.rs) keeps it so.
//! Every enum is `#[non_exhaustive]`: a `match` needs a `_` arm. Option
//! structs ([`PackageLimits`], [`MicroRoots`],
//! [`Pipeline`](pipeline::Pipeline), [`FallbackRenderer`]) have `Default` and
//! setters named after their fields; records the crate makes (the load
//! report, [`Origin`], [`Variants`], [`MarkupDiagnostic`], [`Selection`],
//! [`MicroPlacement`]) have readable fields and are not built outside it.
//! [`MicroError`] holds typed payloads, with the I/O and decode errors as its
//! [`source`](std::error::Error::source). [`MicroExt`] is sealed;
//! [`MicroRenderer`] is open, and a method added to it later has a default
//! body.
//!
//! # Format
//!
//! A package is a directory or a zip archive holding a `manifest.json`, a
//! still image and optionally an animation or a frame sequence; a pack holds
//! a `pack.json` listing its packages ([`package`]). A reader reads the
//! schemas in [`SCHEMA_VERSIONS`](package::SCHEMA_VERSIONS); within a
//! schema it ignores the keys it does not know, reporting them
//! ([`LoadWarningKind::IgnoredKeys`]), and refuses only the package whose
//! known key holds a value it does not know
//! ([`MicroError::NeedsNewerReader`]). `frames` gives its still images no
//! times. What 1.x promises about the format is written down in
//! [`docs/formats/richmicro.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/richmicro/),
//! with fixtures that must load in every 1.x release.
//!
//! # Limits
//!
//! Packages are untrusted input, read under [`PackageLimits`]; every bound
//! and its default is listed there and in the format page. A package within
//! the 1.0 defaults loads under every 1.x default: limits only grow in a
//! minor release. Drawing decodes under [`PackageLimits::decode_limits`],
//! never more than loading allowed.
//!
//! # In-process protocol
//!
//! [`MICRO_META_KEY`] (`"rich.micro"`), the placeholder's metadata value,
//! [`PAD_CELL`] and the private-use stand-ins of the markup pre-pass are how
//! this crate finds its assets in rendered output, within one process. They
//! are not persisted, and are outside the format promise: a later release
//! may change them.
//!
//! # Registry
//!
//! The layered registry (#567, #583).
//!
//! Four layers, in ascending precedence: built-in < user
//! (`~/.config/rich/micro/`) < trusted project (`.rich/micro/`) < inline (added
//! in code). A name resolves to the highest layer that has it, as an asset or
//! as an alias; an alias resolves only within its own layer. Within a layer,
//! packages load in file-name order and the first to claim a name keeps it;
//! every later claim is reported as a [`Collision`]. A project's assets load
//! only when the caller says the project is trusted, under the same rule as
//! project config: a cloned repository cannot restyle `success` or put images
//! in your terminal.
//!
//! [`MicroRegistry::explain`] shows how a name resolved, reusing
//! `rich_ext::cli_doc::Precedence`.
//!
//! # Markup
//!
//! `:micro:name:` markup (#569, #570).
//!
//! `:micro:name:` is the one syntax (`[micro=…]` would collide with core's
//! markup tags).
//!
//! ## The grammar (a 1.x promise)
//!
//! - A token is [`TOKEN_PREFIX`] (`:micro:`), a NAME, and `:`. A NAME is one
//!   or more segments of `a`–`z`, `0`–`9`, `_` and `-`, joined by `/`, at
//!   most 128 bytes ([`is_valid_name`]).
//! - **Escapes follow core's rule for `\[`:** an odd run of backslashes
//!   before `:micro:` escapes it (one backslash is dropped and the rest
//!   stays literal: `\:micro:ok:` is `:micro:ok:`, `\\\:micro:ok:` is
//!   `\\:micro:ok:`); an even run is just backslashes, and the token is
//!   real (`\\:micro:ok:` is `\\` and the asset).
//! - A well-formed token naming no known asset stays literal and is
//!   reported as a [`MarkupDiagnostic`] ([`MarkupDiagnosticKind::UnknownAsset`]);
//!   `:micro:` followed by anything that is not `NAME:` stays literal as
//!   [`MarkupDiagnosticKind::Malformed`]. A later minor release may give meaning
//!   to such a form (`:micro:name@2x:`): that changes only output that was
//!   already reported. The diagnostics' wording is not part of the promise.
//! - Before parsing, text inside a core markup tag (`[link=…]`) is left
//!   alone, and in Markdown, code spans and code blocks are.
//! - Characters U+100000–U+10FFFD are reserved for the stand-ins of the
//!   pre-parse path: input that already holds them is left for the
//!   after-parse path and reported as [`MarkupDiagnosticKind::Reserved`].
//!
//! Two ways in:
//!
//! - **Before parsing** ([`PreparedMarkup`], [`render_markup`],
//!   [`markup_text`]): tokens are swapped for private-use stand-ins, core
//!   parses the rest (markup tags, `:emoji:` codes), and the stand-ins become
//!   placeholders. This is the robust path: `:micro:rocket::fire:` gets both,
//!   and core's emoji pass never sees a micro token.
//! - **After parsing** ([`expand`], [`MicroTransform`], `MicroExt`): tokens in
//!   a [`Text`](rich::Text)'s plain string are replaced. Use it for text that was never
//!   markup, or in a transform pipeline. Core's emoji pass leaves
//!   `:micro:name:` alone, but it consumes the colons it scans, so a
//!   `:code:` written directly after a token (`:micro:rocket::fire:`) is not
//!   an emoji on this path.
//!
//! # Placeholders and renderers
//!
//! Placeholder cells and the renderer seam (#577, #578).
//!
//! ## The placeholder representation
//!
//! An asset in a [`Text`](rich::Text) is **exactly `cols` cells of ordinary text**, under
//! a span whose style carries [`MICRO_META_KEY`] in its metadata (the way
//! core's regions tag segments with `rich.region`). Its value is a list:
//! `[name, cols, rows, id]`, where `id` is unique per occurrence, so two
//! adjacent copies of one asset stay distinguishable (see [`MicroMeta`]).
//!
//! That is the asset's first row. An asset two rows high (#711) also has a
//! second row, which [`MicroRows`] reserves below the line
//! after layout: [`PAD_CELL`] blanks at the same columns, tagged
//! `[name, cols, rows, id, 1]`, the fifth item being the row.
//!
//! The cells hold the asset's **fallback**: its emoji, or its text, padded to
//! `cols` with [`PAD_CELL`] (U+2800, a blank that is not whitespace, so
//! wrapping never splits an asset); failing both, its alt text cut to fit.
//! Printed as is — to a pipe, a log, an export — that fallback is what
//! appears. Metadata never renders, so the bytes are plain text.
//!
//! Because the cells are ordinary text, every layout (measure, wrap, crop,
//! tables, panels) sizes an asset at exactly `cols`, whatever draws it.
//!
//! ## Drawing images
//!
//! A [`MicroRenderer`] turns one complete placement into segments that take
//! the same `cols` cells, for example a zero-width control escape followed
//! by placeholder cells. [`MicroView`] wraps any renderable, finds each
//! placement in its rendered segments, and offers it to its renderers in
//! order; the first answer of the right width wins, and without one the
//! fallback cells stay. A placement that was cut (cropped, or split across
//! lines) is never offered: its fallback stays. A two-row asset is offered
//! only when both its rows are there, the second directly below the first
//! at the same column; its rows are offered top first, and the first
//! renderer that draws both at the right width draws it. Otherwise its
//! fallback stays, so an image never spills onto a line that did not make
//! room for it. [`FallbackRenderer`] redraws the fallback; the terminal
//! protocols (Kitty, iTerm2, Sixel) and block cells plug in here through
//! [`MicroGraphics::renderer`].
//!
//! # Two-row assets
//!
//! Assets two rows high (#711): reserving their rows in any layout.
//!
//! A micro asset in a [`Text`](rich::Text) is always its **first row**: its
//! columns of placeholder cells, in the line it sits on, so it measures,
//! wraps and crops as one unbreakable word of exactly its width. An asset
//! two rows high (a 2×2 icon, a 3×2 animation) also needs the row below
//! that line, and core's layout knows nothing of it. [`MicroRows`] adds it:
//! it renders what it wraps, and after every line holding the first row of a
//! two-row asset it inserts a **reserved row**:
//!
//! - under each such asset, its second row: [`PAD_CELL`] blanks at the same
//!   columns, tagged with the asset's occurrence and row 1, so a
//!   [`MicroView`] can draw the image over both rows;
//! - everywhere else, blank: spaces under the text beside the asset (the
//!   text stays on the first row and never flows into the reserved row),
//!   keeping only the background colour of the cells above, and with no
//!   blanks after the last asset unless they have a background.
//!
//! So a two-row asset never overlaps the line below it: that line moves
//! down. The rule is the same at every width and in every container, and the
//! output depends only on the input, so the same input renders the same way
//! every time. [`MicroRows`] reports the extra row through its rendered
//! height, which is what tables and panels lay out by, so a table row or a
//! panel grows to hold it; its width is the inner renderable's.
//!
//! Wrap the [`Text`](rich::Text) that holds the asset (or a renderable that
//! lays out like text), not a table or panel around it: a reserved row is
//! blank across the whole line, borders included. A row already reserved is
//! never reserved again, so wrapping twice is harmless.
//! [`MicroAssetRef`] reserves its own rows.
//!
//! Where nothing reserves the rows (a bare `Text`, Markdown, a table or
//! panel title), a two-row asset shows its first row only, as its fallback:
//! the renderers draw an image over both rows only when both are there.
//!
//! # Drawing on a terminal
//!
//! Drawing micro assets on a terminal (#572–#577): choosing a protocol, and
//!
//! the renderers and graphics source for each.
//!
//! ## Choosing (#573)
//!
//! [`select`] picks one [`MicroMode`] per terminal, in this order: Kitty,
//! iTerm2, Sixel, half-blocks, then the emoji or text fallback. It reads
//! `rich-ext`'s [`GraphicsEnvironment`](rich_ext::graphics::GraphicsEnvironment) (the protocol found, and the cell
//! size in pixels) and honours `RICH_MICRO=kitty|iterm|sixel|blocks|text`.
//! Nothing is drawn that the terminal was not found (or said by the user)
//! to support, and output that is not a terminal (a pipe, a log, an export)
//! always gets the text fallback, whatever the override says.
//!
//! [`select`] reads rs-rich-ext's [`GraphicsEnvironment`](rich_ext::graphics::GraphicsEnvironment),
//! not rs-rich-plugin-api's `TargetCapabilities`, because only the former
//! carries a reason for each answer. Both come from rs-rich-ext's one
//! detector, so a console with a render environment and micro assets choose
//! the same protocol on the same terminal; a test runs both over rs-rich-ext's
//! shared detection table.
//!
//! ## Drawing
//!
//! [`MicroGraphics`] holds one terminal's drawing state: the selection, the
//! image cache, the Kitty ids it transmitted, and the animation clock.
//!
//! - For printing, [`MicroGraphics::renderer`] is a [`MicroRenderer`] for
//!   [`MicroView`]: Kitty placeholders (transmitting each image once per
//!   session), an iTerm2 or Sixel image drawn over blank cells with the
//!   cursor saved and restored, block cells, or the fallback.
//! - For `LiveCoordinator` and the interactive painter,
//!   [`MicroGraphics::source`] is a [`PlacementSource`](rich_ext::frame::PlacementSource): it swaps fallback
//!   cells for the mode's cells before a frame is built, and reports iTerm2
//!   and Sixel images (and Kitty uploads) as placements for the graphics side
//!   channel, so diffs stay exact.
//! - Every renderer checks [`Console::is_terminal`](rich::Console::is_terminal) at render time: an
//!   export or a capture keeps the fallback.
//!
//! ## Two rows (#711)
//!
//! An asset two rows high is drawn only when both its rows are in the
//! output, the second right below the first (see [Two-row assets](#two-row-assets)), and
//! always over both: Kitty prints row 0 of its Unicode placeholders on the
//! first row and row 1 on the second, for one image placed over `cols × 2`
//! cells; iTerm2 and Sixel draw one image of the whole cell box (Sixel's
//! `2 × cell height` pixels high) from the second row, once both rows' blank
//! cells are on the screen, moving the cursor up to the first row to draw
//! and back after; half-blocks draw two pixel rows per cell row, four for
//! the asset; and the fallback is the emoji or text on the first row with
//! blanks below. Animated two-row assets play as one-row ones do.
//!
//! ## Fallback (#577)
//!
//! Where no protocol draws, an asset shows its emoji or text; failing both,
//! a half-block rendering of its image at exactly its cells (when the
//! terminal has colour); failing that, its alt text. `RICH_MICRO=blocks`
//! puts the block rendering first.
//!
//! ## Animation (#572)
//!
//! Frames are resampled to the cell size, deduplicated and rate-limited
//! under the package's memory limits. Kitty (its frame protocol) and iTerm2
//! (an animated GIF) play them themselves; Sixel and blocks show the frame
//! the clock is on, like a spinner, whenever the view is redrawn, and the
//! source tells an event loop when the next frame is due.
//! `RICH_A11Y=reduced-motion` and `RICH_ANIMATION=0` show the still frame.
//!
//! ```
//! use std::sync::Arc;
//! use rich::Console;
//! use rich_art::graphics::CellPixels;
//! use rich_micro::{
//!     render_markup, FallbackPreference, Layer, MicroAsset, MicroGraphics, MicroMode,
//!     MicroRegistry, Selection,
//! };
//!
//! let mut registry = MicroRegistry::new();
//! registry.add(Layer::Inline, MicroAsset::new("ship", "rocket")?.with_emoji("🚀")?)?;
//! let registry = Arc::new(registry);
//!
//! // `MicroGraphics::detect` asks the process's terminal once (Kitty,
//! // iTerm2, Sixel, blocks or text); here the caller says it is Kitty.
//! let selection = Selection::forced(MicroMode::Kitty, CellPixels::new(8, 16));
//! let graphics = MicroGraphics::new(Arc::clone(&registry), selection);
//! assert_eq!(graphics.selection().mode, MicroMode::Kitty);
//!
//! // Output that is not a terminal keeps the fallback, whatever the mode.
//! let console = Console::builder().force_terminal(false).width(40).build();
//! let (text, _) =
//!     render_markup(&console, "Deploying :micro:ship:", &registry, FallbackPreference::Emoji);
//! let shown = console.capture(|c| c.print(&graphics.view(text)));
//! assert_eq!(shown, "Deploying 🚀\n");
//! # Ok::<(), rich_micro::MicroError>(())
//! ```

// A builder method that returns `Self` is `#[must_use]`: dropping its
// result drops the value (CONTRIBUTING.md, "API conventions").
#![deny(missing_docs)]
#![deny(missing_debug_implementations)]
#![warn(clippy::return_self_not_must_use)]

mod api;
pub mod builtin;
pub mod cache;
pub mod create;
mod error;
mod graphics;
mod image;
mod limits;
mod markup;
mod model;
mod name;
pub mod package;
pub mod pipeline;
mod registry;
mod render;
mod rows;
mod text;

pub use api::{MicroAssetRef, MicroExt, MicroPlugin};
pub use error::{ImageError, LimitKind, ManifestProblem, MicroError, UnsafePathReason};
pub use graphics::{MicroGraphics, MicroMode, Selection, select};
pub use limits::PackageLimits;
pub use markup::{
    MarkdownView, MarkupDiagnostic, MarkupDiagnosticKind, MicroTransform, PreparedMarkdown,
    PreparedMarkup, TOKEN_PREFIX, expand, markup_text, render_markup,
};
pub use model::{
    AssetKind, CellSize, Fallback, ImageFormat, ImageInfo, ImageRef, Layer, MAX_ALT_CHARS,
    MAX_COLS, MAX_ROWS, MicroAsset, Origin, PackageLocation, Variants,
};
pub use name::{MAX_NAME_LEN, is_valid_name};
pub use registry::{
    Collision, LoadReport, LoadWarning, LoadWarningKind, MicroRegistry, MicroRoots, Rejected,
};
pub use render::{
    FallbackPreference, FallbackRenderer, MICRO_META_KEY, MicroMeta, MicroPlacement, MicroRenderer,
    MicroView, PAD_CELL, fallback_cells, fallback_row, placeholder, rewrite,
};
pub use rows::{MicroRows, reserve_rows};

/// The README's examples, compiled and run as doctests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
