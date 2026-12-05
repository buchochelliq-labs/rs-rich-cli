//! `Send` and `Sync` of rs-rich-ext's main types, asserted at compile time
//! (#952 item 13), as core's and rs-rich-plugin-api's are. Losing either on a
//! type listed here is a breaking change, so it fails this test's build
//! rather than passing unnoticed.
//!
//! What is asserted is what is true today. `ExtensionRegistry` and
//! `data::Selectors` became `Send + Sync` in 0.1.0 (a highlighter factory and
//! a selector backend are `Send + Sync`), and so did `dsp::Mix` and
//! `env_inspect::PathView` (a mix's sources and a path view's probe are).
//! `layout::LayoutNode` and `layout::Overflowing` hold a `Box<dyn Renderable>`
//! and are `Send + Sync` since core's `Renderable` is (#952 item 13), as is
//! every renderable here. A type that gains a trait moves up here.

#![allow(dead_code)]

use rich_ext::a11y::AccessibilityPolicy;
use rich_ext::a11y::contrast::{CheckOptions, ContrastReport};
use rich_ext::ansi_explain::Explanation;
use rich_ext::capabilities::{
    CapabilityReport, ColorDepth, Graphics, KittyFeatures, MapEnvironment, Origin, Overrides,
    Report, SystemEnvironment,
};
use rich_ext::chart::{BarChart, Chart, Gauge, Heatmap, LineChart, Sparkline, StatusMatrix};
use rich_ext::cli_doc::{ArgSpec, CliError, CommandSpec, CompletionItem, ConfigEntry};
use rich_ext::countdown::{Backoff, CountdownBar};
use rich_ext::diagnostic::{Diagnostic, Location};
use rich_ext::diff::git::{FilePatch, Patch, PatchView};
use rich_ext::diff::{DiffView, SourceDiff};
use rich_ext::dsp::Mix;
use rich_ext::env_inspect::PathView;
use rich_ext::event::{EventContext, SourceLocation, StructuredEvent, Value as EventValue};
use rich_ext::fidelity::{Fidelity, Policy};
use rich_ext::frame::Frame;
use rich_ext::hyperlink::{Hyperlinker, Link};
use rich_ext::layout::{Constraint, LayoutNode, Overflowing};
use rich_ext::log_stream::{Parsers, Record};
use rich_ext::plugin_loading::{LoadOptions, WasmLimits};
use rich_ext::redact::Redactor;
use rich_ext::stacktrace::{Frame as StackFrame, StackTrace};
use rich_ext::surface::{PaintStats, Rect, Screen};
use rich_ext::table::sort::SortKey;
use rich_ext::table::{StreamingTable, TableData, Value as TableValue};
use rich_ext::target::{RenderTarget, TargetKind};
use rich_ext::workflow::{CommandRecord, CommandStatus, CompletionSummary, TaskTree};
use rich_ext::{ExtensionRegistry, NumberHighlighter, RichHandler, Traceback};

#[cfg(feature = "testing")]
use rich_ext::testing::RenderSnapshot;

const fn send_sync<T: Send + Sync>() {}

// Send + Sync: the registry, data, options, reports and renderables.
const _: () = {
    send_sync::<ExtensionRegistry>();
    send_sync::<Mix>();
    send_sync::<PathView>();
    send_sync::<NumberHighlighter>();
    send_sync::<RichHandler>();
    send_sync::<Traceback>();
    send_sync::<AccessibilityPolicy>();
    send_sync::<CheckOptions>();
    send_sync::<ContrastReport>();
    send_sync::<Explanation>();
    send_sync::<Report>();
    send_sync::<Overrides>();
    send_sync::<Origin>();
    send_sync::<ColorDepth>();
    send_sync::<Graphics>();
    send_sync::<KittyFeatures>();
    send_sync::<MapEnvironment>();
    send_sync::<SystemEnvironment>();
    send_sync::<CapabilityReport<'static>>();
    send_sync::<BarChart>();
    send_sync::<Chart>();
    send_sync::<Gauge>();
    send_sync::<Heatmap>();
    send_sync::<LineChart>();
    send_sync::<Sparkline>();
    send_sync::<StatusMatrix>();
    send_sync::<ArgSpec>();
    send_sync::<CommandSpec>();
    send_sync::<CliError>();
    send_sync::<ConfigEntry>();
    send_sync::<CompletionItem>();
    send_sync::<Backoff>();
    send_sync::<CountdownBar>();
    send_sync::<Diagnostic>();
    send_sync::<Location>();
    send_sync::<Patch>();
    send_sync::<FilePatch>();
    send_sync::<PatchView>();
    send_sync::<DiffView>();
    send_sync::<SourceDiff>();
    send_sync::<StructuredEvent>();
    send_sync::<EventContext>();
    send_sync::<SourceLocation>();
    send_sync::<EventValue>();
    send_sync::<Fidelity>();
    send_sync::<Policy>();
    send_sync::<Frame>();
    send_sync::<Hyperlinker>();
    send_sync::<Link>();
    send_sync::<Constraint>();
    send_sync::<Parsers>();
    send_sync::<Record>();
    send_sync::<LoadOptions>();
    send_sync::<WasmLimits>();
    send_sync::<Redactor>();
    send_sync::<StackTrace>();
    send_sync::<StackFrame>();
    send_sync::<PaintStats>();
    send_sync::<Rect>();
    send_sync::<Screen>();
    send_sync::<SortKey>();
    send_sync::<StreamingTable<String>>();
    send_sync::<TableData>();
    send_sync::<TableValue>();
    send_sync::<RenderTarget>();
    send_sync::<TargetKind>();
    send_sync::<CommandRecord>();
    send_sync::<CommandStatus>();
    send_sync::<CompletionSummary>();
    send_sync::<TaskTree>();
};

#[cfg(feature = "testing")]
const _: () = send_sync::<RenderSnapshot>();

#[cfg(feature = "data")]
const _: () = {
    use rich_ext::data::{Explorer, Node, Selectors, Value};
    send_sync::<Selectors>();
    send_sync::<Explorer<'static>>();
    send_sync::<Node>();
    send_sync::<Value>();
};

// Send + Sync: a layout leaf and an overflow wrapper hold any renderable,
// core's wrappers among them, and `Renderable` is `Send + Sync`.
const _: () = {
    send_sync::<LayoutNode>();
    send_sync::<Overflowing>();
    send_sync::<Box<dyn rich::Renderable>>();
};

#[test]
fn the_registry_is_shared_across_threads() {
    let registry = std::sync::Arc::new(ExtensionRegistry::new());
    let other = std::sync::Arc::clone(&registry);
    std::thread::spawn(move || other.plugins().len())
        .join()
        .unwrap();
    assert!(registry.plugins().is_empty());
}
