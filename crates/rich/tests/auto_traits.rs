//! `Send` and `Sync` of core's main types, asserted at compile time (#949,
//! item 12). Losing either on a type listed here is a breaking change, so
//! it fails this test's build rather than passing unnoticed.
//!
//! What is asserted is what is true today. The types that are neither (or
//! only `Send`) are listed at the end: renderables that wrap another hold a
//! `Box<dyn Renderable>` with no `Send` bound, and the live displays share
//! state through `Rc`/`RefCell`-like cells. Whether those gain `Send` is
//! decided separately (item 11); a type that gains one moves up here.

#![allow(dead_code)]

use rich::align::{Align, VerticalCenter};
use rich::bar::Bar;
use rich::color::{Color, ColorSystem, ColorTriplet};
use rich::columns::Columns;
use rich::console::{Console, ConsoleDimensions, ConsoleOptions};
use rich::constrain::Constrain;
use rich::control::Control;
use rich::errors::RichError;
use rich::json::{Json, JsonOptions};
use rich::layout::Layout;
use rich::live_render::LiveRender;
use rich::log_render::{LogRecord, LogRender};
use rich::measure::Measurement;
use rich::padding::Padding;
use rich::panel::Panel;
use rich::pretty::{Pretty, PrettyValue};
use rich::progress::{Progress, ProgressColumn, Task, TaskUpdate};
use rich::progress_bar::ProgressBar;
use rich::protocol::{CodeHighlighting, HighlightError, HighlightedCode};
use rich::region::Region;
use rich::rule::Rule;
use rich::screen::Screen;
use rich::segment::Segment;
use rich::spinner::Spinner;
use rich::status::Status;
use rich::style::{Meta, Style, StyleType};
use rich::styled::Styled;
use rich::table::{Cell, ColumnOptions, Table};
use rich::terminal_theme::TerminalTheme;
use rich::text::{Span, Text};
use rich::theme::Theme;
use rich::tree::Tree;

const fn send<T: Send>() {}
const fn sync<T: Sync>() {}
const fn send_sync<T: Send + Sync>() {}

// Send + Sync: data, styles and most renderables.
const _: () = {
    send_sync::<Console>();
    send_sync::<ConsoleOptions>();
    send_sync::<ConsoleDimensions>();
    send_sync::<Text>();
    send_sync::<Span>();
    send_sync::<Segment>();
    send_sync::<Style>();
    send_sync::<StyleType>();
    send_sync::<Meta>();
    send_sync::<Color>();
    send_sync::<ColorTriplet>();
    send_sync::<ColorSystem>();
    send_sync::<Theme>();
    send_sync::<TerminalTheme>();
    send_sync::<Measurement>();
    send_sync::<Region>();
    send_sync::<Control>();
    send_sync::<RichError>();
    send_sync::<HighlightError>();
    send_sync::<HighlightedCode>();
    send_sync::<CodeHighlighting>();
    send_sync::<Table>();
    send_sync::<Cell>();
    send_sync::<ColumnOptions>();
    send_sync::<Tree>();
    send_sync::<Columns>();
    send_sync::<Rule>();
    send_sync::<Bar>();
    send_sync::<ProgressBar>();
    send_sync::<Json>();
    send_sync::<JsonOptions>();
    send_sync::<Pretty>();
    send_sync::<PrettyValue>();
    send_sync::<LogRecord>();
    send_sync::<Task>();
    send_sync::<TaskUpdate>();
};

// Send, not Sync: the live displays and the columns that animate.
const _: () = {
    send::<Progress>();
    send::<ProgressColumn>();
    send::<Status>();
    send::<Spinner>();
    send::<LogRender>();
};

// Neither Send nor Sync today: renderables that wrap a `Box<dyn Renderable>`.
// Named so a change to them is a decision, not an accident: `Panel`,
// `Padding`, `Align`, `VerticalCenter`, `Constrain`, `Styled`, `Layout`,
// `Screen`, `LiveRender`.
type Unbounded = (
    Panel,
    Padding,
    Align,
    VerticalCenter,
    Constrain,
    Styled,
    Layout,
    Screen,
    LiveRender,
);

#[cfg(feature = "markdown")]
const _: () = send_sync::<rich::markdown::Markdown>();

#[cfg(feature = "code")]
const _: () = send_sync::<rich::syntax::Syntax>();

#[cfg(feature = "syntax")]
const _: () = send_sync::<rich::syntax::SyntectHighlighter>();

#[test]
fn auto_traits_are_checked_at_compile_time() {
    // The assertions above are evaluated when this file compiles; this test
    // only makes `cargo test` report that they ran.
    let _ = std::mem::size_of::<Unbounded>();
    let _ = sync::<Text>;
}
