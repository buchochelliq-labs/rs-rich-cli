//! intuiTUIve: a reactive, retained terminal UI framework built on rs-rich.
//!
//! **Guide:** [the intuiTUIve
//! guide](https://buchochelliq-labs.github.io/rs-rich-cli/guide/intuituive/) on
//! the rs-rich site shows it in use; these pages are the API reference.
//!
//! You describe the screen once, as a tree of nodes, and keep your state in
//! [signals](signal). When a signal changes, the nodes that read it draw
//! again, and only the cells that changed are sent to the terminal. There
//! is no draw loop to write, no layout pass to call, and no "what changed"
//! to track.
//!
//! ```no_run
//! use intuituive::prelude::*;
//!
//! fn main() -> std::io::Result<()> {
//!     App::new(|| {
//!         let count = signal(0);
//!         column([
//!             text!("[b]Count:[/] {count}").panel("Counter"),
//!             label("[dim]+ adds one · q quits"),
//!         ])
//!         .on_key("+", move |_| count.update(|c| *c += 1))
//!         .on_key("q", |cx| cx.quit())
//!     })
//!     .run()
//! }
//! ```
//!
//! The same app without a terminal, as a test drives it:
//!
//! ```
//! use intuituive::prelude::*;
//!
//! let app = App::new(|| {
//!     let count = signal(0);
//!     column([
//!         text!("[b]Count:[/] {count}").panel("Counter"),
//!         label("[dim]+ adds one · q quits"),
//!     ])
//!     .on_key("+", move |_| count.update(|c| *c += 1))
//!     .on_key("q", |cx| cx.quit())
//! });
//! let screen = app.render_with(&["+", "+", "q"], 30, 6).unwrap();
//! assert!(screen.iter().any(|row| row.contains("Count: 2")), "{screen:?}");
//! ```
//!
//! - **Nodes** ([`text`](fn@text), [`label`], [`renderable`], [`column`](fn@column), [`row`],
//!   [`grid`], [`each`], [`switch`], [`Node::panel`]) are built once and
//!   kept. Any rich renderable is a node: a `Table`, `Markdown`, `Syntax`, a
//!   chart.
//! - **Layout** sizes children by [`Size`] (fixed, percentage, flexible or
//!   their content), within minimums and maximums, with gaps and padding.
//! - **State** is [`signal`]s and [`memo`]s. Reading one while drawing
//!   subscribes the node; writing one redraws exactly its readers.
//! - **Input**: [`Node::on_key`] bindings bubble from the focused node up;
//!   Tab moves the focus; [`Node::on_click`] gets clicks, routed by the
//!   layout the last frame kept.
//! - **Screens**: [`Ctx::push`], [`Ctx::modal`] and [`Ctx::pop`] keep a
//!   stack of screens, each with its own state and focus.
//! - **Background work**: [`spawn`], [`spawn_future`] and [`resource`] run
//!   slow work off the app's thread and write signals with the result; a
//!   [`Proxy`] lets any thread do the same.
//! - **Themes**: [`Theme`] styles the framework's parts and names styles
//!   for markup; [`Ctx::set_theme`] switches at run time.
//! - **Inline**: [`App::inline`] runs in a few rows below the prompt
//!   instead of the alternate screen.
//! - **Responsive**: [`Node::hide_below`] and a stylesheet's `@media`
//!   rules follow the terminal's size; [`viewport`] reads it.
//! - **The outside world**, behind off-by-default features (plugins: the
//!   core stays generic): `audio::pcm` reads raw PCM a buffer at a time,
//!   `audio::play` plays it at its rate and `audio::Capture::simulated`
//!   stands in for a sound card in tests (`pcm`), `audio::input` captures
//!   a sound card into a signal
//!   (`audio`, with PulseAudio sources under `pulse`),
//!   `audio::wav` reads and records WAV files (`wav`), `watch_path` wakes
//!   the app when files change (`watch`), `image` draws an image file
//!   in half blocks (`art`), `meter`, `sparkline`, `spectrogram` and
//!   `bar_spectrum` show levels and spectra (`viz`), and `files` has a
//!   file manager's components: Miller columns, file lists, previews,
//!   background file jobs and a streaming finder (`files`).
//! - **Generic building blocks**: [`miller_of`](miller::miller_of)
//!   (Miller columns over any [`MillerSource`](miller::MillerSource)
//!   tree), [`jobs`](fn@jobs) and [`jobs_panel`] (cancellable work with
//!   progress), [`fuzzy_list`](finder::fuzzy_list) and
//!   [`finder_of`](finder::finder_of) (a fuzzy list over any stream of
//!   items), [`preview_of`] (a value loaded off the app's thread for the
//!   current key), [`multi_select`](select::multi_select) (a selection by
//!   key with a visual range), [`list_search`](select::list_search) (find
//!   next and previous over a list), [`tab_set`](widgets::tab_set) (tabs'
//!   states with one active), [`facts`] (a description list), [`digits`] (big digits
//!   in any build), [`dial`] (a value on an arc), [`rating`] (a score
//!   in stars), [`carousel`] (a paged strip of items), and [`state`]'s files and [`FrecencyStore`](state::FrecencyStore) (an
//!   app's state between sessions). The core is generic only; the domain
//!   plugins above build on these.
//! - **Sprites and pixels**: [`sprite::stage`] draws [`sprite::Sprite`]s
//!   (cell art with transparent cells, animated on the app's clock) over a
//!   backdrop, with clicks, hovers and collisions by their cells;
//!   [`pixels::pixels`] is an RGBA framebuffer drawn in half blocks,
//!   quadrants or Braille, with blits, rectangles and lines. Plugins cut
//!   an image into sprites (`sprite_sheet`, behind `art`) and make
//!   rs-rich-micro's micro assets sprites (`micro_sprite`, behind `micro`).
//! - **Tests**: [`App::render_with`] and [`App::run_on`] with
//!   `rich-interact`'s headless driver run an app without a terminal;
//!   [`App::driver`] steps one, and [`assert_screen!`] compares its screen
//!   with a snapshot (see [`testing`]).
//!
//! The design, and how it compares with ratatui, is in
//! [`docs/design/intuituive.md`](https://buchochelliq-labs.github.io/rs-rich-cli/design/intuituive/).
//!
//! # Features
//!
//! | feature | default | what it adds | pulls in |
//! |---|---|---|---|
//! | `syntax` | yes | syntax highlighting in text areas, code and Markdown (rs-rich-ext's `syntax` and `markdown`, rs-rich-interact's `syntax`; the same name as theirs). The docs playground turns it off for wasm. | syntect |
//! | `termion` | | `App::run_with(BackendKind::Termion)`: selects rs-rich-interact's termion backend (Unix only); no termion type is in the API | termion |
//! | `termwiz` | | `App::run_with(BackendKind::Termwiz)`, likewise | termwiz |
//! | `vim` | | `Node::vim`: Vim's keys for text areas and inputs (rs-rich-interact's `vim`) | |
//! | `tracing` | | `log::tracing_layer`, `log::install_tracing`, `log::TracingFeed` and the log console (`log::install_console`) | tracing, tracing-subscriber |
//! | `art` | | `image`, `image_graphics`, `big_text`, `banner`, `sprite_sheet`: pictures in cells or a graphics protocol (rs-rich-art's types are public under it) | rs-rich-art |
//! | `micro` | | `micro_sprite`: rs-rich-micro's assets as sprites (its types public under it); turns on `art` | rs-rich-micro |
//! | `pcm` | | `audio`: raw PCM a buffer at a time, playback timing and a simulated capture; no dependency | |
//! | `audio` | | capture and playback on a sound card (`audio::input`, `audio::output`, `audio::devices`) | cpal, alsa-sys (Linux) |
//! | `pulse` | | `audio::Host::Pulse`: PulseAudio and PipeWire sources; turns on `audio` | cpal's PulseAudio client |
//! | `wav` | | `audio::wav`, `audio::wav_writer`, `audio::record` | hound |
//! | `viz` | | `meter`, `sparkline`, `spectrogram`, `bar_spectrum` and their `_with` forms, `Node::hold` | |
//! | `watch` | | `watch_path`: wake the app when files change | notify |
//! | `files` | | the `files` module: a file manager's components and the plumbing under them | chrono, libc, rustix (Unix), windows-sys (Windows) |
//! | `archive` | | `files::archive`: tar, tar.gz and zip previews and extraction; turns on `files` | zip, flate2 |
//! | `ratatui-layout` | | `Solver::Ratatui`, `Solver::RatatuiLegacy` and `widgets::cells`: rows laid out as ratatui-core 0.30 lays them out (its behaviour, followed in a minor) | kasuari |
//!
//! `pcm`, `audio`, `pulse`, `wav`, `viz`, `watch` and `files` are domain
//! plugins: the core stays generic. Names shared with other crates mean
//! the same there (`syntax`, `vim`, `tracing`, `micro`, `archive`, `art`).
//! Items behind a feature carry a badge on docs.rs.
//!
//! # Names
//!
//! Some names are also used by the crates an app imports beside this one,
//! and keep them: the crate path tells them apart. [`Theme`] (rs-rich's
//! `Theme` styles a console; rs-rich-interact's is `ComponentTheme`),
//! [`log::Log`], [`Status`], [`Size`], [`focus::Direction`], [`Level`],
//! [`Palette`] and [`Placement`]. Within the crate each name has one path
//! (`finder::ItemFeed`, `banner::BannerPlay` and `files::DirVisit` were
//! renamed in 0.1.0 so that none is shared).
//!
//! # Dependencies and SemVer
//!
//! rs-rich (re-exported whole as [`rich`], since an app needs only this
//! crate), rs-rich-ext (the screen, the painter and the charts) and,
//! through rs-rich-ext, rs-rich-plugin-api (`CellPixels`) are public
//! dependencies: a major of any of them is a major of this crate.
//! rs-rich-interact is public through the curated [`interact`] module only
//! (the event model, the component trait, the session, keymaps, the caret,
//! editing, dates and the headless driver): a major of rs-rich-interact
//! that changes those is a major here, and one that changes only its
//! built-in components is not. rs-rich-art is public under `art`, and
//! rs-rich-micro under `micro`. Every other dependency is private, and no
//! type of theirs is in the API: cpal and alsa-sys (`audio`), hound
//! (`wav`), notify (`watch`), kasuari (`ratatui-layout`), chrono, libc,
//! rustix and windows-sys (`files`), zip and flate2 (`archive`), tracing
//! and tracing-subscriber (`tracing`; its install error is wrapped in
//! `log::InstallError`). Downstream, rs-rich-embed, rs-rich-web,
//! Noctiluca and Cornacai name this crate's types, so a major here is a
//! major of each. [`tests/dependencies.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-intuituive-v0.1.0/crates/rich-intuituive/tests/dependencies.rs) pins the list and checks the API
//! snapshot for private crates.
//!
//! # What is promised
//!
//! For 1.x:
//!
//! - **The reactive model**, below.
//! - **What a widget does**: its keys and keymap ids (each built-in id is
//!   pinned in `tests/golden/keymap_ids.txt`; an id leaves only in a
//!   major, and a default binding only gains keys in a minor), its outputs
//!   (the values [`Ctx::quit_with`] ends with, the signals it writes, its
//!   callbacks), its accessibility role, name and state ([`a11y`]), and the
//!   node kind names ([`widget::Widget::name`]: `label`, `table`, `panel`,
//!   …) that stylesheets select by.
//! - **Layout arithmetic**: what [`Size`], the alignments and
//!   [`Solver::Native`] give, as documented.
//! - **The formats it reads**: stylesheets ([`docs/formats/stylesheet.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/stylesheet/),
//!   where what a newer minor adds is skipped with a warning), keymap and
//!   theme files, the [`query`] language, the [`state`] files and the log
//!   console's lines ([`docs/formats/intuituive.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/intuituive/)), and the environment
//!   variables below.
//!
//! **What widgets look like is not promised.** The cells a built-in draws
//! (glyphs, colours, hint text, spacing), and what the accessible text and
//! linear modes draw, may change in any minor; they are deterministic
//! within a version. A snapshot test ([`testing`]) may need re-blessing on
//! a minor, and such a minor says so in its CHANGELOG. Assert on outcomes
//! (signals, [`Ctx::quit_with`] values, a row's text) where you can.
//!
//! **Performance is not a SemVer promise.** CI gates it
//! ([`tests/versus_ratatui.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-intuituive-v0.1.0/crates/rich-intuituive/tests/versus_ratatui.rs): no slower than ratatui on a tick or a
//! selection move, within 1.5× on a log append, never more bytes;
//! [`tests/paint_bench.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-intuituive-v0.1.0/crates/rich-intuituive/tests/paint_bench.rs): the `best` paint strategy within 5% of the best
//! fixed one), and a regression past those bars is a bug fixed in a
//! patch. [`FrameStats`] and [`screen::PaintStats`] are informational.
//!
//! # The reactive model
//!
//! - [`Signal`] and [`Memo`] are `Copy` handles, equal when they are the
//!   same signal.
//! - A read while a node draws or lays out, or while a memo computes,
//!   subscribes the reader; subscriptions are recorded again on every
//!   draw, so a branch that stops reading a value stops depending on it.
//!   [`Signal::with_untracked`] and [`Signal::get_untracked`] subscribe
//!   nobody.
//! - Writes inside [`Signal::update`] (and the updates nested in it) are
//!   seen by readers once the outermost update ends.
//! - A memo notifies its readers only when its value changes (by
//!   `PartialEq`).
//! - [`watch`] and [`on_write`] callbacks run between frames, on the app's
//!   thread.
//! - [`Proxy::run`] and [`Proxy::run_with`] run a closure on the app's
//!   thread, between frames, and return `false` once the app has ended.
//! - Signals live on their app's thread. A handle may travel inside a
//!   [`Proxy`] closure; read or written on any other thread it panics,
//!   with a message that says so (handles of different apps never name
//!   the same value).
//! - [`signal()`] and [`memo()`] outside an app panic with a message; so
//!   does a write while a memo computes; writing a signal inside its own
//!   [`Signal::with`] is not allowed (a panic).
//!
//! Not promised: how many times, or in what order, nodes draw; when a
//! watch runs relative to another within a frame; the heuristic that stops
//! a node that keeps writing what it reads from redrawing itself; and the
//! inspector's trace. Tests count on the screen, not on redraws.
//!
//! # Threads
//!
//! - **The app's thread** holds the tree and what builds it: [`App`],
//!   [`Ctx`], [`Driver`], [`Node`], the drawing and event contexts, and the
//!   option structs that hold closures ([`widgets::TableOptions`],
//!   [`PromptOptions`], …). They are neither `Send` nor `Sync`.
//! - **Handles are `Send + Sync`**: [`Signal`], [`Memo`], [`Resource`],
//!   [`Task`], [`Notifier`], [`log::Log`], [`Jobs`], [`Feed`] and
//!   [`FeedTeller`] may travel inside a [`Proxy`] closure; used on any
//!   other thread than their app's they panic (above). [`Proxy`] is the
//!   way in: [`Proxy::run`] runs a closure on the app's thread.
//! - **Values** ([`Theme`], [`EditorTheme`], [`Stylesheet`], [`Lockstep`])
//!   are `Send + Sync`: parse a stylesheet on a worker, or keep one in a
//!   static.
//! - **Worker plumbing** ([`spawn`] and its kin, [`latest`], [`jobs`](fn@jobs),
//!   [`stepped_worker`], [`Proxy::run`]) takes `FnOnce + Send + 'static`,
//!   and what a worker holds ([`Latest`], [`Play`],
//!   [`finder::ItemFeed`], [`finder::FuzzySource`]) is `Send`, moved to it
//!   rather than shared.
//!
//! [`tests/auto_traits.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-intuituive-v0.1.0/crates/rich-intuituive/tests/auto_traits.rs) pins the table: a type that loses or gains
//! `Send` or `Sync` fails it.
//!
//! # Environment
//!
//! The names and the values listed hold for 1.x; new values may be added;
//! a value not listed is ignored. The full table is in
//! [`docs/formats/intuituive.md`](https://buchochelliq-labs.github.io/rs-rich-cli/formats/intuituive/).
//!
//! | variable | values |
//! |---|---|
//! | `INTUITUIVE_INSPECT` | set and not `0`: the inspector opens |
//! | `INTUITUIVE_CONSOLE` | `1` or a socket's path: the log console (`tracing`) |
//! | `INTUITUIVE_ACCESSIBLE`, `RICH_A11Y` | the accessible modes ([`a11y`]) |
//! | `RICH_ANIMATION` | animation on or off |
//! | `RICH_PAINT_STRATEGY` | the painter's strategy (rs-rich-ext's) |
//! | `RICH_RECORD_AUDIO` | played sound written for a recorder (`audio`) |
//! | `RICH_NERD_FONT`, `NERD_FONT` | icons on or off (`files`) |
//! | `UPDATE_SNAPSHOTS` | snapshot assertions write their files ([`testing`]) |
//! | `VISUAL`, `EDITOR`, `OPENER` | the editor and the opener ([`open`]) |
//! | `TMUX` | no terminal scrolling |
//! | `XDG_STATE_HOME`, `XDG_DATA_HOME`, `HOME`, `LOCALAPPDATA`, `USERPROFILE`, `WINDIR` | where state, the trash and fonts are |
//!
//! # Limits
//!
//! | what | bound |
//! |---|---|
//! | a stylesheet | rules nested 32 deep; nesting and variables expand to at most 4× its length (64 KiB for a shorter one) |
//! | a query ([`query::parse`]) | [`query::MAX_QUERY_LEN`] (64 KiB), nested [`query::MAX_NESTING`] (64) deep |
//! | a [`log::Log`] | its capacity; a `TracingFeed` keeps 1,024 events |
//! | a frecency store, a history | `keep` and `max_age`; `limit` |
//! | a WAV file (`wav`) | `audio::MAX_WAV_CHANNELS` (32) channels, buffers of `audio::MAX_WAV_BUFFER` frames |
//! | a directory listing (`files`) | `files::listing::MAX_DIR_ENTRIES` (100,000), the rest counted |
//! | a file preview (`files`) | 256 KiB of a file, `max_lines` lines, `hex_bytes` bytes; an archive's first 1,000 entries or 64 MiB |
//! | an external previewer (`files`) | `files::MAX_PREVIEWER_OUTPUT` (16 MiB) of output |
//! | an archive (`archive`) | `MAX_ENTRIES` (1,000,000) entries listed; extraction `MAX_EXTRACT_BYTES` (4 GiB) and `MAX_ENTRIES` unless `ExtractOptions` say otherwise; an extended tar header `MAX_EXTENDED_HEADER` (1 MiB) |
//!
//! Work an app starts ([`spawn`], a preview, a git status) runs on a
//! thread of its own; thread reuse may come in a minor.
//!
//! # Input from outside
//!
//! What holds for text and files from outside (names, file contents,
//! pasted queries, stylesheets and keymaps an app loads):
//!
//! - every painted frame shows terminal controls and invisible format
//!   characters (bidirectional controls, zero-width characters) as
//!   visible stand-ins, so a name can neither drive the terminal nor pass
//!   for another; markup in a name is escaped by the widgets that show
//!   names;
//! - the parsers above are bounded, never panic on what they read, and
//!   have fuzz targets (`fuzz/`: `stylesheet`, `intuituive_query`,
//!   `intuituive_keymap`, `intuituive_tar`, `intuituive_zip`,
//!   `intuituive_trash`, `intuituive_filetype`, `intuituive_wav`);
//! - [`state`] takes plain file names only;
//! - the `files` components' handling of the disk (special files,
//!   archives, a mount's trash, external previewers, shell commands, git)
//!   is in the `files` module's "Input from the disk";
//! - temporary files ([`Ctx::edit_text`]'s, the previewers') go in a
//!   directory of this process's own, made new with a name no one can
//!   guess (mode 0700 on Unix), and are removed on SIGTERM, SIGHUP and
//!   SIGQUIT too.
//!
//! # Terminal
//!
//! An app runs on rs-rich-interact's [`Session`](interact::Session), and
//! its written restoration guarantee covers raw mode, the alternate
//! screen, the mouse reporting intuiTUIve turns on (motion included),
//! paste, the keyboard flags, the cursor and its shape, and synchronized
//! output, on a normal finish, a panic, a terminating signal and a
//! suspend. intuiTUIve adds, through
//! [`set_restore_sequence`](rich_interact::set_restore_sequence): an app
//! with [graphics](App::graphics) has its Kitty images deleted on those
//! ways out too (Sixel and iTerm2 images are cells, which the alternate
//! screen takes away). Lines queued with [`Ctx::print_above`] and an
//! inline region's cursor are put right on a normal finish or a suspend
//! only.
//!
//! # Accessibility
//!
//! Promised: each built-in widget's role, accessible name and state
//! ([`a11y::Role`], [`widget::Widget`]'s `role`, `access_text`,
//! `access_state` and `access_value`), and the accepted values of
//! `INTUITUIVE_ACCESSIBLE` and `RICH_A11Y`. Not promised: what the
//! accessible text and linear modes draw. An rs-rich-interact component
//! hosted in a [`component`] node follows rs-rich-interact's own
//! accessibility promises.

#![deny(missing_docs)]
#![cfg_attr(docsrs, feature(doc_cfg))]
#![deny(missing_debug_implementations)]
// A builder method that returns `Self` is `#[must_use]`: dropping its
// result drops the value (CONTRIBUTING.md, "API conventions").
#![warn(clippy::return_self_not_must_use)]

pub mod a11y;
mod actions;
/// The supertraits that seal the crate's conversion and extension traits
/// ([`Count`], [`Scaled`], [`Stepped`], [`widget::MouseExt`],
/// [`testing::ScreenRows`], [`testing::StyledRows`]): public traits in a
/// private module, so no other crate can implement them.
mod sealed {
    pub trait Count {}
    pub trait Scaled {}
    pub trait Stepped {}
    pub trait MouseExt {}
    pub trait ScreenRows {}
    pub trait StyledRows {}
}
mod app;
#[cfg_attr(docsrs, doc(cfg(feature = "pcm")))]
#[cfg(feature = "pcm")]
pub mod audio;
#[cfg_attr(docsrs, doc(cfg(feature = "art")))]
#[cfg(feature = "art")]
pub mod banner;
mod bars;
#[cfg(feature = "art")]
mod big_text;
mod bindings;
mod board;
mod border;
mod builtin;
mod calendar;
mod carousel;
#[cfg(feature = "viz")]
mod chart_nodes;
mod chips;
mod clock;
mod collapsible;
mod color_picker;
pub mod command_line;
mod commands;
pub mod complete;
mod controls;
mod datetime;
pub mod design;
mod dial;
mod dialog;
mod diff_view;
mod digits;
mod editor_theme;
mod effect;
mod facts;
mod feed;
#[cfg_attr(docsrs, doc(cfg(feature = "files")))]
#[cfg(feature = "files")]
pub mod files;
pub mod finder;
mod float;
pub mod focus;
pub mod fx;
mod help;
mod hex;
#[cfg(feature = "art")]
mod image;
mod input;
pub mod inspect;
mod jobs;
/// Layout arithmetic outside a node: lay tracks out along an axis as a
/// [`column`](fn@column) or [`row`] does ([`split`](layout::split)), and squarify
/// weights into a treemap's rectangles ([`squarify`](layout::squarify)). The sizes and alignments themselves
/// ([`Size`], [`Align`], [`Justify`], …) are at the crate root.
pub mod layout {
    pub use crate::sizing::{
        Squarified, Track, adaptive_columns, split, split_with_spacers, squarify,
    };
}
mod list;
mod lockstep;
pub mod log;
#[cfg(feature = "syntax")]
mod markdown;
#[cfg(feature = "syntax")]
mod markdown_viewer;
pub mod menu;
#[cfg_attr(docsrs, doc(cfg(feature = "micro")))]
#[cfg(feature = "micro")]
pub mod micro_sprite;
pub mod miller;
mod node;
mod node_list;
mod notice;
mod notify;
pub mod open;
mod pager;
mod palette;
mod parity;
pub mod pixels;
mod place;
mod preview;
pub mod query;
mod rating;
mod reactive;
mod reorder;
mod rule;
pub mod screen;
mod scroll_virtual;
mod scrollbar;
pub mod select;
mod select_field;
mod sequence;
mod sheet;
mod signals;
mod sizing;
mod solver;
pub mod source;
mod spans;
mod spinner;
mod split;
pub mod sprite;
#[cfg_attr(docsrs, doc(cfg(feature = "art")))]
#[cfg(feature = "art")]
pub mod sprite_sheet;
pub mod state;
mod steps;
mod tab_set;
mod table_scroll;
mod task;
mod temp;
pub mod testing;
mod text_area;
mod text_edit;
pub mod timedemo;
mod transport;
mod tree;
mod tree_table;
mod treemap;
#[cfg_attr(docsrs, doc(cfg(feature = "vim")))]
#[cfg(feature = "vim")]
pub mod vim;
#[cfg(feature = "viz")]
mod viz;
#[cfg(feature = "watch")]
mod watch;
pub mod widget;
pub mod widgets;

/// rs-rich, for renderables, styles and markup helpers, so an app needs
/// only this crate as a dependency.
pub use rich;

/// What intuiTUIve's API names from rs-rich-interact, and the headless
/// driver its tests run on: the event model ([`Key`](interact::Key),
/// [`Mouse`](interact::Mouse), [`Event`](interact::Event), …), the
/// [`Component`](interact::Component) trait a [`component`] node hosts, the session and its
/// backends, [`keymap`](interact::keymap), [`caret`](interact::caret),
/// [`edit`](interact::edit) and [`edit_keys`](interact::edit_keys),
/// [`datetime`](interact::datetime) and [`dates`](interact::dates),
/// [`headless`](interact::headless) and
/// [`on_terminate`](interact::on_terminate).
///
/// rs-rich-interact's built-in components and pickers (`Input`, `Select`,
/// `FilePicker`, …) are not here: an app that hosts one depends on
/// rs-rich-interact itself, so a major of rs-rich-interact that changes
/// only those is not a major of this crate.
pub mod interact {
    pub use rich_interact::{
        Backend, BackendKind, Button, Component, Context, Event, Flow, Key, KeyCode, ModifierKey,
        Modifiers, Mouse, MouseKind, Releases, Session, SessionOptions, View, Waker, on_terminate,
    };
    pub use rich_interact::{caret, dates, datetime, edit, edit_keys, headless, keymap};
}

pub use actions::{Action, action_overlay};
pub use app::DEFAULT_MODE;
pub use app::{
    Anchor, App, COLORS_VAR, Ctx, Driver, Easing, FinishOutput, FrameStats, Handoff, Holds,
    ModalOptions, Placement, StatsHandle, TEST_THEME_VAR, THEME_VAR, Theme, ThemeError, Timer,
    after, every, fixed_step, held_keys, plain_key, rate,
};
#[cfg_attr(docsrs, doc(cfg(feature = "art")))]
#[cfg(feature = "art")]
pub use big_text::big_text;
pub use bindings::{ModePage, Scaled, Stepped};
pub use board::{BoardMove, board};
pub use border::{Border, BorderSet, Edge, Shadow, Sides};
pub use carousel::carousel;
#[cfg_attr(docsrs, doc(cfg(feature = "viz")))]
#[cfg(feature = "viz")]
pub use chart_nodes::{
    HeatGrid, Window, bar_chart, bar_chart_with, heatmap, heatmap_with, line_chart, line_chart_with,
};
pub use chips::{chip, chip_of, tag_input};
pub use collapsible::{Status, accordion, collapsible, collapsible_with};
pub use color_picker::color_picker;
pub use commands::{Hit, HitSink, Provider, SystemCommands, Themes};
pub use controls::{
    ButtonVariant, CheckState, button, button_of, checkbox, checkbox_of, checkbox_tri, radio,
    radio_keyed, range_slider, slider, switch_of, switch_toggle,
};
pub use dial::dial;
pub use dialog::{ConfirmOptions, PickOptions, PromptOptions};
pub use digits::digits;
pub use editor_theme::EditorTheme;
pub use effect::{effect, fill};
pub use facts::{facts, facts_of};
pub use feed::{
    Feed, FeedEnd, FeedState, FeedTeller, Pace, Play, latest_feed, latest_iter, latest_with_state,
};
pub use help::{HelpOptions, KeyFormat};
#[cfg_attr(docsrs, doc(cfg(feature = "art")))]
#[cfg(feature = "art")]
pub use image::{
    ImageAnchor, ImageFit, ImageMode, ImagePresentation, ImageView, KittyFeatures, Picture,
    PictureEncoding, PixelFormats, Pixels, image, image_bytes, image_bytes_of, image_graphics,
    image_of, image_with, picture_bytes, picture_of, tiles_of,
};
pub use input::{input, number_input};
pub use jobs::{
    CancelToken, Job, JobOutcome, JobProgress, JobState, Jobs, JobsPanelOptions, ProcessOutcome,
    ProcessOutput, job_line, job_line_with, jobs, jobs_panel, jobs_panel_with,
};
pub use lockstep::{Lockstep, Steps, stepped_worker, stepped_worker_with};
#[cfg_attr(docsrs, doc(cfg(feature = "syntax")))]
#[cfg(feature = "syntax")]
pub use markdown::{MarkdownStream, markdown};
#[cfg_attr(docsrs, doc(cfg(feature = "syntax")))]
#[cfg(feature = "syntax")]
pub use markdown_viewer::{MarkdownHeading, MarkdownViewer, markdown_viewer};
pub use node::{
    Axis, Node, column, component, each, fit_text, grid, keyed, label, layers, leaf, list,
    renderable, repeating, row, scroll, scroll_both, scroll_both_with, scroll_with, scroll_x,
    switch, text,
};
pub use node::{described, drawn, drawn_described};
pub use node_list::{list_of, list_of_virtual};
pub use notice::notice_bar;
pub use notify::{Corner, Level, Notification, Notified, notifications};
pub use pager::pager;
pub use palette::Palette;
pub use parity::{
    PlaceholderVariant, header, key_panel, link, masked_input, placeholder, progress_bar,
};
pub use place::{Offset, Origin, RectHandle};
pub use preview::{PreviewOfOptions, preview_of, preview_of_with};
pub use rating::{rating, rating_input};
pub use reactive::{
    Memo, NodeId, Proxy, Signal, cell_pixels, memo, on_write, on_write_ref, signal, viewport, watch,
};
pub use rule::rule;
pub use scroll_virtual::{scroll_virtual, scroll_virtual_with};
pub use select_field::{SelectOption, select_field, select_field_keyed};
pub use sheet::{Dock, SheetError, Stylesheet};
pub use signals::{Count, History, falling, history, recent, recent_of, recent_timed, smoothed};
pub use sizing::{Align, AlignContent, Justify, Size, StackLayout, TextAlign};
pub use solver::Solver;
pub use spans::SpanTarget;
pub use spinner::spinner;
pub use steps::{StepState, steps};
pub use task::{
    Latest, Load, Notifier, Resource, Stream, Task, latest, latest_every, resource, resource_for,
    spawn, spawn_future, spawn_stream, spawn_then,
};
pub use text_area::Caret;
pub use text_edit::{TextSearch, search_bar};
pub use transport::{Transport, transport};
pub use treemap::{TreemapOptions, treemap, treemap_with};
#[cfg_attr(docsrs, doc(cfg(feature = "viz")))]
#[cfg(feature = "viz")]
pub use viz::{
    bar_spectrum, bar_spectrum_with, meter, meter_with, persistence, persistence_with, sparkline,
    sparkline_with, spectrogram, spectrogram_with, tuner,
};
#[cfg_attr(docsrs, doc(cfg(feature = "watch")))]
#[cfg(feature = "watch")]
pub use watch::{
    ChangeKind, PathChange, PathEvent, PathWatch, WatchOptions, watch_path, watch_path_with,
};

/// The README's example, compiled as a doctest (#967 D7); `no_run`, as it
/// needs a terminal.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;

/// The crate's insides, for its fuzz targets (`fuzz/`). Outside SemVer:
/// any of it may change or go in any release.
#[doc(hidden)]
pub mod __private {
    /// Read a keymap file's text as [`App::keymap_file`](crate::App::keymap_file) does: how many
    /// pairs, or why not.
    pub fn keymap_file(text: &str) -> Result<usize, String> {
        crate::app::parse_keys_file(text).map(|pairs| pairs.len())
    }

    /// A `.trashinfo` file's `Path` and `DeletionDate`, as the trash reads
    /// them.
    #[cfg_attr(docsrs, doc(cfg(feature = "files")))]
    #[cfg(feature = "files")]
    pub fn trash_info(text: &str) -> Option<(std::path::PathBuf, String)> {
        crate::files::trash::parse_info(text)
    }

    /// The entries of a tar stream, as a preview lists them (bounded):
    /// how many, and whether all.
    #[cfg_attr(docsrs, doc(cfg(feature = "archive")))]
    #[cfg(feature = "archive")]
    pub fn tar_entries(data: &[u8], gzipped: bool) -> std::io::Result<(usize, bool)> {
        crate::files::archive::tar_listing(data, gzipped)
    }
}

/// Everything an app usually needs.
pub mod prelude {
    // Functions by their full path: a root name that is also a private
    // module's (`input`, `list`, `widget`, …) would bring the module too.
    // `text` is both the function and the `text!` macro.
    pub use crate::effect::{effect, fill};
    pub use crate::input::{input, number_input};
    pub use crate::list::list_optional;
    pub use crate::log::Log;
    pub use crate::node::list;
    pub use crate::reactive::watch;
    pub use crate::scroll_virtual::scroll_virtual;
    pub use crate::text_area::text_area;
    pub use crate::widget::{Widget, widget};
    pub use crate::{
        Align, App, Border, Ctx, Edge, Justify, Load, Memo, Node, Proxy, Resource, Shadow, Sides,
        Signal, Size, Task, TextAlign, Theme, Timer, after, column, component, each, every,
        fixed_step, grid, keyed, label, latest, latest_every, layers, leaf, memo, on_write,
        on_write_ref, rate, renderable, repeating, resource, resource_for, row, scroll,
        scroll_both, scroll_with, scroll_x, signal, spawn, switch, text, viewport,
    };
    pub use crate::{described, drawn, drawn_described};
    /// What a text does with what does not fit a line: rich's.
    pub use rich::Overflow;
}

/// Console markup with `format!` arguments, read again whenever a signal it
/// names changes: `text!("{count} items")`. Signals format as their value.
#[macro_export]
macro_rules! text {
    ($($arg:tt)*) => {
        $crate::text(move || format!($($arg)*))
    };
}

impl<T: std::fmt::Display + 'static> std::fmt::Display for Signal<T> {
    /// The value, subscribing the node that is drawing.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.with(|value| value.fmt(f))
    }
}

impl<T: std::fmt::Display + 'static> std::fmt::Display for Memo<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.with(|value| value.fmt(f))
    }
}
