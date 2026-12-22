//! Other programs and web pages inside an intuiTUIve app.
//!
//! **Guide:** [the intuiTUIve guide's embedding
//! page](https://buchochelliq-labs.github.io/rs-rich-cli/guide/intuituive/embed/)
//! on the rs-rich site shows it in use; these pages are the API reference.
//!
//! - [`terminal`] runs any program in a pane of the app: a shell, `htop`,
//!   an editor, a terminal browser. Keys, the mouse, pastes and resizes go
//!   to the program; its screen is followed by rs-rich-record's VT
//!   emulator (vt100, with rich's character widths) and drawn in the pane,
//!   with scrollback; its exit is a signal and a callback.
//! - [`web_view`] shows a web page in a pane, with an address bar, and
//!   back, forward, reload, the address and the loading state as signals.
//!
//! Each sits on a trait, as intuiTUIve's terminals sit on `Backend`: what
//! runs behind it can be swapped for another implementation, including one
//! the app writes itself.
//!
//! - [`PtyHost`] starts a program and carries its bytes and size.
//!   [`LocalPty`] runs one on this machine (a PTY on Unix, ConPTY on
//!   Windows); [`ReplayHost`] plays bytes back, for tests. An SSH session
//!   is a third, passed to [`terminal_with`].
//! - [`WebEngine`] opens pages, takes input and hands back frames, of
//!   cells or of pixels. [`ProgramEngine`] (the default) runs a terminal
//!   browser (Carbonyl, Browsh, Chawan, w3m) in a pane; `ChromeEngine`
//!   (feature `chrome`) drives a headless Chrome or Chromium the user
//!   installed, over the DevTools protocol; `BrowshEngine` (feature
//!   `browsh`) reads pages as text from Browsh's HTTP server. Pixel frames
//!   ([`RgbFrame`]) are drawn as coloured half blocks.
//!
//! No browser ships with this crate, and none is downloaded: each is a
//! program the user chooses and installs.
//!
//! ```no_run
//! # extern crate rich_intuituive as intuituive;
//! use intuituive::prelude::*;
//! use rich_embed::{terminal, web_view_with, ProgramEngine};
//!
//! fn main() -> std::io::Result<()> {
//!     App::new(|| {
//!         let page = web_view_with(ProgramEngine::new("w3m"), "https://example.com");
//!         row([
//!             terminal("bash").on_exit(|_, cx| cx.quit()).node().panel("shell"),
//!             page.node().panel("web"),
//!         ])
//!     })
//!     .run()?;
//!     // On the way out: end whatever is still running.
//!     rich_embed::end_all();
//!     Ok(())
//! }
//! ```
//!
//! The panes need a running app: like [`signal`](rich_intuituive::signal),
//! [`terminal`] and [`web_view`] are called inside `App::new`'s closure or
//! a node's. [`terminal_with`]'s example runs one over a [`ReplayHost`]
//! in intuiTUIve's test driver.
//!
//! # Features
//!
//! | feature | default | what it adds | what it pulls in |
//! |---|---|---|---|
//! | `chrome` | | `ChromeEngine`, `DevTools` and their types: a headless Chrome or Chromium over DevTools | tungstenite, serde_json, image (JPEG only); command-fds on Unix |
//! | `browsh` | | `BrowshEngine`: pages as text from Browsh's HTTP server mode | nothing |
//!
//! With no feature, the crate is the terminal pane, the web view and
//! [`ProgramEngine`], which is what a pane-only app needs.
//!
//! # Dependencies and SemVer
//!
//! rs-rich (`Segment`) and rs-rich-intuituive (`Node`, `Ctx`, `Signal`,
//! and through its `interact` re-export rs-rich-interact's `Key` and
//! `Mouse`) are public dependencies: a major of any of them is a major of
//! this crate. With `chrome`, serde_json is public too (`DevTools::call`,
//! `DevToolsEvent::params`, `ChromeEngine::key_events`) and follows
//! serde_json 1.x. rs-rich-record (the emulator), portable-pty, tungstenite,
//! image, command-fds, libc and win32job are private: none of their types
//! is in the API, so a major of any of them is not a major here.
//! Downstream, Noctiluca and Cornacai name this crate's types in their own
//! APIs, so a major here is a major of each, and a breaking release of
//! rs-rich-web. [`tests/dependencies.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-embed-v0.1.2/crates/rich-embed/tests/dependencies.rs) pins the list.
//!
//! # Lifecycle
//!
//! Every program and browser this crate starts runs in a process group of
//! its own on Unix (a job object on Windows), so ending it ends what it
//! started. [`LocalPty`]'s docs promise its lifecycle step by step;
//! `ChromeEngine`'s and `BrowshEngine`'s say what their `Drop` waits for.
//! The crate installs no signal handler. An app whose panes or engines may
//! outlive their `Drop` (state kept until the process exits, a thread
//! still running, a signal) calls [`end_all`] on its way out.
//!
//! # What the pane forwards
//!
//! A program's output is untrusted. It goes into rs-rich-record's
//! emulator, and the pane draws only each cell's text, its colours and five
//! attributes (bold, dim, italic, underline, reverse), rebuilt as rich
//! segments. No byte of the output reaches the terminal otherwise:
//!
//! - titles (OSC 0, 1, 2), clipboard writes and reads (OSC 52), hyperlinks
//!   (OSC 8), notifications (OSC 9, 777), the bell, the cursor's shape,
//!   blink and strikethrough are dropped;
//! - queries (device attributes, mode reports) are answered by the
//!   emulator, never by the terminal the app runs in;
//! - images (Kitty, Sixel, iTerm2) are read and dropped, never decoded;
//! - control characters never reach a cell, and the invisible format
//!   characters that could make text read in another order or pass for
//!   other text (bidirectional controls, zero-width spaces, word joiners,
//!   the byte order mark) are taken out of each cell's text. The joiners
//!   emoji and scripts need stay.
//!
//! The same holds for [`ProgramEngine`], whose pane is a terminal browser.
//! A [`PageState`]'s text is the page's: see its docs.
//!
//! The other way, keys and the mouse go to the program as an xterm sends
//! them, and a paste is the user's text, never keys: every control
//! character but tab, CR and LF is taken out of it (Esc included, so no
//! escape sequence survives and a bracketed paste cannot end early), then
//! it is bracketed when the program asked for that. An app that needs to
//! send raw bytes writes them to its [`PtyHost`] itself.
//!
//! # Trust model
//!
//! - The address given to [`WebEngine::open`], [`WebHandle::open`] or
//!   [`WebHandle::address`] is the app's to trust: an engine opens any
//!   address its browser accepts, `file:` included. Never pass text a page
//!   controls.
//! - `ChromeEngine`'s docs say what its command line holds, which switches
//!   it passes, where DevTools listens (a pipe on Linux and macOS; a port
//!   on Windows, only with the app's opt-in), which DevTools methods are
//!   reserved, and which directories it accepts.
//! - `BrowshEngine`'s docs say where its server listens and who can reach
//!   it.
//!
//! # Limits
//!
//! | bound | value |
//! |---|---|
//! | a [`LocalPty`]'s output unread | 16 MiB, the oldest dropped; or what [`LocalPty::backpressure`] says, nothing dropped |
//! | a [`LocalPty`]'s input unread | 1 MiB, then [`WouldBlock`](std::io::ErrorKind::WouldBlock) |
//! | a pane's scrollback | [`DEFAULT_SCROLLBACK`] rows, at most [`TerminalPane::MAX_SCROLLBACK`] |
//! | the emulator's strings and replies | rs-rich-record's: 32 MiB a string, 4 KiB of replies; images are off |
//! | `ChromeEngine::cell_pixels` | 1..=512 each way |
//! | a screencast frame | JPEG only, decoded within the size asked for; the rate is Chrome's unless on demand |
//! | one DevTools message | 256 MiB, on either transport |
//! | a `DevTools::listen` channel | 4,096 events unread, then newer ones dropped and counted |
//! | a Browsh answer | 16 MiB |
//! | Chrome's own memory per page | Chrome's |
//!
//! The numbers may change in a minor release; a bound is never removed.
//!
//! # Auto traits
//!
//! The engines and hosts are `Send`, not `Sync`: build one on any thread,
//! drive it from one ([`LocalPty`], `ChromeEngine`, `BrowshEngine`).
//! [`ReplayHost`], [`ReplayHandle`], [`WebHandle`], `DevTools`, [`Command`],
//! [`ExitStatus`] and the data types are `Send` and `Sync`. The panes
//! ([`TerminalPane`], [`WebView`]) and [`ProgramEngine`] are neither: they
//! live on the app's thread. [`tests/auto_traits.rs`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/rs-rich-embed-v0.1.2/crates/rich-embed/tests/auto_traits.rs) pins this.
//!
//! # Environment
//!
//! - `RICH_EMBED_BROWSER` ([`ProgramEngine::BROWSER_VARIABLE`]) and `PATH`:
//!   [`ProgramEngine::detect`].
//! - `RICH_EMBED_CHROME` (`ChromeEngine::BROWSER_VARIABLE`), `PATH` and
//!   the usual install locations: `ChromeEngine::find`.
//! - The temporary directory (`TMPDIR` on Unix): Chrome's temporary
//!   profiles and Browsh's configuration.
//! - A [`LocalPty`]'s program inherits the app's whole environment, with
//!   `TERM=xterm-256color` and its [`Command`]'s variables on top.

#![deny(missing_docs)]
#![deny(missing_debug_implementations)]
// A builder method that returns `Self` is `#[must_use]`: dropping its
// result drops the value (CONTRIBUTING.md, "API conventions").
#![warn(clippy::return_self_not_must_use)]
#![cfg_attr(docsrs, feature(doc_cfg))]

#[cfg(feature = "browsh")]
mod browsh;
#[cfg(feature = "chrome")]
mod chrome;
mod host;
mod keys;
mod pane;
mod pixels;
mod program;
mod term;
mod wake;
mod web;

#[cfg(feature = "browsh")]
#[cfg_attr(docsrs, doc(cfg(feature = "browsh")))]
pub use browsh::BrowshEngine;
#[cfg(feature = "chrome")]
#[cfg_attr(docsrs, doc(cfg(feature = "chrome")))]
pub use chrome::{
    ChromeEngine, DevTools, DevToolsError, DevToolsEvent, Downloads, FrameMeta, PageId,
    ScreencastArea, ScreencastFrame, ScreencastScope,
};
pub use host::{Command, ExitStatus, LocalPty, Notify, PtyHost, ReplayHandle, ReplayHost};
pub use pane::{DEFAULT_SCROLLBACK, TerminalPane, terminal, terminal_with};
pub use pixels::{RgbFrame, half_blocks};
pub use program::ProgramEngine;
pub use web::{
    PageState, WebEngine, WebFrame, WebHandle, WebInput, WebView, web_view, web_view_with,
};

/// End everything this crate started that is still running, now: every
/// [`LocalPty`] program (SIGKILL to its process group; its job object on
/// Windows), every browser a `ChromeEngine` or `BrowshEngine` started (with
/// its group), and every temporary profile and configuration, removed on
/// this thread. A kept profile stays.
///
/// For an app's way out, where `Drop` may not reach every pane or engine:
/// state kept until the process exits, a thread still running, a signal
/// handler. Call it last. A pane or an engine used afterwards has no
/// program or browser; an engine starts another at its next navigation.
///
/// ```
/// // Nothing running: nothing to do.
/// rich_embed::end_all();
/// ```
pub fn end_all() {
    host::end_all();
    #[cfg(feature = "chrome")]
    chrome::end_all();
    #[cfg(feature = "browsh")]
    browsh::end_all();
}

/// A marker for an engine driven from one thread: `Send`, not `Sync`, and
/// nothing else changed (a `Cell` alone would take `RefUnwindSafe` away
/// too; it holds nothing to observe after a panic).
#[cfg(any(feature = "chrome", feature = "browsh"))]
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct NotSync(std::marker::PhantomData<std::cell::Cell<()>>);

#[cfg(any(feature = "chrome", feature = "browsh"))]
impl std::panic::RefUnwindSafe for NotSync {}

/// This process's effective user id.
#[cfg(all(unix, any(feature = "chrome", feature = "browsh")))]
#[allow(unsafe_code)]
pub(crate) fn effective_uid() -> u32 {
    // SAFETY: `geteuid` takes nothing, cannot fail and touches no memory
    // of ours.
    unsafe { libc::geteuid() }
}

/// Elsewhere no owner is read, so none is compared.
#[cfg(all(not(unix), feature = "browsh"))]
pub(crate) fn effective_uid() -> u32 {
    0
}

/// The README's example, compiled.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
pub struct ReadmeDoctests;
