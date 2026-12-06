//! `Send` and `Sync` of rs-rich-interact's public types, asserted at
//! compile time (#957 items 7 and 24), as the other crates' are.
//!
//! - The built-in components are `Send` (where their `T` is), and most are
//!   not `Sync`: they keep scroll and page memos in `Cell`s written while
//!   they render, and are driven by one event loop through `&mut self`.
//!   (`Confirm`, `Pager` and `Paginator` keep none, and are `Sync` too.)
//! - The containers, the event loop and the headless and push backends are
//!   neither: they hold `Box<dyn Component>` and `Rc`s, on the loop's
//!   thread.
//! - The session, its waker, the plugin bridge, the viewport, keymaps and
//!   the event model are both.
//!
//! Losing a trait listed here is a breaking change and fails this file's
//! build; gaining `Sync` on a type listed as not `Sync` fails it too, so a
//! change of either is decided, not stumbled on.

#![allow(dead_code)]

use rich_interact::compose::{Column, Layers, Row, Split, Stack, Tabs};
use rich_interact::edit::Buffer;
use rich_interact::keymap::{Binding, Keymap};
use rich_interact::overlay::{Overlays, Palette};
use rich_interact::viewport::Viewport;
use rich_interact::*;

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

// The built-in components: Send, not Sync.
send_not_sync!(
    Select<String>,
    MultiSelect<String>,
    TableSelect<String>,
    TreeSelect<String>,
    Reorder<String>,
    Jump<String>,
    ApprovalQueue<String>,
    Input,
    Form,
    TextArea,
    LogView,
    FilePicker,
    MultiFilePicker,
    ColorPicker,
    AssetPicker,
    ThemePicker,
    DatePicker,
    TimePicker,
    DateTimePicker,
    Palette,
    Buffer,
);

#[cfg(feature = "data")]
send_not_sync!(DataExplorer);

// The containers, the loop and the in-process backends: neither.
neither!(
    Column<'static, ()>,
    Row<'static, ()>,
    Stack<'static, ()>,
    Split<'static, ()>,
    Tabs<'static, ()>,
    Layers<'static, ()>,
    Overlays<'static, ()>,
    EventLoop<'static>,
    Handle<()>,
    headless::Headless,
    PushBackend,
    PushPort,
);

// Send and Sync.
const _: () = {
    // Built-ins with no memo written while rendering.
    send_sync::<Confirm>();
    send_sync::<Pager>();
    send_sync::<Paginator>();
    send_sync::<Session>();
    send_sync::<SessionOptions>();
    send_sync::<Waker>();
    send_sync::<PluginView>();
    send_sync::<Viewport>();
    send_sync::<Keymap>();
    send_sync::<Binding>();
    send_sync::<Event>();
    send_sync::<Key>();
    send_sync::<Mouse>();
    send_sync::<Modifiers>();
    send_sync::<Policy>();
    send_sync::<RunOptions>();
    send_sync::<LoopOptions>();
    send_sync::<Error>();
    send_sync::<NotInteractive>();
    send_sync::<UnknownComponent>();
    send_sync::<ComponentTheme>();
    send_sync::<Answers>();
    send_sync::<Outcome<String>>();
    send_sync::<Flow<String>>();
    send_sync::<keymap::KeyError>();
    send_sync::<dates::DateError>();
    send_sync::<datetime::ZoneError>();
    send_sync::<edit::SearchError>();
    send_sync::<headless::Script>();
    send_sync::<headless::Record>();
};

#[test]
fn auto_traits_are_checked_at_compile_time() {
    // The assertions above are evaluated when this file compiles; this test
    // only makes `cargo test` report that they ran.
}
