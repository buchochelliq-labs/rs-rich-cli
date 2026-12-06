//! Noctiluca, a terminal web browser on intuiTUIve.
//!
//! Chrome loads and runs the page. Noctiluca reads what Chrome laid out
//! (one `DOMSnapshot.captureSnapshot` and the accessibility tree, which the
//! page cannot observe) and draws it in cells: text as terminal text,
//! controls as intuiTUIve widgets, images as media regions.
//!
//! **This crate is a binary first.** Its promise is the `noctiluca` command
//! line, the files it reads and writes, the control socket's protocol,
//! `--dump`'s output, and the action and rule ids (see [What is
//! promised](#what-is-promised)). The library is the small part of it that
//! other programs use: start Chrome, read a page with no UI, embed the
//! browser in an intuiTUIve app, and apply the address bar's rules.
//!
//! The user guide is on the docs site: [Noctiluca][guide], with pages on
//! [getting started][start], [keys][keys], [configuration][config],
//! [privacy and security][privacy] and [using it as a library][library].
//! The formats it promises are written down in [`docs/formats`][formats].
//! The design and its phases are in [`docs/design/browser.md`][design].
//!
//! [guide]: https://buchochelliq-labs.github.io/rs-rich-cli/guide/noctiluca/
//! [start]: https://buchochelliq-labs.github.io/rs-rich-cli/guide/noctiluca/getting-started/
//! [keys]: https://buchochelliq-labs.github.io/rs-rich-cli/guide/noctiluca/keys/
//! [config]: https://buchochelliq-labs.github.io/rs-rich-cli/guide/noctiluca/config/
//! [privacy]: https://buchochelliq-labs.github.io/rs-rich-cli/guide/noctiluca/privacy/
//! [library]: https://buchochelliq-labs.github.io/rs-rich-cli/guide/noctiluca/library/
//! [formats]: https://github.com/buchochelliq-labs/rs-rich-cli/tree/main/docs/formats
//! [design]: https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/design/browser.md
//!
//! # The library
//!
//! - [`cdp`]: [`ChromeBackend`](cdp::ChromeBackend), the [`Engine`]
//!   over a sandboxed Chrome, started from
//!   [`ChromeOptions`](cdp::ChromeOptions); [`find_chrome`](cdp::find_chrome).
//! - [`dump`]: [`read_page`](dump::read_page) opens an address and waits
//!   until the page is still; [`dump()`](dump::dump) prints it as `--dump`
//!   does, in a [`Format`](dump::Format).
//! - [`model`]: the [`Page`](model::Page) as read, a read view: its
//!   address, title, text and [`Control`](model::Control)s.
//! - [`app`]: the browser as an intuiTUIve app, [`app::app`] with its
//!   [`Options`](app::Options).
//! - [`config`] and [`bookmarks`]: the config file and the bookmarks
//!   file, and the address bar's rules ([`Config::destination`](config::Config::destination)).
//! - [`Engine`]: the sealed trait the backends implement.
//! - [`Error`], and [`stop_all`] for the way out.
//!
//! Everything a page says is untrusted: control characters and the
//! invisible format characters are taken out before any of it reaches the
//! terminal, an agent or the clipboard.
//!
//! # Examples
//!
//! The address bar's rules, from a config:
//!
//! ```
//! use noctiluca::config::{Config, Destination};
//!
//! let config = Config::parse(
//!     r#"
//! [shortcuts]
//! wiki = "https://en.wikipedia.org/w/index.php?search={}"
//! "#,
//! )?;
//! assert!(config.warnings().is_empty());
//! assert_eq!(
//!     config.destination("wiki sea sparkle", "about:blank", &[]),
//!     Destination::Keyword("https://en.wikipedia.org/w/index.php?search=sea+sparkle".into())
//! );
//! assert_eq!(
//!     config.destination("docs.rs/serde", "about:blank", &[]),
//!     Destination::Url("https://docs.rs/serde".into())
//! );
//! # Ok::<(), noctiluca::Error>(())
//! ```
//!
//! A page read once with Chrome, as `--dump` does (it needs a Chrome or
//! Chromium, and a normal user):
//!
//! ```no_run
//! use std::time::Duration;
//!
//! use noctiluca::cdp::{ChromeBackend, ChromeOptions};
//!
//! let engine = ChromeBackend::start(ChromeOptions::new(100, 40))?;
//! let page = noctiluca::dump::read_page(
//!     Box::new(engine),
//!     "https://example.com",
//!     Duration::from_secs(60),
//! )?;
//! println!("{}", page.text());
//! for link in page.find("link", "More information...") {
//!     println!("{:?}", link.href);
//! }
//! noctiluca::stop_all(Duration::from_secs(5));
//! # Ok::<(), noctiluca::Error>(())
//! ```
//!
//! # What is promised
//!
//! For 1.x, the binary's interface (new things come in minors; nothing
//! listed is removed or changes meaning before 2.0):
//!
//! - **the command line**: its flags, `noctiluca keys`, `noctiluca ls`,
//!   `noctiluca action` and the exit codes (0 done, 1 refused or failed, 2
//!   a usage error; `noctiluca --help` and the [getting-started
//!   guide][start]). `--split` re-runs the same command line, less
//!   `--split`, in the new pane;
//! - **`config.toml` and `bookmarks.toml`** ([the config guide][config]):
//!   the crate's `config.sample.toml` and a bookmarks fixture load with no
//!   warning in every 1.x. An unknown key, table or value warns and keeps
//!   the default; it never fails;
//! - **the control socket's protocol** (`docs/formats/noctiluca-control.md`,
//!   `"protocol": 1`);
//! - **`--dump json`'s keys** (`docs/formats/noctiluca-dump.md`,
//!   `"schema": 1`). `--dump text` is the page's text, not its layout;
//! - **action ids** (`[keys]`, `[site."…".keys]`, `noctiluca action`) and
//!   **adaptation rule names** (`[adapt]`, `--adapt`): none renamed or
//!   removed in 1.x, new ones added in a minor;
//! - **the environment variables** below.
//!
//! **What pages look like is not promised.** The projection, reader mode,
//! the adaptations, the status bar and the start page may change in any
//! minor, and a new adaptation may be on by default in a minor. The text of
//! a control socket snapshot follows the projection: only its `[id]`
//! marks are promised.
//!
//! The library's promise is what this documentation shows. Enums and
//! output records are `#[non_exhaustive]`; option structs have private
//! fields, `Default` and by-value setters. [`Engine`] is sealed: the
//! backends are this crate's. `#[doc(hidden)]` items, the `__private`
//! module and the `__fake-engine` feature are for this crate's own binary
//! and tests, outside SemVer.
//!
//! # Features
//!
//! | feature | default | what it adds |
//! |---|---|---|
//! | `avif` | | AVIF pictures decoded from the bytes the page loaded (rs-rich-art's `avif`, which links libdav1d: `apt install libdav1d-dev`, `brew install dav1d`); off, an AVIF picture is drawn from Chrome's own pixels of its box |
//! | `__fake-engine` | | test-only, outside SemVer: the binary replays saved snapshots from the folder `NOCTILUCA_FAKE_ENGINE` names, instead of starting Chrome. Never enable it in a build for users |
//!
//! No feature is on by default: `avif` needs a system library. Neither adds
//! API.
//!
//! # Dependencies and SemVer
//!
//! rs-rich-intuituive ([`app::app`] returns its `App`) is a public
//! dependency: an intuiTUIve major is a major of this crate. rs-rich-embed
//! is the browser underneath ([`ChromeBackend`](cdp::ChromeBackend)): an
//! embed major is a major here too. serde_json, image, toml, toml_edit,
//! rs-rich, rs-rich-art, rs-rich-ext and libc are private.
//! `tests/dependencies.rs` pins the set.
//!
//! # Lifecycle
//!
//! A [`ChromeBackend`](cdp::ChromeBackend) owns its Chrome: dropping it ends
//! the browser and removes its temporary profile. A page reader or an app
//! runs the engine on a thread of its own, which drops the engine when it
//! ends. While an [`app::app`] runs, SIGTERM, SIGHUP and SIGQUIT stop its
//! tabs and end their browsers before the process ends (intuiTUIve's
//! handlers, installed only while a session is live, chained to the
//! application's own). A program that exits some other way calls
//! [`stop_all`] first.
//!
//! # Environment
//!
//! Promised for 1.x:
//!
//! | variable | what it does |
//! |---|---|
//! | `RICH_EMBED_CHROME` | the browser to run, when `--chrome` names none |
//! | `NOCTILUCA_TRACE` | a file to write timings to (timings only: no address, no page text) |
//! | `XDG_CONFIG_HOME`, `XDG_DATA_HOME` | where `config.toml` and the data directory (bookmarks, kept profiles) are, when absolute, on every system; else `~/.config` and `~/.local/share` on Linux, `~/Library/Application Support` on macOS, `%APPDATA%` and `%LOCALAPPDATA%` on Windows |
//! | `HOME` | the base of those defaults |
//! | `XDG_RUNTIME_DIR` | where the control socket is made (else a private folder in the temporary directory) |
//! | `TMUX`, `TMUX_PANE`, `ZELLIJ`, `WEZTERM_PANE`, `KITTY_WINDOW_ID`, `TERMINAL_BROWSER_TERMINAL_SOCKET` | the terminal's API, for `--split` and Ctrl+G |
//! | `SSH_CONNECTION`, `SSH_TTY` | run over SSH: sound off and pictures within a smaller budget by default |
//! | `COLORFGBG` | the terminal's background, for the default colours |
//! | `COLUMNS`, `LINES` | the first page size, before the terminal answers |
//!
//! Test-only, not promised: `NOCTILUCA_FAKE_ENGINE` (read only with
//! `__fake-engine`) and `NOCTILUCA_MEASURE_PROTOCOL`.
//!
//! # Limits
//!
//! What a page can make Noctiluca keep is bounded. The values may change in
//! a minor; they are not constants of the API.
//!
//! | what | bound |
//! |---|---|
//! | a DevTools message (a snapshot) | 256 MiB (rs-rich-embed); a larger one ends the connection |
//! | blocks of text | 20,000 per page, then the page is marked truncated |
//! | controls | 20,000 per page, then truncated |
//! | media (pictures, videos, audio) | 2,000 per page, then truncated |
//! | text of a block or a field | 8,192 characters |
//! | a select's options | 500 |
//! | a live log | 500 entries |
//! | a picture | 16 megapixels and 256 MiB decoded; small inline pictures 4 megapixels and 16 MiB, 512 sources |
//! | a capture | 4,000 × 4,000 CSS pixels |
//! | live canvases | 4 at once; video at most 30 frames a second |
//! | tabs | one |
//! | `bookmarks.toml` | 4 MiB, 10,000 bookmarks |
//! | `config.toml` | 1 MiB |
//! | a control socket request / reply | 64 kB / 16 MB, 5 s, 8 connections |
//!
//! # Security
//!
//! - Page text, titles, addresses, alt text, option labels and download
//!   names are cleaned before they are drawn: no control character, no
//!   bidirectional control and no invisible format character reaches the
//!   terminal (the joiners emoji and scripts need are kept). No OSC 8
//!   hyperlink is written and the terminal title is never set.
//! - Text that leaves the screen (the control socket's snapshots, Ctrl+G)
//!   shows any format character left as `\u{…}`.
//! - Ctrl+G sends one line, never a line end, as a bracketed paste where
//!   the terminal can do one, with the page's fields quoted.
//! - The control socket is the user's own, checked on each connection, and
//!   bounded. Its `open` takes `http`, `https`, `about:` and searches unless
//!   `[agent] schemes` names more.
//! - Chrome runs with its sandbox on; only reviewed switches are passed.
//!   Downloads are refused. A kept profile lives in the data directory, or
//!   is refused when there is none; an existing profile folder others can
//!   enter is refused (rs-rich-embed).
#![deny(missing_docs)]
#![warn(missing_debug_implementations)]
#![warn(clippy::return_self_not_must_use)]
#![cfg_attr(docsrs, feature(doc_cfg))]

pub mod app;
pub mod bookmarks;
pub mod cdp;
pub mod config;
pub mod dump;
mod error;
pub mod model;

#[allow(missing_docs, missing_debug_implementations)]
#[allow(missing_docs, missing_debug_implementations)]
mod about;
#[allow(missing_docs, missing_debug_implementations)]
mod actions;
#[allow(missing_docs, missing_debug_implementations)]
mod adapt;
#[allow(missing_docs, missing_debug_implementations)]
mod args;
#[allow(missing_docs, missing_debug_implementations)]
mod bars;
#[allow(missing_docs, missing_debug_implementations)]
mod clean;
#[allow(missing_docs, missing_debug_implementations)]
mod cli;
#[allow(missing_docs, missing_debug_implementations)]
mod control;
#[allow(missing_docs, missing_debug_implementations)]
mod delivery;
#[allow(missing_docs, missing_debug_implementations)]
mod draft;
mod engine;
#[cfg(not(target_arch = "wasm32"))]
#[allow(missing_docs, missing_debug_implementations)]
mod host;
#[allow(missing_docs, missing_debug_implementations)]
mod indicator;
#[allow(missing_docs, missing_debug_implementations)]
mod inline_resources;
#[allow(missing_docs, missing_debug_implementations)]
mod layout;
#[allow(missing_docs, missing_debug_implementations)]
mod pictures;
#[allow(missing_docs, missing_debug_implementations)]
mod pixel_view;
#[allow(missing_docs, missing_debug_implementations)]
mod presentation;
#[allow(missing_docs, missing_debug_implementations)]
mod shelf;
#[allow(missing_docs, missing_debug_implementations)]
mod ssh;
#[allow(missing_docs, missing_debug_implementations)]
mod start;
#[allow(missing_docs, missing_debug_implementations)]
mod tab;
#[allow(missing_docs, missing_debug_implementations)]
mod testing;
#[allow(missing_docs, missing_debug_implementations)]
mod trace;
#[allow(missing_docs, missing_debug_implementations)]
mod url;
#[allow(missing_docs, missing_debug_implementations)]
mod video;
#[allow(missing_docs, missing_debug_implementations)]
mod widgets;

pub use engine::Engine;
pub use error::Error;

/// Stop every tab this process runs and wait, up to `timeout` in all,
/// until each has ended, then end any browser still running. Each browser
/// stops and its temporary profile is removed.
///
/// Call it before the process exits some way that runs no `Drop` (an
/// `exit`, a signal of your own), after [`dump::read_page`] or an
/// [`app::app`]. The binary calls it on every way out.
pub fn stop_all(timeout: std::time::Duration) {
    tab::stop_all(timeout);
    rich_embed::end_all();
}

/// The crate's insides, for its own binary and tests. Outside SemVer: any
/// of it may change or go in any release.
#[doc(hidden)]
#[allow(missing_docs)]
pub mod __private {
    pub use crate::cli::main;
    pub use crate::engine::sealed::Sealed;

    /// `options` with `--ssh`'s Chrome switches, for the crate's live tests.
    pub fn with_switches(
        options: crate::cdp::ChromeOptions,
        switches: Vec<String>,
    ) -> crate::cdp::ChromeOptions {
        options.switches(switches)
    }

    /// A backend's DevTools, for the crate's live tests.
    pub fn devtools(backend: &crate::cdp::ChromeBackend) -> &rich_embed::DevTools {
        backend.devtools()
    }

    macro_rules! reexport {
        ($($(#[$attr:meta])* $name:ident),* $(,)?) => {
            $(
                $(#[$attr])*
                pub mod $name {
                    pub use crate::$name::*;
                }
            )*
        };
    }

    reexport!(
        about,
        actions,
        adapt,
        args,
        bars,
        clean,
        control,
        draft,
        engine,
        #[cfg(not(target_arch = "wasm32"))]
        host,
        indicator,
        layout,
        pictures,
        pixel_view,
        shelf,
        ssh,
        start,
        tab,
        testing,
        url,
        video,
        widgets,
    );
}
