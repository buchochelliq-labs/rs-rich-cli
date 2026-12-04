# rich-ext

<img src="https://raw.githubusercontent.com/buchochelliq-labs/rs-rich-cli/main/docs/assets/intuituive/mascot/crates/rs-rich-ext.svg" width="96" align="right" alt="Memo the elephant fitting a puzzle piece into a terminal">

Everything the [`rich`](https://crates.io/crates/rs-rich) Rust port adds on top
of upstream Python `rich`: diagnostics and stack traces, structured data and
serde helpers, checked-markup macros, `clap` and `tracing` integration, diffs
and test reports, capability detection and accessibility, workflow renderables,
charts, Cargo dependency and JSON Schema trees, and the extension registry and
plugin host. The [user guide](https://buchochelliq-labs.github.io/rs-rich-cli/guide/ext/) covers each
module with compiled examples.

## Why this crate exists

[`rich`](https://crates.io/crates/rs-rich) is a **faithful mirror** of Python `rich`: it ships upstream's
behaviour and nothing else, so that absorbing a new upstream release is a
diff-and-port rather than a merge conflict.

Everything we add on top lives here instead. Like every crate in this
repository, this crate follows an **independent SemVer** that started at
`0.0.1`; its version is bumped only when `rs-rich-ext` is selected for a release
and never mirrors the Python projects' release numbers.

The rule, in one line: *never edit the core to add a feature.*

## What's here

- The **extension registry** — the seam that installs highlighters, code
  highlighters, themes, boxes, renderers, fence renderers, transforms and
  components into a `Console` by explicit registration rather than
  compile-time magic. Plugins implement
  [`rs-rich-plugin-api`](https://crates.io/crates/rs-rich-plugin-api)'s
  contract (re-exported as `rich_ext::plugin`).
- `ConsoleExt`, which adds `install_extensions()` to a `Console`.
- Example extensions, including a custom highlighter that proves the plugin
  boundary works without touching the core.

```rust
use rich::Console;
use rich_ext::ConsoleExt;

let mut console = Console::builder().build();
console.install_extensions();
```

## Plugins

Plugins register through the public contract in `rs-rich-plugin-api`:
linked into a build, or loaded at run time as native libraries
(`dylib-plugins`) or sandboxed WASM modules (`wasm-plugins`), both off by
default. The contract follows rs-rich-plugin-api's SemVer; see
[Extending](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/PLUGINS.md).

## Features

| feature | adds | pulls in |
|---|---|---|
| `syntax` (default) | core's syntect `Syntax`; `document`, the `syntect` registry entry, the `syntax` warm-up and the highlighter conformance kit | `code`, syntect (through rs-rich) |
| `markdown` (default) | core's `Markdown`; `cli_doc::markdown_view` | `code`, pulldown-cmark (through rs-rich) |
| `code` | core's syntect-free code blocks; `rst` | nothing |
| `syntax-cache` | `syntax_cache::CachingSyntectHighlighter` | `syntax`, syntect |
| `json-escape-safe` | `json::EscapeSafeJson` | nothing |
| `sql` | `sql::SqlHighlighter`, a SQL highlighter without syntect | `code` |
| `macros` | the rs-rich-macros macros and derives, re-exported, and the print macros | rs-rich-macros |
| `anyhow` | `Diagnostic::from_anyhow` | anyhow |
| `log` | `adapters::LogAdapter` | log |
| `tracing` | `adapters::EventLayer` | tracing, tracing-subscriber |
| `clap` | `cli_doc::clap`, the clap adapter | clap |
| `serde` | `Serialize` on the capability, fidelity and graphics reports, accessibility findings, ANSI explanations and redaction previews | serde |
| `data` | `data` (structured data: the model, views, JSON, INI and dotenv) and `schema` | serde, serde_json |
| `deps` | `deps` (Cargo dependency trees and supply-chain reports) | `data` |
| `jsonpath` | the JSONPath backend of `data::select`, and `data::transform` | `data` |
| `yaml` | YAML in `data` | `data`, saphyr-parser |
| `toml` | TOML in `data` | `data`, toml |
| `xml` | XML in `data` | `data`, quick-xml |
| `testing` | `testing`: render snapshots and the highlighter conformance kit | serde, serde_json |
| `qa` | `qa` (the tooling behind `rich qa`) and `diff::assert` | `testing` |
| `test-report` | `diff::test_report`: JUnit XML and libtest JSON results | serde, serde_json, quick-xml |
| `dylib-plugins` | loading native plugins in `plugin_loading` | libloading |
| `wasm-plugins` | loading sandboxed WASM plugins in `plugin_loading` | wasmi, wasmparser |
| `local-socket` | `local_socket`, a socket private to one user | nothing |
| `qr` | `qr::QrCode` | qrcodegen |

`testing`, `qa` and `test-report` derive `Serialize` and `Deserialize` on
their own types whether or not `serde` is on. A build without the defaults
(`default-features = false`) has no syntect and no pulldown-cmark.

## Versions

rs-rich-ext's API names types of rs-rich, rs-rich-plugin-api and
rs-rich-macros, so a major release of any of the three is a major release
of rs-rich-ext:

- **rs-rich** is not re-exported: depend on the rs-rich version
  rs-rich-ext requires (`rich_ext::__private` is for macro expansions and
  outside SemVer).
- **rs-rich-plugin-api** is re-exported whole as `rich_ext::plugin` (and its
  `environment` module as `rich_ext::environment`).
- **rs-rich-macros** is required at exactly one version, and its macros are
  re-exported at the root with the `macros` feature.

Some features put another crate's types in the API, and follow that crate's
major: anyhow 1, clap 4, log 0.4, tracing 0.1 and tracing-subscriber 0.3,
serde and serde_json 1, and toml 1 (the crate docs list which types). What a
type writes through serde keeps its field names and tags within a major.

## Licence

MIT.

### Explicit render destinations

`target::RenderTarget` constructs a fully configured console from
`rich_ext::environment::TargetCapabilities` and a theme. It never detects the process
terminal. `segments` and `text` apply destination policy: plain streams strip
colour, links and controls; capture and HTML/SVG disable interactive protocols.
A zero-sized viewport returns empty without rendering children. An attached
`ConsoleEnvironment` carries this immutable context through nested renderables;
legacy consoles remain unchanged. Custom writers declare their own capabilities.

### Bounded layouts

`layout::LayoutNode` composes horizontal/vertical splits with `Constraint`
(min/max/preferred/flex), intrinsic `content_width`/`content_height`, alignment,
and explicit Wrap/Fold/Crop/Ellipsis/Visible overflow. Allocation shrinks requested
sizes under viewport pressure, reports relaxed requests, and keeps capped surplus
as padding. Zero cells skip children. Containers always clip at their boundary,
including Visible overflow. Core Layout and ratio behaviour remain unchanged.

### Structured events

`event::StructuredEvent` retains typed `Value` fields until render time. Field
replacement preserves insertion position; explicit ordering and hiding are opt-in.
Messages are literal unless constructed as `Message::Markup`. Compact/expanded
views share bounded overflow and resolve `event.message`, `event.field`,
`event.value` and `event.severity.*` against the supplied theme. EventContext
never reads a clock, thread or environment implicitly.

### Diagnostics

`diagnostic::Diagnostic` supports causes, labels, supplied source snippets,
metadata, notes and help. `from_error` bounds the cause walk and marks cycles or
truncation. `SourceSnippet::new` validates UTF-8 byte spans. Source/underline rows
are cropped together at narrow widths to preserve column meaning; other content
uses the selected overflow policy. No source files are opened implicitly.
Attach multiple diagnostic blocks with `StructuredEvent::diagnostic`.

For compiler-style output, give a diagnostic a `Level` and code
(`Diagnostic::error(…).code("E0308")` renders `error[E0308]: …`) and a
`Location`. Snippets take labelled primary (`^^^`) and secondary (`---`) spans
(`primary_label`, `primary`, `secondary`), and `Suggestion::replace` shows the
edited line. Implement `DiagnosticInfo` on an error type, such as a `thiserror`
enum, to supply its level, code, help and location to `Diagnostic::from_info`.
The `anyhow` feature adds `Diagnostic::from_anyhow`, which maps the context chain
and any captured backtrace. `dashboard::DiagnosticsDashboard` groups many
diagnostics by file, level and code. See the `diagnostic` and `dashboard`
examples.

`hyperlink::Hyperlinker` turns URLs, paths, `path:line:column` and (given a
repository) `#123` references into OSC 8 links, or into editor URLs through a
template. Non-terminals get the plain text. It is a `Highlighter`, so
`RichHandler::highlighter` accepts it. Diagnostics, the dashboard and stack
traces link their locations through it.

`stacktrace::parse` normalises Rust, Python, Java and JavaScript traces, including
chained causes, into one `StackTrace` with most recent call last. Add formats
with `Parsers::with_parser`. `stacktrace::capture` and `stacktrace::panic_hook`
build a trace for the current thread; installing the hook is left to you.

### Logging and tracing spans

`RichHandler` renders log records like upstream's `RichHandler`: time, level,
message and a linked `path:line` column. `hyperlinker(Hyperlinker)` links that
column through editor templates and a base directory, and
`live(coordinator)` prints above a `LiveCoordinator`'s regions so logging never
tears a progress display (control characters are shown as inert symbols).
`span_view(SpanView::…)` chooses how `tracing` spans appear, including
`SpanView::Tree`, where span open and close events draw `┌ name field=value`
and `└ name 1.20ms`. With the `tracing` feature, `EventLayer::span_open` and
`span_close` emit those events.

Enable optional `log` or `tracing` features for `adapters::LogAdapter` or
`adapters::EventLayer`. Supply an `Arc<dyn EventSink>` and install/filter the
facade yourself. Sink errors are not recursively logged. Typed tracing visitors
retain signed/unsigned 64/128-bit numbers; Debug-only fields become strings.
See examples `log_adapter` and `tracing_adapter`. Layer integration follows
[tracing-subscriber Layer](https://docs.rs/tracing-subscriber/0.3.23/tracing_subscriber/layer/trait.Layer.html).

### Macros

The `macros` feature re-exports `rs-rich-macros`:

- `richf!("[bold]{name}[/] has {count:>3} items")` builds a `Text` from
  `format!`-style markup. Unbalanced, mismatched or unclosed tags, unknown style
  names and unknown theme keys are compile errors. Declare custom keys with
  `richf!(keys["app.title"], …)`. Values are escaped, so user data is never read
  as markup. A placeholder inside a tag (`[{color}]`) is inserted as markup and
  checked at run time.
- `style!("bold red")`, `theme_key!("repr.number")` and `markup!("[green]ok[/]")`
  check literals.
- `#[derive(RichRecord)]` renders a struct or enum as labelled fields, a titled panel
  (`#[rich(panel)]`) or a table row (`#[rich(table)]`). Field options are
  `skip`, `label`, `style` (a style or a theme key), `display`, `format`,
  `justify` and `order`.
  `derive::table(&records)` lays many records out as rows.
- `#[derive(Inspectable)]` and `Inspect::new(&value)` give upstream's
  `rich.inspect` report on a Rust value (type, doc comment, value and
  fields; methods from an `impl` block marked `#[inspect]`), from data the
  derive collects at compile time. `rich_inspect!(value)` prints it.
- `rich_println!`, `rich_eprintln!` and `rich_trace!` print checked markup.

Without the feature you still get `rich_table!`, `rich_panel!`, `rich_tree!`,
`rich_progress!` and `rich_dbg!` (`dbg!` rendered through `Pretty`). They build
the ordinary core types, so the result can still be configured.

### Structured data

The `data` feature adds `rich_ext::data`: one document tree for JSON, INI and
dotenv, plus YAML, TOML and XML behind the `yaml`, `toml` and `xml` features.

```rust
use rich::Console;
use rich_ext::data::{parse, print_table, Explorer, Format};

let console = Console::builder().build();
let doc = parse(Format::Json, r#"{"servers": [{"name": "a", "port": 80}]}"#).unwrap();
console.print(&Explorer::new(&doc).max_depth(3));

#[derive(serde::Serialize)]
struct Release { name: &'static str, downloads: u64 }
print_table(&[Release { name: "rs-rich", downloads: 1200 }]);
```

- `Explorer` draws a tree or a table, with depth, length and string limits.
- `print_json`, `print_table` and `print_tree` render any `Serialize` value.
- `flatten`/`unflatten`, `search` (by key, path glob or value), `diff` and
  `Redaction::secrets()` work on any document.
- `Selectors` compiles selection expressions through pluggable backends; the
  `jsonpath` feature adds a JSONPath one.
- `Format::detect` guesses a format conservatively, and a `DataError` converts
  to a `Diagnostic` pointing at the line and column.

Two trees are drawn from real sources:

- `deps` (its own `deps` feature, which turns on `data`; under `data`
  until 0.1.0): the resolved graph from `cargo metadata --format-version 1` as
  `DepTree` (what `cargo tree` prints, with crates resolved at several
  versions marked `(duplicate)`) and `WhyTree` (what pulls a crate in).
  Supply-chain reports sit beside it: features, build timings, advisories
  and licences, and artifact sizes (`deps::sizes`), regression
  baselines (`deps::compare`), a licence policy with conflict checks
  (`deps::policy`) and SPDX/CycloneDX input (`deps::sbom`).
- `schema` (the `data` feature): a JSON Schema as `SchemaTree` (types, `(required)`, constraints,
  local `$ref`s resolved with cycle protection, `oneOf`/`anyOf`/`allOf`), and
  `SchemaDiff` between two versions, with breaking changes marked. Both read
  the format-neutral model (`Schema`, `Field`, `DataType`, `Constraint`),
  which JSON Schema (`schema::json`) and a SQL `CREATE TABLE` subset
  (`schema::sql`) map into: `SchemaTree::from_model` and
  `SchemaDiff::models` draw and compare any of them, and `SchemaTimeline`
  lays a series of versions on a timeline with each change marked.

### CLI authoring

`rich_ext::cli_doc` renders a command line from one description,
`CommandSpec`, with no parser dependency:

- `HelpView`: grouped help with defaults, environment variables, config keys,
  choices, examples and sections; two columns from 60 columns wide, stacked
  below that.
- `CliError`: errors as diagnostics, with "a similar argument exists"
  suggestions.
- `completion::generate`: Bash, Zsh, Fish and PowerShell completion scripts.
- `docs::to_markdown` and `docs::to_man`: reference pages.
- `ConfigReference` and `Precedence`: a config reference, and which source
  won for every key.

With the `clap` feature, `CommandSpec::from_clap` builds the description from a
`clap::Command`, and `cli_doc::clap::parse_or_exit` renders help, version and
errors through rich. See the `clap_help` example.

### Diffs and test output

`rich_ext::diff` renders differences for people and for CI logs:

- `DiffView::new(old, new)` for text, `DiffView::ansi` for captured terminal
  output, and `DiffView::snapshots` for render snapshots; unified or
  `Layout::SideBySide`.
- `SourceDiff` highlights both sides of a source change.
- `git::parse_unified` and `PatchView` render `git diff` output as a file tree
  and hunks.
- With `test-report`, `TestReport` renders JUnit XML or libtest JSON results
  failures first.
- With `qa`, `assert_rich_eq!` and friends panic with a rendered diff.

### Testing and QA

With the `qa` feature (which turns on `testing`), `rich_ext::qa` tests renderables the way users see
them: approved screenshots across widths and capabilities
(`qa::screenshot::assert_screenshots`), layout stress, render linting, render
explanations, profiling, seeded fuzzing with shrinking, a capability matrix,
and benchmark capture and comparison.

### Capabilities and accessibility

- `capabilities::Capabilities::system()` (or `::detect` with a
  `MapEnvironment` in tests) says what the terminal supports and why.
- `fidelity::Degrade::new(renderable)` renders anything at a lower fidelity:
  without colour, without styles, or ASCII only.
- `a11y::AccessibleText` gives plain, ordered text for screen readers
  and logs; `a11y::AccessibilityPolicy` applies reduced motion, high
  contrast or monochrome; `a11y::contrast::check_theme` checks a theme's
  contrast and colour-blind safety.
- `ansi_explain::explain` decodes escape sequences.
- `clipboard::Clipboard` copies through OSC 52 where the terminal takes it
  (`RICH_CLIPBOARD=0|1` overrides on a terminal; never into a pipe), and
  `clipboard::CopyFormat` writes a table row or cell as text, CSV or JSON.
- `source_view::SourceView` shows source with line numbers and search
  highlights; `hex::HexView` is a `hexdump -C`-style dump;
  `unicode_inspect::UnicodeView` breaks text into graphemes, code points and
  widths; `env_inspect::{EnvView, PathView}` list variables with secrets masked
  and check PATH entries.

### Workflow renderables

For build, deploy and release tools, all in the default build:

- `workflow`: `CommandRunner` runs a command and `CommandView` shows its status
  and output; `TaskTree` / `TaskTreeView` draw nested steps; `CompletionSummary`
  ends a run with what passed and failed.
- `transfer`: `Transfers` and `Transfer` track downloads and uploads with rates
  (`RateMeter`), and `TransferReader` / `TransferWriter` wrap I/O.
- `countdown`: `CountdownBar`, `RetryStatus`, `Backoff` and `RateLimit` for
  retries and waits; `cancel::CancelToken` stops them.
- `notify`: `Notifications` shows transient toasts.
- `table`: `TableData` with sorting (`SortKey`) and grouping (`GroupBy`,
  `Aggregate`), a `StreamingTable` for rows that keep arriving, and a
  `VirtualTable` that shows one window of rows and columns of a source too
  large to hold.
- `badge` (`Badge`, `Badges`), `size_bar` (`SizeBar`) and `format` (bytes,
  rates, durations, relative times, percentages, compact numbers).
- `redact`: `Redactor` masks secrets (secret-named keys, bearer tokens, common
  token prefixes, AWS key ids, JWTs, URL passwords, your own patterns) before
  they are shown or written. **Experimental and best effort**: read redacted
  output before sharing it.
- `chart`: `Sparkline`, `BarChart` (horizontal or vertical), `Histogram` and
  `LineChart` (Braille line and scatter plots) that fit the width they are
  given, each with an ASCII form and a reading that does not depend on
  colour; and the pieces of a dashboard: `Gauge` and `BulletChart` (a value
  against a target and threshold bands), `Heatmap`, `StatusMatrix` (states
  as symbols and colours), `KpiCard` (value, delta, sparkline, status) and
  `Timeline` (ranges, stacked overlaps, milestones, compressed gaps). See
  the `kpi_dashboard` example. `Distribution` (quantiles on a
  box-and-whisker strip) and `SmallMultiples` (a grid of charts on one
  scale) compare data; `LevelMeter` (with `PeakHold`) and `Spectrogram`
  show sound; and every chart reads aloud through `a11y::AccessibleText`.

### Coordinated Live regions

`live::LiveCoordinator` owns one writer and opaque region IDs. Call `refresh`
explicitly; `handle().print` coordinates ordinary messages with the display.
Do not share that writer with another Live loop or bypass it with Console.print.
The inline viewport reserves one row for insertion and one guard column to avoid
terminal auto-wrap. Control/raster content is rejected; images come through
`with_graphics(source)`, a `frame::PlacementSource` whose placements are drawn
after the cells and redrawn when their cells are repainted (micro assets use
it). Noninteractive output
emits a finite final snapshot. Call `finish` to observe cleanup errors; Drop is
best effort and cannot restore state after process abort or SIGKILL.

Live interactivity and writer ownership are fixed for a coordinator lifetime.
Finish and create a new coordinator to switch between terminal and pipe. Resize
updates the safe viewport; applications must rerender their region content for
new dimensions. Cursor cleanup covers ordinary errors and Rust unwinding, not
process termination that prevents destructors from running.

### Downstream render snapshots

Enable `testing`, construct an explicit `RenderTarget`, then use
`testing::RenderSnapshot::capture(&target, &renderable)`. `to_json()` serializes
schema version, dimensions, plain text, ANSI and styled segment metadata;
`expected.diff(&actual)` reports the first changed line or metadata path. Raw
renderable line endings are preserved, without adding Console.print's newline.
The `snapshot` example demonstrates a downstream test fixture. No framework is
required. New `Value` unsigned and 128-bit variants must be handled by exhaustive
matches before upgrading.
