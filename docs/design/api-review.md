# The 0.1.0 API review: the groundwork

**Status:** groundwork, from [0.0.25's workstream 5](../plans/0.0.25.md#5-bookkeeping-and-a-head-start-on-010-docs-all-crates)
(2026-11-04). The review itself is
[stage 3 of the plan to 1.0.0](../plans/1.0.0.md#stage-3-api-review-and-stability-tooling-010);
this note is two of its lists, made ahead of it: what each stable crate
still lacks in documentation, and every foreign type in the stable
set's public APIs. Nothing here changes an API; the review decides.

The stable set is the sixteen packages in
[What 1.0.0 covers](../plans/1.0.0.md#what-100-covers). Fifteen are Rust
crates in the workspace; the sixteenth, `rs-rich` on PyPI, has no Rust API
of its own and is not counted here: its review is
[The Python package](#the-python-package-965) below.

## Missing documentation

Stage 3 sets `missing_docs` to deny on the stable set. 0.0.25 turns it on
as a warning where a crate is already at zero, and records the count
where it is not. CI runs clippy with `-D warnings`, so a crate gets
`#![warn(missing_docs)]` only once every public item is documented,
features on; until then its count is here instead.

Counted on 2026-11-04 with `cargo rustc -p <crate> --lib --profile=check
-- -W missing_docs` (Rust 1.99), with default features and with all of
them (rs-rich-art's count without `avif`, which adds no item). The after
column is 0.0.25's, with the gaps it filled; every crate with the lint
on passes `cargo clippy --all-targets --all-features -- -D warnings`
(rs-rich-cli: its library, whose two public items no feature changes).

| crate | default features | all features | after 0.0.25 | lint |
|---|---:|---:|---:|---|
| `rs-rich` | 222 | 222 | 222 | `deny` since 0.1.0 (#949, #967) |
| `rs-rich-plugin-api` | 58 | 58 | 0 | `deny` since 0.1.0 (#950) |
| `rs-rich-macros` | 0 | 0 | 0 | `deny` since 0.1.0 (#951) |
| `rs-rich-ext` | 746 | 1,153 | 1,153 | `deny` since 0.1.0 (#952) |
| `rs-rich-cli` | 0 | 0 | 0 | `deny` since 0.1.0 (#963); no supported Rust API: `run` and `run_embedded` are the hidden `__private`'s |
| `rs-rich-marketplace` | 103 | 103 | 0 | `deny` since 0.1.0 (#953) |
| `rs-rich-art` | 5 | 63 | 0 | `deny` since 0.1.0 (#954) |
| `rs-rich-micro` | 100 | 100 | 0 | `deny` since 0.1.0 (#955) |
| `rs-rich-record` | 152 | 152 | 0 | `deny` since 0.1.0 (#956) |
| `rs-rich-interact` | 323 | 361 | 361 | `deny` since 0.1.0 (#957) |
| `rs-rich-intuituive` | 316 | 337 | 337 | `deny` since 0.1.0 (#958) |
| `rs-rich-embed` | 28 | 33 | 0 | `deny` since 0.1.0 (#959) |
| `noctiluca` | 301 | 301 | 0 | `deny` since 0.1.0 (#961); most of the 301 went crate-private |
| `rs-rich-acp` | 0 | 0 | 0 | `deny` (0.1.0, #960 item 22) |
| `cornacai` | 0 | 0 | 0 | `deny` since 0.1.0 (#962); its library is `app`, `Options`, `Launch` and `Handle`, the rest crate-private |

What is left, by kind and by file (all features):

| crate | mostly | most in |
|---|---|---|
| `rs-rich` | 113 struct fields, 38 variants, 33 methods, 22 associated functions, 16 constants | `box.rs` 45, `protocol.rs` 33, `console.rs` 33, `pretty.rs` 15, `progress.rs` 12 |
| `rs-rich-ext` | 565 struct fields, 232 variants, 216 methods, 68 associated functions, 43 constants, 13 structs | `qa/fuzz.rs` 62, `event.rs` 55, `document/model.rs` 52, `cli_doc/spec.rs` 50, `palette/material.rs` 43 |
| `rs-rich-interact` | 141 methods, 84 struct fields, 73 associated functions, 58 variants | `event.rs` 46, `compose.rs` 32, `host.rs` 24, `edit.rs` 21, `overlay.rs` 19 |
| `rs-rich-intuituive` | 127 variants, 122 struct fields, 52 methods, 18 associated functions, 17 associated constants | `app.rs` 44, `border.rs` 40, `a11y.rs` 23, `sprite.rs` 18, `datetime.rs` 14 |
| `noctiluca` | 211 struct fields, 49 variants, 29 methods, 11 associated functions | `model.rs` 77, `engine.rs` 47, `tab.rs` 37, `config.rs` 32, `args.rs` 16 |

**Core.** `crates/rich` is the faithful port: its doc comments follow
upstream's docstrings, and [AGENTS.md](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/AGENTS.md) keeps changes to
it to what an upstream sync brings. A crate-level lint attribute changes
no behaviour, but documenting 222 items that upstream leaves bare is a
port question, so 0.0.25 only counts them; the review decides how core
meets "every public item is documented" (writing them, or allowing
the lint on the items upstream has no docstring for).

**Decided (2026-12-04, #949 item 15):** core writes docs for every item,
following upstream's docstrings where they exist; only `Box`'s glyph fields
are documented as a group under a scoped `allow`. Done on the review's
branch: 204 items (re-counted there), and `#![deny(missing_docs)]` is on.

**Decided (2026-12-04, #950 item 17):** rs-rich-plugin-api is still at
zero, and its lint is `deny`; its `Exports`, `ComponentContext` and
`LinkedPlugin` gained `Debug`.

**Decided (2026-12-04, #951 item 12):** rs-rich-macros is still at zero,
and its lint is `deny`; each macro documents its full grammar with a
runnable example, through a path-only dev-dependency on rs-rich-ext.

**Decided (2026-12-04, #952 item 23; the API PR):** rs-rich-ext documents
every public item and its lint is `deny`: 1,121 items with every feature
on, re-counted after the structure PR's moves (533 struct fields, 236
variants, 217 methods, 68 associated functions, 42 constants, 10 structs,
9 enums, 4 associated constants, 2 functions). The 47 public types without
`Debug` gained it, feature-gated items carry docs.rs badges
(`doc(cfg)` under `--cfg docsrs`), and the crate docs have a features
table.

**Decided (2026-12-05, #953 item 20):** rs-rich-marketplace is still at
zero, and its lint is `deny`. Runnable doctests (over the golden documents
in `tests/formats/`) cover the crate root, `KeySet`, `verify_index`,
`read_listing`, `resolve`, `Installer::install`, `InstallDir::load`,
`Lockfile` and `AgentList`; the README is compiled as doctests too, and
`HttpsTransport` carries a docs.rs badge (`doc(cfg)` under `--cfg docsrs`).

**Decided (2026-12-05, #954 item 21):** rs-rich-art is still at zero, and
its lint is `deny`. Every renderable, `Picture`, `Pacer`, `diff`,
`FigletFont::parse` and the decoder have runnable doctests (the four
`no_run` examples now run), the README is compiled as doctests, and every
feature-gated item carries a docs.rs badge.

**Decided (2026-12-06, #955 item 23; the API-shape PR):** rs-rich-micro is
still at zero, and its lint is `deny`. The modules made private by item 15
moved their docs into crate-doc sections (Registry, Markup with the grammar,
Placeholders and renderers, Two-row assets, Drawing on a terminal), joined
by Features, Types and traits, Format, Limits, Environment, Dependencies
and In-process protocol. The drawing example runs (it was `no_run`),
`MicroRoots`, `MicroView`, `ImageCache`, `Collision` and `MicroError` have
runnable examples, the README is compiled as doctests, and
`MarkdownView`/`MicroView` gained `Debug`.

**Decided (2026-12-06, #956 item 27):** rs-rich-record is still at zero,
and its lint is `deny`, with every feature and with none. The crate root,
`Terminal`, `Snapshot`, `Theme`, `Formats`, `Look`, `Pattern`, `Mask`,
`Press`, `Provenance`, `is_valid_stem`, `segments_png` and
`Snapshot::to_png` have runnable doctests (the recording examples stay
`no_run`: they need a PTY); the README is compiled as doctests, and every
feature-gated item carries a docs.rs badge.

**Decided (2026-12-06, #957 item 28):** rs-rich-interact documents every
public item (252 written on the review's branch, with every feature; the
count had fallen from 363 as `host` and `control` left) and its lint is
`deny`, with every feature, the default and none; every public type is
`Debug` (`missing_debug_implementations` warned). The crate root, `Key`,
`Session`, `PluginView`, `PushBackend`, `EventLoop` and the components keep
runnable doctests; the README is compiled as doctests; every
feature-gated item carries a docs.rs badge, and the crate docs have a
features table.

**Decided (2026-12-06, #958 item 26; the API-mechanics PR):**
rs-rich-intuituive documents every public item and its lint is `deny`
(345 items re-counted there with every feature, after the structure PR's
moves: variants, fields, the border sets and easings, the option structs'
methods), with every feature, the default and none; every public type is
`Debug` (`missing_debug_implementations` warned). The crate root (a
headless twin of the `no_run` example), `Signal`, `Memo`, `Ctx`, `Driver`,
`Node`, `Theme`, `Stylesheet`, `log::Log` and `Size` have runnable
doctests; every feature-gated item carries a docs.rs badge, `wav` joins
the docs.rs features and `audio`, which docs.rs cannot build, is named by
hand; the crate docs have Features and Names sections, and
`cargo doc -D warnings` is clean.

**Decided (2026-12-06, #960 item 22):** rs-rich-acp is still at zero, and
its lint is `deny`, with the `unstable` feature and without. The crate
root, `Client`, `Connection`, `ConnectionOptions`, `Workspace`,
`Terminals`, `fs` and `ToolCall::from_update` have runnable doctests,
driven by the fake agent instead of `no_run`; the README is compiled as
doctests. The crate docs carry Stability, Limits and "What this crate
enforces" sections.

**Decided (2026-12-08, #967; the documentation PR):** all fifteen deny
`missing_docs` and `missing_debug_implementations`, listed as data in
[`api/stable.toml`](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/api/stable.toml). The
only exception is core's `Box` (an `expect` with a reason); noctiluca's
and cornacai's module-level allows went, and the 157 items they hid from
the lint are documented. Core gained `Debug` on 63 types. Every exception
and `#[doc(hidden)]` item is listed with its reason in
`api/docs-exceptions.toml`, which `scripts/check_docs_policy.py` checks
both ways; the rustdoc lints are `[workspace.lints.rustdoc]`, and CI's
`docs` job builds each crate's docs.rs configuration with `-D warnings`.

The paragraph below is the groundwork's.

Ten of the fifteen are at zero with the lint on. For 0.1.0, the order
that costs least: noctiluca, rs-rich-intuituive and rs-rich-interact
(three hundred or so each, mostly fields and variants), then
rs-rich-ext, the largest by far, and core once the review has decided
how.

## Foreign types in the public APIs

Stage 3's public-dependency review goes through this list: for each
type, hide it behind one of ours, or keep it behind a feature documented
as following that dependency's major version.

Read from the API snapshots (`api/<crate>.txt`, made with every feature
on except for rs-rich-cli, whose snapshot is its default build) at
`3514d742`. A foreign type is any path whose crate is not `std`, `core`,
`alloc` or a workspace crate. Versions are those in `Cargo.lock`. "In the
API" says when the type is there: always, or only with the features
named (the features that pull the dependency in); for a type that comes
through another crate, which one. Methods on primitive types (rs-rich-ext's
`str::accessible_text`, rs-rich-intuituive's `f64::stepped`) are our
extension traits' impls, not foreign types, and are left out.

What stands out:

- **Core** exposes two: `compact_str::CompactString` (`Segment::text`,
  `Color::name`, and its re-export, decided in 0.0.23) and
  `serde_json::Value` (`Json::from_data`, `PrettyValue::from`). `syntect`
  and `pulldown-cmark`, which the plan expected to be the main cases, are
  not in core's public API: the snapshot names neither.
- **Whole crates re-exported:** `rich_art::image` (`pub use image`, which
  rs-rich-micro and rs-rich-intuituive reach `image`'s types through) and
  `rich_marketplace::semver`.
- **serde:** rs-rich-acp (about 75 types) and rs-rich-ext (about 50)
  implement `Serialize` or `Deserialize`; the snapshots name the traits
  by the crate that defines them, `serde_core`, which `serde` re-exports.
  `serde_json::Value` is in seven of the fifteen crates.
- **Behind a feature already:** rs-rich-ext's `anyhow`, `log`, `tracing`,
  `toml` and `clap` adapters, rs-rich-interact's `termion` and `termwiz`
  converters, rs-rich-marketplace's `ureq` (its `http` feature), and
  rs-rich-embed's `serde_json` (`chrome`).
- **Always on:** rs-rich-interact's `crossterm::event::Event`,
  rs-rich-embed's and rs-rich-record's `vt100` screens and mouse modes,
  rs-rich-embed's `portable_pty::ExitStatus` conversion, rs-rich-record's
  `fancy_regex::Regex` in tape masks, and rs-rich-plugin-api's
  `inventory::Collect`, which `export_plugin!` needs.
- **None:** rs-rich-macros, rs-rich-cli and cornacai.

### By crate

#### rs-rich

| foreign crate | version | in the API | type | items |
|---|---|---|---|---|
| `compact_str` | 0.9.1 | always | `compact_str::CompactString` | `Color::name`, `Segment::text`, `color::Color::name`, `segment::Segment::control`, and 2 more |
| `serde_json` | 1.0.154 | always | `serde_json::value::Value` | `impl From for pretty::PrettyValue`, `json::Json::from_data`, `pretty::PrettyValue::from` |

**Decided (2026-12-04, #949 items 13 and 14):** both stay, and the crate
docs say core follows `compact_str`'s major version and `serde_json` 1.x.

#### rs-rich-plugin-api

| foreign crate | version | in the API | type | items |
|---|---|---|---|---|
| `inventory` | 0.3.25 | always (the default `contract` feature) | `inventory::Collect` | `impl Collect for LinkedPlugin` |

**Decided (2026-12-04, #950 items 13, 14 and 19):** both public
dependencies stay, and the crate docs say it follows `rs-rich`'s major
and `inventory` 0.3's: a major of either is a major of rs-rich-plugin-api,
and a new `PLUGIN_API_VERSION`. Both are optional, under the default
`contract` feature; without it the crate is the runtime ABI and
`is_valid_name`, with no dependency.

#### rs-rich-macros

No foreign type.

**Decided (2026-12-04, #951 items 4, 15 and 16):** no public dependency.
`syn` moved from 3 to 2, shared with most of the ecosystem, and
`proc-macro-crate` 3 joined (it finds rs-rich-ext under the name the
caller's `Cargo.toml` gives it); `tests/dependencies.rs` pins the list.
No Cargo features. rs-rich-ext requires the crate at its exact version
(item 6).

#### rs-rich-ext

| foreign crate | version | in the API | type | items |
|---|---|---|---|---|
| `anyhow` | 1.0.104 | feature `anyhow` | `anyhow::Error` | `diagnostic::Diagnostic::from_anyhow` |
| `clap_builder` | 4.6.7 | `clap` | `clap_builder::Error` | `cli_doc::CliError::from_clap`, `cli_doc::clap::ParseExit::error` |
| `clap_builder` | 4.6.7 | `clap` | `clap_builder::builder::command::Command` | `cli_doc::CliError::from_clap`, `cli_doc::CommandSpec::from_clap`, `cli_doc::clap::parse_or_exit_with_spec`, `cli_doc::clap::parse_or_exit`, and 4 more |
| `clap_builder` | 4.6.7 | `clap` | `clap_builder::parser::matches::arg_matches::ArgMatches` | `cli_doc::clap::parse_or_exit_with_spec`, `cli_doc::clap::parse_or_exit`, `cli_doc::clap::try_parse_from`, `cli_doc::clap::try_parse_with_spec`, and 1 more |
| `log` | 0.4.35 | feature `log` | `log::LevelFilter` | `adapters::LogAdapter::new` |
| `log` | 0.4.35 | feature `log` | `log::Log` | `impl Log for adapters::LogAdapter` |
| `log` | 0.4.35 | feature `log` | `log::Metadata` | `adapters::LogAdapter::enabled` |
| `log` | 0.4.35 | feature `log` | `log::Record` | `adapters::LogAdapter::log` |
| `serde_core` | 1.0.229 | `serde` (the derive's traits live in `serde_core`) | `serde_core::de::Deserialize` | `impl Deserialize for diff::test_report::Case`, `impl Deserialize for diff::test_report::Status`, `impl Deserialize for diff::test_report::Suite`, `impl Deserialize for diff::test_report::TestRun`, and 23 more |
| `serde_core` | 1.0.229 | `serde` (the derive's traits live in `serde_core`) | `serde_core::de::Deserializer` | `diff::test_report::Case::deserialize`, `diff::test_report::Status::deserialize`, `diff::test_report::Suite::deserialize`, `diff::test_report::TestRun::deserialize`, and 23 more |
| `serde_core` | 1.0.229 | `serde` (the derive's traits live in `serde_core`) | `serde_core::ser::Error` | `impl Error for data::DataError` |
| `serde_core` | 1.0.229 | `serde` (the derive's traits live in `serde_core`) | `serde_core::ser::Serialize` | `data::from_serialize`, `data::json`, `data::print_json_to`, `data::print_json`, and 56 more |
| `serde_core` | 1.0.229 | `serde` (the derive's traits live in `serde_core`) | `serde_core::ser::Serializer` | `a11y::contrast::Deficiency::serialize`, `a11y::contrast::Finding::serialize`, `a11y::contrast::FindingKind::serialize`, `a11y::contrast::Severity::serialize`, and 45 more |
| `serde_json` | 1.0.154 | feature `data`, `test-report`, `testing` | `serde_json::error::Error` | `testing::SnapshotError` |
| `serde_json` | 1.0.154 | feature `data`, `test-report`, `testing` | `serde_json::error::Result` | `qa::lint::LintReport::from_json` |
| `serde_json` | 1.0.154 | feature `data`, `test-report`, `testing` | `serde_json::value::Value` | `data::Node::from`, `data::Node::to_json`, `deps::DepGraph::from_value`, `deps::audit::AdvisoryReport::from_cargo_audit_value`, and 17 more |
| `toml` | 1.1.6+spec-1.1.0 | feature `toml` | `toml::value::Value` | `table::rules::StyleRules::from_toml_value` |
| `tracing-core` | 0.1.36 | `tracing` / `tracing-subscriber` | `tracing_core::event::Event` | `adapters::EventLayer::on_event` |
| `tracing-core` | 0.1.36 | `tracing` / `tracing-subscriber` | `tracing_core::span::Attributes` | `adapters::EventLayer::on_new_span` |
| `tracing-core` | 0.1.36 | `tracing` / `tracing-subscriber` | `tracing_core::span::Id` | `adapters::EventLayer::on_close`, `adapters::EventLayer::on_new_span`, `adapters::EventLayer::on_record` |
| `tracing-core` | 0.1.36 | `tracing` / `tracing-subscriber` | `tracing_core::span::Record` | `adapters::EventLayer::on_record` |
| `tracing-core` | 0.1.36 | `tracing` / `tracing-subscriber` | `tracing_core::subscriber::Subscriber` | `impl Layer for adapters::EventLayer` |
| `tracing-subscriber` | 0.3.23 | feature `tracing` | `tracing_subscriber::layer::Layer` | `impl Layer for adapters::EventLayer` |
| `tracing-subscriber` | 0.3.23 | feature `tracing` | `tracing_subscriber::layer::context::Context` | `adapters::EventLayer::on_close`, `adapters::EventLayer::on_event`, `adapters::EventLayer::on_new_span`, `adapters::EventLayer::on_record` |
| `tracing-subscriber` | 0.3.23 | feature `tracing` | `tracing_subscriber::registry::LookupSpan` | `impl Layer for adapters::EventLayer` |

**Decided (2026-12-04, #952 items 1, 14 and 17; the structure PR):** a
major of rs-rich, rs-rich-plugin-api or rs-rich-macros is a major of
rs-rich-ext (crate docs and README); rs-rich is not re-exported, and
`transform::TextTransform`, a third path to plugin-api's trait, is gone.
chrono, zip and flate2 left with the file-manager modules (item 1), to
rs-rich-intuituive's `files` and `archive` features; none was public here.
Paths in the table above are as of the groundwork: `table::rules` and the
others moved by item 17 are where `api/rs-rich-ext.txt` now has them. The
third-party policy (#952 items 15 and 16) is the API PR's.

**Decided (2026-12-04, #952 items 15 and 16; the API PR):** the
third-party types above stay, behind their features, and the crate docs
and README say each follows its crate's major: anyhow 1, clap 4 (the
snapshot names `clap_builder`, which `clap` re-exports), log 0.4, tracing
0.1 with tracing-subscriber 0.3, serde and serde_json 1, toml 1. An
incompatible major of any is an rs-rich-ext major; a breaking release of a
0.x one can be added beside the old under a feature of its own.
`tests/dependencies.rs` pins which dependencies are public and at which
major, and lists the private ones, so a new dependency fails until it is
classified. Serialized forms keep their field names and enum tags within
a major (new fields may appear), and `RenderSnapshot` changes only through
its `schema_version`. `testing::SnapshotError` is no longer an alias of
`serde_json::Error` but a type of its own with that error as its source.

**Item 13 (`Send` and `Sync`), what was done and what was not.**
`ExtensionRegistry` and `data::Selectors` became `Send + Sync` (the
highlighter factory closure and `Selector`/`SelectorBackend` are
`Send + Sync`), and `dsp::Mix` and `env_inspect::PathView` became `Sync`
(a mix's sources and a path view's probe are `Send + Sync`); all four
changes are local to rs-rich-ext, and `tests/auto_traits.rs` pins them.
`layout::LayoutNode` and `layout::Overflowing` were left `Send` only on
the API PR, for the maintainer to look at again: each held a
`Box<dyn Renderable + Send>`, the box core's wrapping renderables held
since #949 item 11, and `+ Sync` on those boxes alone would have shut core's
`Send`-only wrappers out of a layout leaf.

**Decided (2026-12-05, #952):** four decisions, taken together.

1. `Renderable` itself is `Send + Sync` (supertraits in `rich::protocol`),
   and every box and `Arc` of one is back to a plain `Box<dyn Renderable>` /
   `Arc<dyn Renderable>`, undoing #971's `+ Send` bounds. Every renderable is
   then `Send + Sync`, core's wrappers (`Panel`, `Padding`, `Align`,
   `VerticalCenter`, `Constrain`, `Styled`, `Layout`, `Screen`,
   `LiveRender`) and `ScreenContext` included, and so are `LayoutNode` and
   `Overflowing`; `tests/auto_traits.rs` in both crates pins it.
2. `Highlighter` is `Send + Sync` too. `Console::add_highlighter` takes a
   plain `Box<dyn Highlighter>`, and core's `LockedHighlighter` (a `Mutex`
   around each added highlighter) is gone, so threads sharing a console no
   longer serialize on highlighting. `HighlighterFactory` and rs-rich-ext's
   `register_highlighter` follow. `CodeHighlighter` and `FenceRenderer`
   were `Send + Sync` already and are held in an `Arc` with no lock, so
   they needed nothing.
3. rs-rich-plugin-api's `PluginComponent` is `Send + Sync`, reversing #950
   item 12, uniform with `Renderable`. No component in the workspace or
   rs-rich-py needed a change (rs-rich-interact's components, which keep
   `Cell` scroll caches, do not implement it).
4. Core's render-time `Cell`s are atomics (`render_state.rs`: `f64`s as
   their bits): `Spinner`'s clock, `LiveRender`'s shape and `Live`'s frame
   shape. What no atomic holds (the remaining-time and custom columns'
   caches, which are maps, and `Live`'s frame stash, a rendered snapshot)
   is behind an uncontended `Mutex`. A spinner's trailing renderable is an
   `Arc<dyn Renderable>` with no lock. docs/PORTING.md's "Performance
   notes" records why, so an upstream sync does not restore the `Cell`s;
   measured, a render is as fast as before.

Elsewhere: intuiTUIve's `big_text` font is an `Arc` (was an `Rc`). The
generic renderables (`fidelity::Adaptive`, `StreamingTable`,
`VirtualTable`, rs-rich-data's `ResultSet`, and `derive(RichRecord)` on a
generic type) render where their parameters are `Send + Sync`.
`ConfigFileView`'s redactor is `Send + Sync`. `Inspect::new` takes a `Sync`
value: the report reads it as it renders, and collecting it eagerly in
`new` would freeze the depth before `.max_depth(..)` can change it; the
`inspect` function collects the report before printing and still takes
any `Inspectable`. rs-rich-py's `Mutex<CoreSpinner>`s stay: the frozen
Python classes replace their spinner through them. Recorded as
DIVERGENCES §55.

#### rs-rich-cli

No foreign type. **Decided (2026-12-06, #963 items 1 and 20):** rs-rich-cli
has no supported Rust API. Its contract is the `rich` command line (#964),
its files (`docs/formats/rich-config.md`,
`docs/formats/rich-marketplace-state.md`) and its environment table
(`cli_spec::ENVIRONMENT`). `run` and `run_embedded` are
`rich_cli::__private::{run, run_embedded}`, hidden and outside SemVer, for
the `rich` binary and rs-rich-py (released from the same commit); the public
API snapshot is empty. No public type, so no `non_exhaustive`, auto-trait
or sealed-trait items apply. Its Cargo features are the promise instead:
one table (README, `docs/cli.md#features`), `rich doctor`'s list checked
against `Cargo.toml`, `json-escape-safe` removed (item 4), `mmdc` no longer
changing the default backend (item 3).

**Decided (2026-12-06, #964):** the command line's contract is
[`docs/cli-contract.md`](../cli-contract.md): rich-cli 1.8.1's options and
the stable-set commands are stable; `mermaid`, `dot`, `deps --graph`,
`schema --er` and Arrow input, `profile`, `--infer`, `--highlighter lumis`
and `serve` are experimental, labelled `(experimental)` in `--help` and the
reference and `"experimental": true` in reports, with no namespace and no
gate. Exit codes are a table (`--check`-style mismatches in 5, `error.kind`
for why within a class); the `--report json` envelope is version 1
(`schema_version`, `command`, `result`, `notices` as `{level, message}`),
exactly one on every exit, on stderr (`schemas/cli/report.schema.json`);
`--opt=value` is accepted everywhere through one shared tokenizer; a
deprecated flag warns for at least one minor; precedence is command line >
profile > `[defaults]` > environment > default. Tested by
`tests/contract.rs`, a table-driven exit-code test and `smoke_cli.py` in
CI. Still no public Rust type: the envelope and tokenizer are
crate-private (`report`, `cli_args`).

#### rs-rich-marketplace

| foreign crate | version | in the API | type | items |
|---|---|---|---|---|
| `http` | 1.5.0 | `ureq` | `http::response::Response` | `redirect::get_following` |
| `semver` | 1.0.28 | always | (the whole crate, re-exported) | `semver` |
| `semver` | 1.0.28 | always | `semver::Version` | `ListedVersion::version`, `Listing::version`, `Request::Exact` |
| `ureq` | 3.5.1 | feature `http` | `ureq::body::Body` | `redirect::get_following` |
| `ureq` | 3.5.1 | feature `http` | `ureq::error::Error` | `impl From for tls::TrustError`, `redirect::Deadline::remaining`, `redirect::get_following`, `tls::TrustError::bundled`, and 6 more |
| `ureq` | 3.5.1 | feature `http` | `ureq::tls::TlsConfig` | `tls::Trust::tls_config` |

**Decided (2026-12-05, #953 items 10, 11 and 12):** `ureq` and `http` leave
the API: `redirect` and `tls` are under a hidden `__private` module,
outside SemVer, and rs-rich-cli, their one user, requires the crate at its
exact version (`=0.1.0`, checked by `scripts/release.py plan`). `semver`
stays, re-exported whole, documented as following semver 1.x (`VersionReq`
joins `Version` in the API with listing schema 2's `requires.plugin_api`).
The crate's API names no type of rs-rich-plugin-api or rs-rich: a host
passes its versions to `Host::new`, and `compare_wasm_manifest` takes the
crate's own `WasmManifest`; rs-rich-plugin-api is no longer a dependency
(a dev-dependency only, to check the restated name rule) and rs-rich is a
private one (the theme check). So a major of either is not a major of the
marketplace crate. `tests/dependencies.rs` classifies every dependency.

#### rs-rich-art

**Decided (2026-12-05, #954 items 1 and 3):** `image` leaves the API.
rs-rich-art's own `Raster` replaces `DynamicImage` and `RgbaImage` in every
signature, and its `decode::DecodeError` replaces `ImageError`; `pub use
image` is gone and `image` is a private dependency. Conversions to and
from `image` 0.25's types sit behind the opt-in `image-interop` feature,
documented as following `image` 0.25 (a later `image` major gets a feature
of its own beside it). rs-rich and rs-rich-plugin-api stay public (a major
of either is a major of rs-rich-art); `tests/dependencies.rs` classifies
every dependency. The table below is the groundwork's, before the review.

| foreign crate | version | in the API | type | items |
|---|---|---|---|---|
| `image` | 0.25.10 | feature `avif`, `gif`, `iterm`, `kitty`, `picture`, `sixel` | (the whole crate, re-exported) | `image` |
| `image` | 0.25.10 | feature `avif`, `gif`, `iterm`, `kitty`, `picture`, `sixel` | `image::error::ImageError` | `ascii::AsciiArt::from_bytes`, `ascii::AsciiArt::from_path`, `block::BlockArt::from_path`, `gif::AnimatedArt::from_bytes`, and 6 more |
| `image` | 0.25.10 | feature `avif`, `gif`, `iterm`, `kitty`, `picture`, `sixel` | `image::images::buffer::RgbaImage` | `graphics::AnimationFrame::image`, `graphics::encode_png`, `graphics::fill_pixels`, `graphics::fit_to_cells`, and 5 more |
| `image` | 0.25.10 | feature `avif`, `gif`, `iterm`, `kitty`, `picture`, `sixel` | `image::images::dynimage::DynamicImage` | `ascii::AsciiArt::new`, `block::BlockArt::new`, `braille::BrailleArt::new`, `diff`, and 15 more |

#### rs-rich-micro

**Decided (2026-12-06, #955 items 13–15 and 25):** the public paths are
the crate root and the `package`, `pipeline`, `create`, `cache` and
`builtin` namespaces, one per type. Mode selection stays on rs-rich-ext's
`GraphicsEnvironment` (it carries reasons), and a test checks it agrees
with rs-rich-plugin-api's `TargetCapabilities` on rs-rich-ext's shared
detection table. `Limits` is `PackageLimits`, beside rs-rich-art's
`DecodeLimits` in the same files.

**Decided (2026-12-06, #955 item 12):** the `serde_json` row is closed:
`PackageSpec::manifest` returns the manifest's bytes, and `serde_json` is
a private dependency. rs-rich, rs-rich-ext, rs-rich-plugin-api and
rs-rich-art are public (a major of any is a major of rs-rich-micro, and a
major of rs-rich-micro is one of rs-rich-interact's and
rs-rich-intuituive's `micro` features); the `CellPixels` re-export is gone.
`tests/dependencies.rs` classifies every dependency.

**Decided (2026-12-05, #954 item 1):** the `image` rows are closed:
`pipeline::Magnified`, `Processed::still` and `Pipeline::process_image` name
rs-rich-art's `Raster`, and `image` is a private dependency of
rs-rich-micro's own. `serde_json` is unchanged.

| foreign crate | version | in the API | type | items |
|---|---|---|---|---|
| `image` | 0.25.10 | rs-rich-art's `pub use image` | `image::images::buffer::RgbaImage` | `pipeline::Magnified`, `pipeline::Processed::still` |
| `image` | 0.25.10 | rs-rich-art's `pub use image` | `image::images::dynimage::DynamicImage` | `pipeline::Pipeline::process_image` |
| `serde_json` | 1.0.154 | always | `serde_json::value::Value` | `create::PackageSpec::manifest` |

#### rs-rich-record

| foreign crate | version | in the API | type | items |
|---|---|---|---|---|
| `fancy-regex` | 0.19.2 | always | `fancy_regex::Regex` | `Recording::masks`, `Tape::masks`, `record::Recording::masks`, `tape::Pattern::Regex`, and 2 more |
| `vt100` | 0.16.2 | always | `vt100::screen::Screen` | `screen::Snapshot::from_screen`, `terminal::Terminal::screen` |

**Decided (2026-12-06, #956 items 15, 16 and 17):** both rows are closed.
`terminal::Screen` is a read-only view of the crate's own (size, cursor,
input and mouse modes as its own enums, cells with their clusters
resolved), `Terminal::screen` returns it, and `Snapshot::from_screen` is
crate-private; `tape::Pattern` and `tape::Mask` are opaque. vt100 and
fancy-regex are private dependencies, so a release of either is not a
major of rs-rich-record. rs-rich and rs-rich-ext stay public (`Segment`,
`TerminalTheme`, rs-rich-ext's frame): a major of either is a major of
rs-rich-record, and one of rs-rich-record is one of rs-rich-embed.
`tests/dependencies.rs` classifies every dependency. Features: `default =
["record"]`, `render` on its own, and the emulator with neither, which
rs-rich-embed takes; its `term.rs` reads the view. The tape's key names
stay a grammar of their own beside rs-rich-interact's (#957 item 9),
documented in `docs/formats/tape.md`, not unified.

#### rs-rich-interact

| foreign crate | version | in the API | type | items |
|---|---|---|---|---|
| `crossterm` | 0.29.0 | always | `crossterm::event::Event` | `event::from_crossterm_kitty`, `event::from_crossterm` |
| `serde_json` | 1.0.154 | feature `control`, `host` | `serde_json::value::Value` | `control::Reply`, `control::Request::args`, `control::Request::new`, `host::panes_of`, and 1 more |
| `termion` | 4.0.6 | feature `termion` | `termion::event::Event` | `event::from_termion` |
| `termwiz` | 0.23.3 | feature `termwiz` | `termwiz::input::InputEvent` | `event::from_termwiz_kitty`, `event::from_termwiz` |

**Decided (2026-12-06, #957 items 2 and 3):** the termion and termwiz rows
are closed: their converters are crate-private, and the features select a
backend only. The crossterm row stays, behind an opt-in `crossterm`
interop feature (`from_crossterm`, `from_crossterm_kitty` at the root),
documented as following crossterm 0.29; a default build names no backend
type. The `serde_json` row moved with `host` and `control` into Noctiluca,
their only user (`noctiluca::host`, `noctiluca::control::socket`), whose
own review is #961.

#### rs-rich-intuituive

**Decided (2026-12-05, #954 item 1):** the `image` row is closed:
`SpriteSheet::from_image` takes rs-rich-art's `Raster`, and intuiTUIve has
no `image` dependency (a dev-dependency only, for its tests).

**Decided (2026-12-06, #958 items 2 and 3):** the `tracing-core` row is
closed: `TracingFeed::install` and `install_tracing` return intuiTUIve's
own `log::InstallError`, with tracing's error as its `source()`. kasuari is
optional, behind the off-by-default `ratatui-layout` feature, and private.
rs-rich-interact is public through the curated `intuituive::interact`
module only (the event model, `Component` and its context, the session
and its backends, `keymap`, `caret`, `edit`, `edit_keys`, `datetime`,
`dates`, `headless`, `on_terminate`); its built-in components are no
longer re-exported. `pub use rich` stays. The crate docs' Dependencies and
SemVer section says so, and `tests/dependencies.rs` classifies every
dependency and checks the API snapshot for private crates' types. The
table below is the groundwork's, before the review.

**Decided (2026-12-06, #958 items 4–9 and 14–18):** no foreign type is
added. The archive bounds are intuiTUIve's own (`ExtractOptions`,
`Listing`, the `MAX_*` constants); `rustix` (its `fs` feature, for a trash
restore that never replaces a file) and `windows-sys` (its
`Win32_Storage_FileSystem` feature, for the Recycle Bin check) stay
private. `Stylesheet` is `Send + Sync`. The `__private` module the fuzz
targets use is `#[doc(hidden)]` and outside SemVer.

**Decided (2026-12-06, #958 items 10 and 19–28):** no foreign type is
added. `audio::AudioError` and `ThemeError` keep cpal's, hound's and
rich's errors behind `source()` (an opaque `dyn Error`), so a bump of
either is not a change of their types; `Ctx::set_keymap` returns
rs-rich-interact's `KeyError`, which the curated `interact::keymap`
already makes public.

| foreign crate | version | in the API | type | items |
|---|---|---|---|---|
| `image` | 0.25.10 | rs-rich-art's `pub use image` | `image::images::dynimage::DynamicImage` | `sprite_sheet::SpriteSheet::from_image` |
| `tracing-core` | 0.1.36 | `tracing` / `tracing-subscriber` | `tracing_core::dispatcher::SetGlobalDefaultError` | `log::TracingFeed::install`, `log::install_tracing` |

#### rs-rich-embed

**Decided (2026-12-06, #959 items 1 to 6):** every row is closed but
serde_json's, which stays as a promise. `keys` is private and the pane
reads rs-rich-record's own mouse modes, so vt100 is no dependency of
rs-rich-embed's at all; the `From<portable_pty::ExitStatus>` conversion is
crate-private. rs-rich-record (the emulator alone, no features),
portable-pty, tungstenite, image (JPEG only), command-fds (`~0.3.3`, the
reviewed patch pinned by a test), libc and win32job are private, so a
release of rs-rich-record is no longer a major of rs-rich-embed.
serde_json is public with `chrome` (`DevTools::call`,
`DevToolsEvent::params`, `ChromeEngine::key_events`), follows serde_json
1.x, and is declared plainly, without the workspace's `preserve_order` and
`float_roundtrip`. rs-rich and rs-rich-intuituive (and through it
rs-rich-interact's `Key` and `Mouse`) are public. The crate docs' Dependencies
and SemVer section says so, and `tests/dependencies.rs` classifies every
dependency. The table below is the groundwork's, before the review.

| foreign crate | version | in the API | type | items |
|---|---|---|---|---|
| `portable-pty` | 0.9.0 | always | `portable_pty::ExitStatus` | `ExitStatus::from`, `impl From for ExitStatus` |
| `serde_json` | 1.0.154 | feature `chrome` | `serde_json::value::Value` | `DevToolsEvent::params`, `chrome::DevTools::call`, `chrome::DevToolsEvent::params`, `chrome::key_events` |
| `vt100` | 0.16.2 | always | `vt100::screen::MouseProtocolEncoding` | `keys::mouse_bytes` |
| `vt100` | 0.16.2 | always | `vt100::screen::MouseProtocolMode` | `keys::mouse_bytes` |

#### noctiluca

**Decided (2026-12-06, #961 items 3 and 19):** every row is closed. `Engine`
is sealed and the model, the control socket and the other modules that
named `serde_json` are crate-private, so no foreign type is in the API:
serde_json, image, toml, toml_edit, rs-rich, rs-rich-art, rs-rich-ext and
libc are private, rs-rich-intuituive is public (`app::app` returns its
`App`), and an rs-rich-embed major is a Noctiluca major. The crate docs'
Dependencies and SemVer section says so, and `tests/dependencies.rs`
classifies every dependency. The table below is the groundwork's.

**Decided (2026-12-05, #954 item 1):** the `image` rows are closed:
`pixel_view::{Screen::take, rgba}` take and give rs-rich-art's `Raster`;
`image` stays a private dependency of Noctiluca's own.

| foreign crate | version | in the API | type | items |
|---|---|---|---|---|
| `image` | 0.25.10 | always | `image::images::buffer::RgbaImage` | `pixel_view::Screen::take`, `pixel_view::rgba` |
| `serde_json` | 1.0.154 | always | `serde_json::value::Value` | `control::ActionArgs::args`, `control::call`, `control::find_rows`, `control::handle`, and 6 more |

#### rs-rich-acp

**Decided (2026-12-06, #960 item 11):** the rows stay, as a promise:
serde and serde_json are the protocol here, documented as public in the
crate docs' Stability section (a major of either is a major of
rs-rich-acp), and `tests/dependencies.rs` classifies every dependency.
`serde_json` is taken without `preserve_order` (and `float_roundtrip`), so
depending on rs-rich-acp no longer changes a program's `Map` order. The
table below is the groundwork's, before the review.

| foreign crate | version | in the API | type | items |
|---|---|---|---|---|
| `serde_core` | 1.0.229 | `serde` (the derive's traits live in `serde_core`) | `serde_core::de::Deserialize` | `impl Deserialize for AgentCapabilities`, `impl Deserialize for AudioContent`, `impl Deserialize for AuthMethodId`, `impl Deserialize for AuthMethod`, and 71 more |
| `serde_core` | 1.0.229 | `serde` (the derive's traits live in `serde_core`) | `serde_core::de::DeserializeOwned` | `Connection::request`, `impl<R: serde_core::de::DeserializeOwned> Pending<` |
| `serde_core` | 1.0.229 | `serde` (the derive's traits live in `serde_core`) | `serde_core::de::Deserializer` | `AgentCapabilities::deserialize`, `AudioContent::deserialize`, `AuthMethod::deserialize`, `AuthMethodId::deserialize`, and 71 more |
| `serde_core` | 1.0.229 | `serde` (the derive's traits live in `serde_core`) | `serde_core::ser::Serialize` | `Connection::notify`, `Connection::request`, `impl Serialize for AgentCapabilities`, `impl Serialize for AudioContent`, and 73 more |
| `serde_core` | 1.0.229 | `serde` (the derive's traits live in `serde_core`) | `serde_core::ser::Serializer` | `AgentCapabilities::serialize`, `AudioContent::serialize`, `AuthMethod::serialize`, `AuthMethodId::serialize`, and 71 more |
| `serde_json` | 1.0.154 | always | `serde_json::error::Error` | `Error::Json`, `Error::from`, `impl From for Error` |
| `serde_json` | 1.0.154 | always | `serde_json::value::Value` | `AgentCapabilities::session_capabilities`, `AudioContent::annotations`, `AvailableCommand::input`, `Client::ext_method`, and 17 more |

#### cornacai

No foreign type. **Decided (2026-12-06, #962 items 1 and 27):** the library
is `cornacai::{app, Options, Launch, Handle}`; it names intuiTUIve's `App`,
rs-rich-acp's `Transcript` and rs-rich-embed's `TerminalPane`, so a major
of any of them is a Cornacai major, as the crate docs' Dependencies and
SemVer section says. rs-rich-marketplace (taken with a caret requirement,
not the workspace's exact pin), rs-rich-ext, serde_json, toml, toml_edit and
pulldown-cmark are private; `tests/dependencies.rs` classifies every
dependency.

## The Python package (#965)

**Decided (2026-12-08, #965; every recommendation accepted except item 7,
which the maintainer changed):** the `rs-rich` wheel (`crates/rich-py`)
gets its own promises, written down in `docs/python/stability.md`,
`errors.md` and `threads.md`.

- **Stable and provisional (items 1 to 3).** A name is stable when every
  crate it exposes is stable. `rs_rich.data`, `rs_rich.diagram`,
  `rs_rich.mermaid`, lumis and `rs_rich.tui`'s five serving names are
  provisional: one table, `rs_rich._stability.PROVISIONAL`, a module-level
  `__stability__ = "provisional"`, the first docstring line, and a badge on
  each API reference page, held equal by `tests/test_stability.py`. No
  warning is raised. `rs_rich._native` is private.
- **Rich's surface (items 4, 5).** `tests/test_rich_surface.py` walks the
  real Rich 15.0.0's modules and checks every public name and its
  parameters at the same `rs_rich` path; the 60 differences are in
  `rich-surface-allowlist.txt`, each with its reason, and the test fails
  on an entry no longer needed. `rs_rich.cells`, `filesize`, `ansi`,
  `protocol`, `abc`, `color_triplet` and `region` were added (core already
  had them); `control`, `default_styles`, `diagnose`, `file_proxy`,
  `jupyter`, `palette`, `repr`, `scope` and `themes` are listed under
  compatibility.md's "Not covered".
- **Pythons (items 6, 7, 12 to 14).** CPython 3.11 is the minimum
  (`abi3-py311`); 3.14t is supported: `#[pymodule(gil_used = false)]`,
  a `cp314t` wheel per platform (rab `command` artifacts running
  `scripts/build_free_threaded_wheel.py`, since rab's maturin artifacts
  build abi3 only) and the whole suite on 3.14t in CI. The stubs use
  `X | None` and builtin generics; classifiers list each version.
- **Threads (items 8, 15 to 17).** `ThreadBound`, `Shared`'s home thread,
  `Orphan`/`ORPHANS` and `Host`'s `unsafe impl`s are gone (core's
  `Renderable` and rich-ext's registry are `Send + Sync` since #977), so a
  render hook's item prints on any thread; `AssertSend` stays.
  `tests/test_threads.py` pins each row of the threads page.
- **SemVer and deprecation (item 9).** `DeprecationWarning` for a minor
  and six months; `scripts/python_api_diff.py` compares the stubs and every
  `__all__` with the last `python-v…` tag at release (rab.yml's Linux
  x86-64 test), failing a stable removal outside a major bump. The first
  deprecation: `MicroRegistry(trust_project=)` for `project_trusted=`.
- **Exceptions (items 10, 18).** `RichError` is the base of all 55 classes
  (the two `ValueError`s derive from both); `kind` on `MicroError`,
  `DotError`, `DiagramLayoutError`, `DataSourceError`, `InteractError` and
  `FigletFontError`; a Rust `source()` chain in `__notes__`, an
  `OSError` as `__cause__` for I/O. The port's own messages show terminal
  and bidi controls as escapes. `tests/test_errors.py` holds the classes,
  bases and kinds equal to `docs/python/errors.md`.
- **Packaging (items 11, 21 to 23).** No extras; lumis and mmdc in source
  builds only. PEP 639 `license`/`license-files` with `LICENSE` and a
  generated `THIRD_PARTY.md` (`scripts/gen_python_notices.py`, checked in
  CI). The 0.x crates carry `version = "0.1"` beside their path. Wheels for
  musllinux x86-64 and aarch64 and Windows arm64; a CI job builds from the
  sdist.
- **Tests (item 24).** The suite runs on Linux with 3.11 and 3.15, on
  macOS and Windows with 3.15, and on 3.14t; stubtest on 3.11 and 3.15.
- **Cleanups (item 20).** `rs_rich.inspect`'s dead fallback, redact's
  "experimental", `FigletFont.from_path` through rs-rich-art's
  `from_bytes` (and a 4 MiB cap, `kind="too_large"`), a Pillow image's
  size checked before it is copied, `MicroRegistry.rejected` as
  `MicroRejected` records.

