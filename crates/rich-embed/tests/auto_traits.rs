//! `Send` and `Sync` of rs-rich-embed's public types, asserted at compile
//! time (#959 items 18 and 23), as the other crates' are.
//!
//! - The engines and hosts are `Send`, not `Sync`: built on any thread,
//!   driven from one through `&mut self` (`LocalPty`, `ChromeEngine`,
//!   `BrowshEngine`).
//! - `ReplayHost`, `ReplayHandle`, `WebHandle`, `DevTools`, `Command`,
//!   `ExitStatus` and the data types are both.
//! - The panes and `ProgramEngine` are neither: they live on the app's
//!   thread.
//!
//! Losing a trait listed here is a breaking change and fails this file's
//! build; gaining `Sync` on a type listed as not `Sync` fails it too, so a
//! change of either is decided, not stumbled on.

#![allow(dead_code)]

use rich_embed::*;

const fn send_sync<T: Send + Sync>() {}
const fn send<T: Send>() {}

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
    ($($t:ty),* $(,)?) => {$( const _: () = send_sync::<$t>(); )*};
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

send_not_sync!(LocalPty);
both!(
    ReplayHost,
    ReplayHandle,
    Command,
    ExitStatus,
    PageState,
    WebFrame,
    WebInput,
    WebHandle,
    RgbFrame,
    Notify,
);
neither!(TerminalPane, WebView, ProgramEngine);

#[cfg(feature = "chrome")]
mod chrome {
    use super::*;

    send_not_sync!(ChromeEngine);
    both!(
        DevTools,
        DevToolsError,
        DevToolsEvent,
        Downloads,
        FrameMeta,
        ScreencastArea,
        ScreencastFrame,
        ScreencastScope,
    );
}

#[cfg(feature = "browsh")]
mod browsh {
    use super::*;

    send_not_sync!(BrowshEngine);
}
