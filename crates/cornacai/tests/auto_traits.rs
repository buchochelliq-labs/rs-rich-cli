//! `Send` and `Sync` of Cornacai's public types, asserted at compile time
//! (#962 item 24), as the other crates' are.
//!
//! - `Handle` and `Launch` are both: a handle can go to another thread, and
//!   a launch can be made on one.
//! - `Options` is neither: it may hold the shell pane's builder, which runs
//!   on the app's thread.
//! - The `App` [`cornacai::app`] returns is intuiTUIve's, and follows it.
//!
//! Losing a trait listed here is a breaking change and fails this file's
//! build; gaining `Send` on `Options` fails it too, so a change of either
//! is decided, not stumbled on.

#![allow(dead_code)]

use cornacai::{Handle, Launch, Options};

const fn send_sync<T: Send + Sync>() {}

/// Fails to compile for a `T` that is `Send`: with two candidate impls the
/// call is ambiguous, and with one (`T` not `Send`) it resolves.
trait AmbiguousIfSend<A> {
    fn not_send() {}
}
impl<T: ?Sized> AmbiguousIfSend<()> for T {}
impl<T: ?Sized + Send> AmbiguousIfSend<u8> for T {}

const _: () = send_sync::<Handle>();
const _: () = send_sync::<Launch>();
const _: fn() = <Options as AmbiguousIfSend<_>>::not_send;
