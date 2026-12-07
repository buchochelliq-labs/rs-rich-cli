//! intuiTUIve: a reactive, retained terminal UI framework built on rs-rich.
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
//! `docs/design/intuituive.md`.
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
//! major of each. `tests/dependencies.rs` pins the list and checks the API
//! snapshot for private crates.

// A builder method that returns `Self` is `#[must_use]`: dropping its
// result drops the value (CONTRIBUTING.md, "API conventions").
#![warn(clippy::return_self_not_must_use)]

pub mod a11y;
mod actions;
mod app;
#[cfg(feature = "pcm")]
pub mod audio;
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
mod dial;
mod dialog;
mod diff_view;
mod digits;
mod editor_theme;
mod effect;
mod facts;
mod feed;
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
    Anchor, App, Ctx, Driver, Easing, FinishOutput, FrameStats, Handoff, Holds, ModalOptions,
    Placement, StatsHandle, Theme, Timer, after, every, fixed_step, held_keys, plain_key, rate,
};
#[cfg(feature = "art")]
pub use big_text::big_text;
pub use bindings::{ModePage, Scaled, Stepped};
pub use board::{BoardMove, board};
pub use border::{Border, BorderSet, Edge, Shadow, Sides};
pub use carousel::carousel;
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
#[cfg(feature = "syntax")]
pub use markdown::{MarkdownStream, markdown};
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
#[cfg(feature = "viz")]
pub use viz::{
    bar_spectrum, bar_spectrum_with, meter, meter_with, persistence, persistence_with, sparkline,
    sparkline_with, spectrogram, spectrogram_with, tuner,
};
#[cfg(feature = "watch")]
pub use watch::{
    ChangeKind, PathChange, PathEvent, PathWatch, WatchOptions, watch_path, watch_path_with,
};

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
