//! Interactive terminal components for rs-rich (#451): the layer between
//! printing and a full TUI framework.
//!
//! **Guide:** [the guide's interactive components
//! section](https://buchochelliq-labs.github.io/rs-rich-cli/guide/interact/) on
//! the rs-rich site shows it in use; these pages are the API reference.
//!
//! A [`Component`] is a state machine: it handles one [`Event`] and renders
//! one [`View`]. Two drivers run it:
//!
//! - **blocking:** [`run`] takes the terminal, drives the component to an
//!   [`Outcome`] and gives the terminal back, like `Prompt.ask`;
//! - **event loop:** an [`EventLoop`] runs one or more components at once,
//!   with ticks and timers, and repaints only when something changed.
//!
//! Views are painted through [`rich_ext::frame::Frame::diff`], cell by cell,
//! so an idle loop writes nothing. Around them:
//!
//! - the session ([`Session`], [`SessionOptions`]): raw mode, the alternate
//!   screen, mouse and paste, restored on every way out, including a panic,
//!   Ctrl+C, a terminating signal and a hand-off to another program (#489),
//!   driven by crossterm, or by termion or termwiz behind the features of
//!   those names ([`BackendKind`]), and each frame written as one
//!   synchronized update where the terminal has it; [`Session`]'s docs hold
//!   the restoration guarantee;
//! - the event model ([`Event`], [`Key`], [`Mouse`]): keys, mouse, resizes
//!   and pastes, from whichever drives the terminal; [`Key`]'s docs hold
//!   the key-name grammar;
//! - [`viewport`]: a scrollable window over rendered lines (#495);
//! - [`item`]: one item model behind every picker (#452);
//! - the policy ([`Policy`], [`Fallback`]): with no terminal, under CI or
//!   with `TERM=dumb`, a component asks line by line, returns its default,
//!   or fails, as the caller chooses, and never blocks on a pipe (#492);
//!   see [Without a terminal](#without-a-terminal);
//! - [`headless`]: scripted events in, frames out, for tests;
//! - the components: [`Select`], [`MultiSelect`], [`TableSelect`],
//!   [`TreeSelect`], [`Input`], [`TextArea`], [`Confirm`], [`Form`],
//!   [`Pager`], [`Paginator`], [`FilePicker`], [`ColorPicker`], [`AssetPicker`],
//!   [`ThemePicker`], [`Reorder`] (#720), and [`DatePicker`],
//!   [`TimePicker`] and [`DateTimePicker`] (#719, on the [`datetime`]
//!   types), [`LogView`] (#724, a live view of log records), built on
//!   the above with a [`fuzzy`] matcher, [`ApprovalQueue`] (#471, a review
//!   of pending items) and [`Jump`] (#484, one fuzzy box over several
//!   sources), and with
//!   the `data` feature `DataExplorer`, for JSON, YAML, TOML and the other
//!   formats `rich_ext::data` reads;
//! - [`clipboard`]: copy to the terminal's clipboard with OSC 52, when it
//!   takes it.
//!
//! Components compose (0.0.14): [`compose`] has containers that are
//! components themselves ([`Column`](compose::Column),
//! [`Row`](compose::Row), [`Stack`](compose::Stack),
//! [`Split`](compose::Split), [`Tabs`](compose::Tabs),
//! [`Layers`](compose::Layers)), with focus, routing and bubbling
//! ([`Flow::Ignored`]); [`kit`] has the line helpers and state types the
//! built-ins are made of; and [`keymap`] declares, rebinds and lists every
//! component's keys. On top of those, [`overlay`] has a command palette, a
//! help overlay, a shortcut sheet and an action menu read from the keymap,
//! and [`chrome`] a status bar and breadcrumbs;
//! [`Overlays`](overlay::Overlays) wires them all into any component.
//!
//! Mouse support (#476) is opt-in per component ([`Component::mouse`]):
//! clicks, drags and the wheel arrive in the component's own coordinates, a
//! click on a hyperlink arrives as [`Event::Link`], and the border beside a
//! preview drags. Actions (#491) attach to list items, table rows, tree
//! nodes and file entries through [`Actions`](item::Actions) and an
//! [`ActionTarget`](item::ActionTarget), and open in a modal menu
//! (Ctrl+K); a region takes actions too, through
//! [`Overlays::actions`](overlay::Overlays::actions); plugins register them
//! through `rs-rich-plugin-api`. Plugins register whole components too, and
//! [`PluginView`] mounts one by name beside the built-ins.
//!
//! ```
//! use rich_interact::{headless, Component, Context, Event, Flow, KeyCode, Outcome, View};
//!
//! /// Counts Up presses; Enter returns the count.
//! struct Counter(u32);
//!
//! impl Component for Counter {
//!     type Output = u32;
//!     fn handle(&mut self, event: &Event, _: &Context<'_>) -> Flow<u32> {
//!         match event.key().map(|key| key.code) {
//!             Some(KeyCode::Up) => self.0 += 1,
//!             Some(KeyCode::Enter) => return Flow::Done(self.0),
//!             _ => {}
//!         }
//!         Flow::Continue
//!     }
//!     fn render(&self, context: &Context<'_>) -> View {
//!         View::new(context.markup(&format!("count: [bold]{}[/]", self.0)))
//!     }
//! }
//!
//! let script = headless::Script::new().keys("up up enter");
//! let (outcome, record) = headless::run(Counter(0), script, 40, 5);
//! assert_eq!(outcome.unwrap(), Outcome::Done(2));
//! assert_eq!(record.last_frame(), "count: 2");
//! ```
//!
//! # Features
//!
//! | feature | default | what it adds |
//! |---|---|---|
//! | `syntax` | yes | syntect: the file picker's code previews, and rs-rich-ext's `syntax` and `markdown` (the same meaning as there and in intuiTUIve). An app built for a browser turns it off. |
//! | `data` | | [`DataExplorer`], on rs-rich-ext's `data` layer |
//! | `micro` | | micro assets: `AssetKind::Micro` and `StatusItem::micro`; rs-rich-micro's types are public under it, and follow its major |
//! | `vim` | | [`vim::Vim`], a Vim preset for the text editors (the same name in intuiTUIve) |
//! | `termion` | | the termion backend ([`BackendKind::Termion`], Unix only) |
//! | `termwiz` | | the termwiz backend ([`BackendKind::Termwiz`]) |
//! | `crossterm` | | interop, opt-in: `from_crossterm` and `from_crossterm_kitty`, for a host that reads the terminal with crossterm itself; they follow crossterm 0.29 |
//!
//! The backend features select a backend only: their libraries' types are
//! not in the API.
//!
//! # Dependencies and SemVer
//!
//! rs-rich, rs-rich-ext and, through rs-rich-ext's `plugin` re-export,
//! rs-rich-plugin-api are public dependencies: a major of any of them is a
//! major of this crate. rs-rich-micro is public under `micro`, and
//! crossterm under `crossterm`. fancy-regex, termion, termwiz,
//! filedescriptor, signal-hook, libc and windows-sys are private.
//! Downstream, rs-rich-intuituive re-exports a curated part of this crate
//! as `interact` (the event model, [`Component`], the session, [`keymap`],
//! [`caret`], [`edit`], [`edit_keys`], [`datetime`], [`dates`] and
//! [`headless`]), so a major that changes those is a major of
//! rs-rich-intuituive, and through it of rs-rich-embed and Noctiluca; one
//! that changes only the built-in components is not.
//! [`tests/dependencies.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-interact-v0.1.2/crates/rich-interact/tests/dependencies.rs) pins both.
//!
//! # What is promised
//!
//! For 1.x: the components' keys and keymap ids ([`keymap`]: an id leaves
//! only in a major, a default key is only added to in a minor), their
//! outputs, their degraded line forms' questions and answers, the
//! non-terminal contract below, the key-name grammar ([`Key`]), the
//! overrides format ([`keymap::Overrides::parse`]), the date grammar
//! ([`dates`]), the `vim` feature's command list ([`vim`]), the environment
//! variables below and the terminal's restoration ([`Session`]).
//!
//! **What the components look like is not promised.** The cells a built-in
//! draws (layout, glyphs, colours, hint text) may change in any minor; they
//! are deterministic within a version. A test that compares
//! [`headless::Record::last_frame`] with fixed text will need updating on a
//! minor: assert on outcomes where you can.
//!
//! [`Component`], [`Backend`] and [`LineIo`] are open: a new method comes
//! with a default body, in a minor. [`compose::ComponentExt`] and
//! [`edit_keys::KeyMode`] are sealed. Enums and most structs are
//! `#[non_exhaustive]` (not [`caret::CaretShape`], [`compose::Axis`] and
//! [`FileMode`], which are complete); [`Flow`] and [`Outcome`] can grow, and
//! the event loop and the containers treat an unknown [`Flow`] as
//! [`Flow::Continue`].
//!
//! # Without a terminal
//!
//! The contract `rich`'s interactive commands build on (#964).
//! [`run`] decides with [`Policy::detect_for`], in this order:
//!
//! 1. [`Policy::interactive`] is `Some(false)`: [`Reason::Requested`];
//! 2. standard input is not a terminal ([`Reason::StdinNotTerminal`]), or,
//!    with [`Policy::tty_keys`], there is no controlling terminal either
//!    ([`Reason::NoTerminal`]): keys are never read from a pipe;
//! 3. the stream painted to is not a terminal
//!    ([`Reason::StdoutNotTerminal`], [`Reason::StderrNotTerminal`]);
//! 4. [`Policy::interactive`] is `Some(true)`: interactive;
//! 5. `TERM=dumb`: [`Reason::DumbTerminal`];
//! 6. `CI` set and not empty, `0` or `false`: [`Reason::Ci`];
//! 7. `RICH_A11Y` names `screen-reader`: [`Reason::ScreenReader`];
//! 8. otherwise interactive.
//!
//! Not interactive, no control sequence is written, and [`Fallback`]
//! decides: [`Fallback::Prompt`] asks line by line through
//! [`Component::prompt`] (prompts on standard error, answers from standard
//! input, a pager's or log view's content on standard output through
//! [`LineIo::output`]), and a component with no line form answers with its
//! default; [`Fallback::Default`] answers with
//! [`Component::default_value`]; [`Fallback::Error`] fails with
//! [`NotInteractive::Terminal`]. A prompt whose input ends with no answer
//! and no default fails with [`NotInteractive::NoDefault`]; Ctrl+C at a
//! hidden prompt is [`Outcome::Interrupted`]. The CLI maps these to its
//! exit codes 1, 3 and 130.
//!
//! # Environment
//!
//! The names and the values listed hold for 1.x; new values may be added;
//! a value not listed is ignored.
//!
//! | variable | read by | values |
//! |---|---|---|
//! | `CI` | [`Policy`] | set and not empty, `0` or `false`: not interactive |
//! | `TERM` | [`Policy`] | `dumb`: not interactive |
//! | `RICH_A11Y` | [`Policy`], animation | a comma list; `screen-reader`: line prompts; the other items as rs-rich-ext's accessibility policy reads them |
//! | `NO_COLOR` | [`LoopOptions::default`] | set and not empty: no colour |
//! | `RICH_SYNC_OUTPUT` ([`SYNC_OUTPUT_ENV`]) | [`Session`] | `0` off, `1` on: synchronized updates |
//! | `RICH_PIXEL_MOUSE` ([`PIXEL_MOUSE_ENV`]) | [`Session`] | `0`: no pixel mouse reports |
//! | `RICH_ANIMATION` | [`chrome`] | as rs-rich-ext reads it |
//! | `RICH_CLIPBOARD` | [`clipboard`] | `1` forces OSC 52 on, `0` off |
//! | `TZ`, `TZDIR` | [`datetime::Zone::Local`] | a POSIX rule, `:name` or a zone name; the zoneinfo directory |
//!
//! # Limits
//!
//! | what | bound |
//! |---|---|
//! | a paste ([`Event::Paste`]) | [`MAX_PASTE`] (16 MiB), cut at a character boundary |
//! | a clipboard copy | rs-rich-ext's `clipboard::MAX_BYTES` |
//! | [`LogView`] | 200,000 records kept |
//! | [`FilePicker`] | 50,000 entries listed; a preview reads 64 KiB or 200 lines |
//! | a fuzzy match | a greedy alignment past 2^20 table cells ([`fuzzy`]) |
//! | a TZif file ([`datetime::Zone::tzif`]) | [`datetime::MAX_TZIF`] (1 MiB) |
//! | [`edit::Buffer`] | an optional character limit |
//!
//! Filtering is incremental (a query that extends the last searches only
//! what matched it), on the event loop's thread; [`tests/filter_scale.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-interact-v0.1.2/crates/rich-interact/tests/filter_scale.rs)
//! gates a keystroke over a million lines. Filtering in slices between
//! events, and a pager that renders lazily, come before 1.0. The other
//! pickers take any number of items, and a [`Pager`] renders its whole
//! content up front.
//!
//! # Security
//!
//! What holds for text from outside (file names, piped lines, log rows,
//! documents, plugin views):
//!
//! - every painted frame shows terminal controls (C0, DEL, C1) and the
//!   invisible format characters (bidirectional controls, zero-width
//!   spaces, the byte order mark) as visible stand-ins, one character for
//!   one, so a name can neither drive the terminal nor pass for another;
//!   the joiners emoji and scripts need are kept;
//! - [`StdLineIo`] does the same on what it writes to a terminal (line
//!   breaks kept), so the degraded line forms are covered too;
//! - pasted text has its controls dropped; a paste is capped;
//! - a clicked hyperlink arrives as [`Event::Link`] and is never opened by
//!   the loop;
//! - [`FilePicker`] keeps to its root, opens previews without blocking and
//!   caps what it reads;
//! - item labels, descriptions and pager text are plain. The APIs that take
//!   console markup say so: [`Context::markup`],
//!   [`chrome::StatusItem::text`] (and its spinner and icon text),
//!   [`compose::Label`] and [`item::Preview::Markup`]. Text from outside
//!   goes through [`rich::markup::escape`], or the plain twin
//!   ([`Context::text`], [`chrome::StatusItem::plain`],
//!   [`item::Preview::Text`]).
//!
//! # Accessibility
//!
//! With `RICH_A11Y=screen-reader`, [`run`] asks with the line prompts,
//! which a screen reader reads best ([`Reason::ScreenReader`]). Each frame
//! is one synchronized update where the terminal has it, so the cursor does
//! not jump. An accessible paint mode (the cursor on the focused row, no
//! box drawing) comes in a later minor.
//!
//! # Names
//!
//! Some names meet core's or rs-rich-ext's in a program that imports both:
//! [`Pager`] (core's `pager::Pager` is a trait), [`Confirm`] (core's
//! `prompt::Confirm`), `compose::{Column, Row}` (core's table types). The
//! crate path tells them apart. The components' theme is
//! [`ComponentTheme`], a form's answer [`FormValue`], and an edit action's
//! result [`edit_keys::KeyOutcome`], so they do not meet core's `Theme`,
//! rs-rich-ext's `Value` or [`Outcome`].

// A builder method that returns `Self` is `#[must_use]`: dropping its
// result drops the value (CONTRIBUTING.md, "API conventions").
#![warn(clippy::return_self_not_must_use)]
#![deny(missing_docs)]
#![deny(missing_debug_implementations)]
#![cfg_attr(docsrs, feature(doc_cfg))]

pub mod caret;
pub mod chrome;
pub mod clipboard;
mod component;
mod components;
pub mod compose;
pub mod dates;
pub mod datetime;
pub mod edit;
pub mod edit_keys;
mod event;
mod event_loop;
pub mod fuzzy;
pub mod headless;
pub mod item;
pub mod keymap;
pub mod kit;
mod names;
pub mod overlay;
pub mod paint;
mod plugin;
mod policy;
mod push;
mod session;
pub mod viewport;
#[cfg(feature = "vim")]
#[cfg_attr(docsrs, doc(cfg(feature = "vim")))]
pub mod vim;
mod zone;

// The component contract.
pub use component::{Component, Context, Flow, View};
// The components, their options and their outputs.
pub use components::{
    Answers, ApprovalQueue, ApprovalReport, AssetKind, AssetPicker, BOX_STYLES, Choice,
    ColorFormat, ColorPicker, ComponentTheme, Confirm, DatePicker, DateTimePicker, Decision,
    FileMode, FilePicker, Form, FormValue, Input, Jump, JumpGroup, JumpHit, JumpIndex, JumpSource,
    Jumped, LogEvent, LogView, MultiFilePicker, MultiSelect, Pager, Paginator, PaginatorStyle,
    PreviewLayout, Provider, Reorder, Select, Suggestion, THEME_SAMPLE, TableSelect, TextArea,
    ThemePicker, TimePicker, TreeSelect, Verdict, approve_keymap, date_keymap, display_name,
    display_path, emoji, input_keymap, jump_keymap, log_filter_keymap, log_view_keymap, move_item,
    pager_keymap, pager_search_keymap, paginator_keymap, reorder_keymap, select_keymap,
    table_header_rows, table_keymap, tree_keymap,
};
#[cfg(feature = "data")]
#[cfg_attr(docsrs, doc(cfg(feature = "data")))]
pub use components::{DataExplorer, explore_keymap, json_path};
// The event model.
pub use event::{
    Button, Event, Key, KeyCode, ModifierKey, Modifiers, Mouse, MouseKind, Releases, Subcell,
    punctuation,
};
#[cfg(all(feature = "crossterm", not(target_arch = "wasm32")))]
#[cfg_attr(docsrs, doc(cfg(feature = "crossterm")))]
pub use event::{from_crossterm, from_crossterm_kitty};
// The drivers, without a terminal and with one.
pub use event_loop::{
    Error, EventLoop, Handle, LoopOptions, Outcome, RunOptions, degrade, run, run_with_graphics,
};
pub use plugin::{PluginView, UnknownComponent};
pub use policy::{Fallback, LineIo, NotInteractive, Policy, Reason, ScriptedLineIo, StdLineIo};
pub use push::{PushBackend, PushPort};
pub use session::{
    BEGIN_SYNCHRONIZED_UPDATE, Backend, BackendKind, END_SYNCHRONIZED_UPDATE, MAX_PASTE, Output,
    PIXEL_MOUSE_ENV, SYNC_OUTPUT_ENV, Session, SessionOptions, Waker, catch_panic, handle_signals,
    on_terminate, set_restore_sequence, synchronized_update, terminal_background,
};

/// Forward every [`Component`] method to `(**self)`.
macro_rules! forward_component {
    () => {
        type Output = C::Output;

        fn start(&mut self, context: &Context<'_>) -> Flow<C::Output> {
            (**self).start(context)
        }

        fn handle(&mut self, event: &Event, context: &Context<'_>) -> Flow<C::Output> {
            (**self).handle(event, context)
        }

        fn render(&self, context: &Context<'_>) -> View {
            (**self).render(context)
        }

        fn tick(&self) -> Option<std::time::Duration> {
            (**self).tick()
        }

        fn mouse(&self) -> bool {
            (**self).mouse()
        }

        fn keymap(&self) -> keymap::Keymap {
            (**self).keymap()
        }

        fn focusable(&self) -> bool {
            (**self).focusable()
        }

        fn focus_step(&mut self, forward: bool) -> bool {
            (**self).focus_step(forward)
        }

        fn focus_enter(&mut self, forward: bool) -> bool {
            (**self).focus_enter(forward)
        }

        fn default_value(&self) -> Option<C::Output> {
            (**self).default_value()
        }

        fn prompt(&mut self, io: &mut dyn LineIo) -> Result<Option<C::Output>, NotInteractive> {
            (**self).prompt(io)
        }
    };
}

/// A component borrowed mutably is a component, so a caller can mount one
/// and still read its state after the loop.
impl<C: Component + ?Sized> Component for &mut C {
    forward_component!();
}

/// A boxed component is a component: how containers hold children of
/// different types with one output ([`compose::Child`]).
impl<C: Component + ?Sized> Component for Box<C> {
    forward_component!();
}

/// crossterm's surface on wasm32, where there is no terminal: every call
/// fails with [`Unsupported`](std::io::ErrorKind::Unsupported), so a
/// [`Session`] never starts and [`run`] follows its [`Policy`]'s fallback.
/// A browser drives components through [`EventLoop::step`] and a
/// [`PushBackend`] instead.
#[cfg(target_arch = "wasm32")]
pub(crate) mod crossterm_stub {
    fn no<T>() -> std::io::Result<T> {
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "no terminal on wasm",
        ))
    }
    pub mod terminal {
        pub fn enable_raw_mode() -> std::io::Result<()> {
            super::no()
        }
        pub fn disable_raw_mode() -> std::io::Result<()> {
            super::no()
        }
        pub fn size() -> std::io::Result<(u16, u16)> {
            super::no()
        }
        pub fn supports_keyboard_enhancement() -> std::io::Result<bool> {
            super::no()
        }
        pub struct WindowSize {
            pub rows: u16,
            pub columns: u16,
            pub width: u16,
            pub height: u16,
        }
        pub fn window_size() -> std::io::Result<WindowSize> {
            super::no()
        }
    }
    pub mod cursor {
        pub fn position() -> std::io::Result<(u16, u16)> {
            super::no()
        }
    }
    /// The stub event is uninhabited: nothing to translate.
    pub fn translate(event: event::Event, _exact: bool) -> Option<crate::event::Event> {
        match event {}
    }
    pub mod event {
        pub enum Event {}
        pub fn poll(_: std::time::Duration) -> std::io::Result<bool> {
            super::no()
        }
        pub fn read() -> std::io::Result<Event> {
            super::no()
        }
    }
}

/// The README's examples, compiled and run as doctests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
