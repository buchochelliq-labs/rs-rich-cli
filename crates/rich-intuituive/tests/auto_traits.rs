//! `Send` and `Sync` of rs-rich-intuituive's public types, asserted at
//! compile time (#958 items 10 and 23), as the other crates' are.
//!
//! The app's thread model:
//!
//! - **The tree and what builds it live on the app's thread**: the app,
//!   its context and driver, nodes, the drawing and event contexts, and the option
//!   structs that hold closures (`Rc<dyn Fn>`). They are neither `Send`
//!   nor `Sync`.
//! - **Handles are both**: a [`Signal`], a [`Memo`], a [`Resource`] and
//!   the like may travel to another thread inside a [`Proxy`] closure, and
//!   back. Read or written on a thread that is not their app's they panic
//!   with a message that says so (item 5, `tests/signal_threads.rs`).
//!   [`Proxy`] is the way in from another thread.
//! - **The worker plumbing is `Send`**: what a worker holds ([`Latest`],
//!   `finder::ItemFeed`, `finder::FuzzySource`, [`Play`]) is moved to it,
//!   not shared.
//! - **Values made off the app's thread** ([`Theme`], [`EditorTheme`],
//!   [`Stylesheet`], [`Lockstep`]) are both, so a sheet can be parsed on a
//!   worker or kept in a static.
//!
//! Losing a trait listed here is a breaking change and fails this file's
//! build; gaining `Sync` or `Send` on a type listed without it fails it
//! too, so a change of either is decided, not stumbled on.

#![allow(dead_code)]

use intuituive::widget::{Canvas, DrawCx, EventCx, MeasureCx, ScrollCx};
use intuituive::widgets::{
    CalendarOptions, DiffOptions, KeyHintsOptions, TableOptions, TreeTableOptions,
};
use intuituive::*;

const fn send<T: Send>() {}
const fn send_sync<T: Send + Sync>() {}

/// Fails to compile for a `T` that is `Sync`: with two candidate impls the
/// call is ambiguous, and with one (`T` not `Sync`) it resolves.
trait AmbiguousIfSync<A> {
    fn not_sync() {}
}
impl<T: ?Sized> AmbiguousIfSync<()> for T {}
impl<T: ?Sized + Sync> AmbiguousIfSync<u8> for T {}

/// Fails to compile for a `T` that is `Send`, likewise.
trait AmbiguousIfSend<A> {
    fn not_send() {}
}
impl<T: ?Sized> AmbiguousIfSend<()> for T {}
impl<T: ?Sized + Send> AmbiguousIfSend<u8> for T {}

macro_rules! both {
    ($($t:ty),* $(,)?) => {$(
        const _: () = send_sync::<$t>();
    )*};
}

macro_rules! send_not_sync {
    ($($t:ty),* $(,)?) => {$(
        const _: () = send::<$t>();
        const _: fn() = <$t as AmbiguousIfSync<_>>::not_sync;
    )*};
}

macro_rules! neither {
    ($($t:ty),* $(,)?) => {$(
        const _: fn() = <$t as AmbiguousIfSync<_>>::not_sync;
        const _: fn() = <$t as AmbiguousIfSend<_>>::not_send;
    )*};
}

// Handles, and values made anywhere: both.
both!(
    Signal<String>,
    Memo<String>,
    Proxy,
    Task,
    Resource<String>,
    Notifier,
    Theme,
    log::Log,
    Jobs<()>,
    Lockstep,
    Feed<String>,
    FeedTeller,
    EditorTheme,
    Stylesheet,
    SheetError,
    query::QueryError,
);

// The measuring and scrolling contexts and the canvas hold plain data
// and shared references only: both, though a widget is only handed them
// on the app's thread.
both!(MeasureCx<'static>, ScrollCx, Canvas<'static>);

// What a worker holds: Send, not Sync.
send_not_sync!(
    Latest<String>,
    finder::ItemFeed<String>,
    finder::FuzzySource<String>,
    Play<String>,
);

// The tree and what builds it, on the app's thread: neither.
neither!(
    App,
    Ctx,
    Driver,
    Node,
    StatsHandle,
    Handoff,
    fx::Fx,
    menu::Menu,
    menu::MenuItem,
    Notification,
    DrawCx<'static>,
    EventCx<'static>,
    KeyHintsOptions,
    PromptOptions,
    TableOptions,
    TreeTableOptions,
    CalendarOptions,
    DiffOptions,
    finder::FuzzyOptions,
);

#[cfg(feature = "files")]
both!(files::Tasks);

#[cfg(feature = "files")]
neither!(
    files::FileListOptions,
    files::MillerOptions,
    files::PreviewOptions,
    files::ShellOptions,
);

#[cfg(feature = "pcm")]
both!(audio::AudioError);

#[test]
fn the_table_compiles() {}
