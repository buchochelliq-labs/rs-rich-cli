//! `Send` and `Sync` of Noctiluca's public types, asserted at compile time
//! (#961 item 26), as the other crates' are.
//!
//! - The page, its controls, the config, the bookmarks, the options and
//!   the error are both.
//! - `ChromeBackend` is `Send`, not `Sync`: built on any thread, driven
//!   from one through `&mut self` (it holds a channel's receiver), as
//!   `Box<dyn Engine>` is.
//!
//! Losing a trait listed here is a breaking change and fails this file's
//! build; gaining `Sync` on a type listed as not `Sync` fails it too, so a
//! change of either is decided, not stumbled on.

#![allow(dead_code)]

use noctiluca::Engine;
use noctiluca::app::Options;
use noctiluca::bookmarks::{Bookmark, Bookmarks};
use noctiluca::cdp::{ChromeBackend, ChromeOptions};
use noctiluca::config::{Config, Destination, Images, Preset, SendTo, Target, View};
use noctiluca::dump::Format;
use noctiluca::model::{Check, Choice, Control, Page};

const fn send_sync<T: Send + Sync>() {}
const fn send<T: Send + ?Sized>() {}

/// Fails to compile for a `T` that is `Sync`: with two candidate impls the
/// call is ambiguous, and with one (`T` not `Sync`) it resolves.
trait AmbiguousIfSync<A> {
    fn not_sync() {}
}
impl<T: ?Sized> AmbiguousIfSync<()> for T {}
impl<T: ?Sized + Sync> AmbiguousIfSync<u8> for T {}

macro_rules! both {
    ($($t:ty),* $(,)?) => {$( const _: () = send_sync::<$t>(); )*};
}

macro_rules! send_not_sync {
    ($($t:ty),* $(,)?) => {$(
        const _: () = send::<$t>();
        const _: fn() = <$t as AmbiguousIfSync<_>>::not_sync;
    )*};
}

both!(
    Page,
    Control,
    Choice,
    Check,
    Config,
    Destination,
    View,
    Images,
    Preset,
    SendTo,
    Target,
    Bookmarks,
    Bookmark,
    ChromeOptions,
    Options,
    Format,
    noctiluca::Error,
);
send_not_sync!(ChromeBackend, dyn Engine);
