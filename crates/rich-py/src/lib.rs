//! `rs_rich._native`: the Python bindings' only compiled module.
//!
//! Everything that renders is core `rich` (and, for their areas, the other
//! Rust crates). This crate converts Python values into core types and back,
//! and nothing more: a Python `Table` stores what it was given and builds a
//! core `Table` when printed, so nested objects can still change until then,
//! as they can in Python `rich`.
//!
//! # Layout
//!
//! One module per area, each with `pub(crate) fn register(m)` that adds its
//! classes to `_native`; this file only calls them. An area edits its own
//! module (and may add submodules below it), its Python modules under
//! `python/rs_rich/`, its section of `_native.pyi`, its docs page and its
//! tests, and nothing shared. See `renderable.rs` for making a class
//! renderable.
//!
//! | Module | Area |
//! |---|---|
//! | `errors`, `functions`, `limits`, `convert`, `renderable`, `protocol`, `segment`, `console`, `terminal_theme`, `boxes`, `table`, `panel` | foundation |
//! | `text`, `style`, `theme`, `color` | text, style, colour, emoji, themes |
//! | `renderables` | static renderables |
//! | `code` | Markdown, Syntax, JSON, Pretty, inspect, Traceback, highlighters |
//! | `live` | Live, Progress, Status, Screen, Pager, prompts, logging |
//! | `ext` | `rich-ext` |
//! | `interact` | `rich-interact`: components, drivers, fuzzy matching |
//! | `micro` | `rich-micro`: micro assets, registry, markup, pipeline |
//! | `art` | `rich-art` and Mermaid |
//! | `chart` | `rich_ext::chart`: sparklines, bars, line charts, gauges, heatmaps, KPI cards, timelines |
//! | `diagram` | `rs-rich-diagram`: graphs, their layout, DOT |
//! | `data` | `rs-rich-data`: rows, inference, statistics, profiles, quality, result sets; schema, conflict and record views |
//! | `plugins` | the plugin API from Python |
//! | `tui` | `rs-rich-intuituive` (with `rs-rich-web` and `rs-rich-embed`): apps, nodes, signals, widgets, serving |
//! | `cli` | the `rich` CLI from Python |

use pyo3::prelude::*;

mod art;
mod boxes;
mod chart;
mod cli;
mod code;
mod color;
mod console;
mod convert;
mod data;
mod diagram;
mod errors;
mod ext;
mod functions;
mod interact;
mod limits;
mod live;
mod micro;
mod panel;
mod plugins;
mod protocol;
mod renderable;
mod renderables;
mod segment;
mod style;
mod table;
mod terminal_theme;
mod text;
mod theme;
mod tui;

// Safe without the GIL (#965 item 7): what Python objects share is behind
// `Mutex`es or PyO3's borrow flags, a `Console` serialises its prints, and
// the classes bound to one thread (`rs_rich.tui`, `ext.surface`) are
// `unsendable`. The free-threaded CI job (python.yml, `free-threaded`) runs
// the whole suite on 3.14t; docs/python/threads.md states the rules.
#[pymodule(gil_used = false)]
fn _native(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add("__version__", env!("CARGO_PKG_VERSION"))?;
    m.add("escape", pyo3::wrap_pyfunction!(escape, m)?)?;
    // Foundation.
    errors::register(m)?;
    functions::register(m)?;
    protocol::register(m)?;
    segment::register(m)?;
    boxes::register(m)?;
    terminal_theme::register(m)?;
    console::register(m)?;
    table::register(m)?;
    panel::register(m)?;
    // Areas.
    text::register(m)?;
    style::register(m)?;
    theme::register(m)?;
    color::register(m)?;
    renderables::register(m)?;
    code::register(m)?;
    live::register(m)?;
    ext::register(m)?;
    interact::register(m)?;
    art::register(m)?;
    chart::register(m)?;
    diagram::register(m)?;
    data::register(m)?;
    micro::register(m)?;
    plugins::register(m)?;
    tui::register(m)?;
    cli::register(m)?;
    Ok(())
}

/// `rich.markup.escape`: backslash-escape `[` so text is not read as markup.
#[pyfunction]
fn escape(markup: &str) -> String {
    rich::markup::escape(markup)
}
