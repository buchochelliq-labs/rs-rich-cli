//! `Send` and `Sync` of core's main types, asserted at compile time (#949,
//! item 12). Losing either on a type listed here is a breaking change, so
//! it fails this test's build rather than passing unnoticed.
//!
//! `Renderable` is `Send + Sync` (#952 item 13), so every renderable is
//! both, the wrappers that hold a `Box<dyn Renderable>` included. The live
//! displays that are not renderables (`Live`, `LiveHandle`) are not listed.

#![allow(dead_code)]

use rich::align::{Align, VerticalCenter};
use rich::bar::Bar;
use rich::color::{Color, ColorSystem, ColorTriplet};
use rich::columns::Columns;
use rich::console::{Console, ConsoleDimensions, ConsoleOptions, ScreenContext};
use rich::constrain::Constrain;
use rich::containers::{Lines, Renderables};
use rich::control::Control;
use rich::emoji::Emoji;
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
use rich::protocol::{CodeHighlighting, HighlightError, HighlightedCode, Highlighter, Renderable};
use rich::region::Region;
use rich::rule::Rule;
use rich::screen::Screen;
use rich::segment::{Segment, SegmentLines, Segments};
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

// Send + Sync: every renderable. `Renderable` is `Send + Sync` (#952 item
// 13), as `Highlighter` is, so this holds for any type that implements it,
// the wrappers and the animated renderables included; listed here so losing
// it names the type.
const _: () = {
    send_sync::<Progress>();
    send_sync::<ProgressColumn>();
    send_sync::<Status>();
    send_sync::<Spinner>();
    send_sync::<Panel>();
    send_sync::<Padding>();
    send_sync::<Align>();
    send_sync::<VerticalCenter>();
    send_sync::<Constrain>();
    send_sync::<Styled>();
    send_sync::<Layout>();
    send_sync::<Screen>();
    send_sync::<LiveRender>();
    send_sync::<Renderables>();
    send_sync::<Lines>();
    send_sync::<Emoji>();
    send_sync::<Segments>();
    send_sync::<SegmentLines>();
    send_sync::<Box<dyn Renderable>>();
    send_sync::<Box<dyn Highlighter>>();
    send_sync::<std::sync::Arc<dyn Renderable>>();
};

// Send, not Sync: the log formatter (not a renderable), which keeps the
// last time it printed in a `RefCell`.
const _: () = send::<LogRender>();

// Send + Sync: the screen context, which holds the renderable it shows.
const _: () = send_sync::<ScreenContext<'static>>();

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
    let _ = sync::<Text>;
}
