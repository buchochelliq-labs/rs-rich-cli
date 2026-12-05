# The rs-rich guide

rs-rich brings Python's [rich](https://github.com/Textualize/rich) to Rust:
styled text, tables, trees, progress bars, syntax highlighting, Markdown and more
in the terminal, plus exports to HTML and SVG. On top of that faithful core it
adds Rust-first extensions (diagnostics, structured data, CLI authoring,
diffs, test tooling, capability detection, accessibility, tracing spans,
workflow renderables and charts), graph diagrams, interactive components,
micro assets, image and GIF art, and the `rich` command-line tool.

This guide walks through all of it. Every code sample on these pages is taken
from an example program that CI compiles, and every screenshot is that program's
real output, exported to SVG by the library itself.

| Section | Crate | What it covers |
|---|---|---|
| ![](../assets/rs-rich/core.svg){ .rs-icon width="20" } [Core](core/index.md) | `rs-rich` | The faithful port of rich: console, markup, tables, layout, progress, Markdown, export |
| ![](../assets/rs-rich/ext.svg){ .rs-icon width="20" } [Extensions](ext/index.md) | `rs-rich-ext` | Everything added on top: diagnostics, structured data, charts, workflows, QA tooling |
| ![](../assets/rs-rich/art.svg){ .rs-icon width="20" } [Art](art/index.md) | `rs-rich-art` | Banners, images, GIFs and image diffs |
| ![](../assets/rs-rich/interact.svg){ .rs-icon width="20" } [Interactive](interact/index.md) | `rs-rich-interact` | Pickers, inputs, forms, pagers and explorers |
| ![](../assets/rs-rich/ratatui.svg){ .rs-icon width="20" } [Using rich with ratatui](ratatui.md) | `rs-rich-ratatui` | Rich renderables as ratatui widgets, and back |
| ![](../assets/rs-rich/diagram.svg){ .rs-icon width="20" } [Diagrams](diagram/index.md) | `rs-rich-diagram` | Graphs, Mermaid flowcharts and DOT sources |
| ![](../assets/rs-rich/data.svg){ .rs-icon width="20" } [Data and schemas](data/index.md) | `rs-rich-data` | CSV, JSON Lines and Arrow sources, profiles and schemas |
| ![](../assets/rs-rich/micro.svg){ .rs-icon width="20" } [Micro assets](micro/index.md) | `rs-rich-micro` | Emoji-sized inline images |
| ![](../assets/rs-rich/cli.svg){ .rs-icon width="20" } [The rich CLI](cli/index.md) | `rs-rich-cli` | The `rich` command |
| ![](../assets/rs-rich/contributing.svg){ .rs-icon width="20" } [Write a plugin](write-a-plugin.md) | `rs-rich-plugin-api` | A sandboxed WASM plugin, from the template to the marketplace |

<div class="rs-subsite" markdown>

![intuiTUIve's mark](../assets/intuituive/mark.svg){ .rs-mark width="48" }

<div markdown>

**Built on rs-rich: [intuiTUIve](intuituive/index.md)** (`rs-rich-intuituive`),
the framework for full terminal apps. It has its own section, after this
guide: signals, a retained tree of nodes, widgets, and only the changed
cells redrawn.

</div>

</div>

<div class="rs-subsite noct-subsite" markdown>

![Noctiluca's logo](../assets/noctiluca/logo.svg){ .rs-mark width="48" }

<div markdown>

**Built on intuiTUIve: [Noctiluca](noctiluca.md)** (`noctiluca`), a web
browser for the terminal. Chrome runs the page; Noctiluca draws it in
cells, with link hints, keywords and keys of your own for each site.

</div>

</div>

A Markdown document from the core, a dashboard of `rs-rich-ext` charts in a
core `Layout`, and an `rs-rich-interact` explorer searching a YAML file:

![A Markdown document with a heading, inline styles, lists, a quote, a table and a code block](../media/guide/guide_code-markdown.svg)

??? example "The code: Markdown (core)"

    ```rust
    --8<-- "crates/rich/examples/guide_code.rs:markdown"
    ```

![Two KPI cards, a status matrix and a timeline in a Layout](../media/guide/guide_charts-dashboard.svg)

??? example "The code: a dashboard of charts (rs-rich-ext)"

    ```rust
    --8<-- "crates/rich-ext/examples/guide_charts.rs:dashboard"
    ```

![A data explorer filtered by port, with the path to the focused node and a preview](../media/guide/guide_explorers-explorer-search.svg)

??? example "The code: a data explorer (rs-rich-interact)"

    ```rust
    --8<-- "crates/rich-interact/examples/guide_explorers.rs:explorer"
    ```

## The pieces

| Crate | Import as | What it gives you | Guide |
|---|---|---|---|
| [`rs-rich`](https://crates.io/crates/rs-rich) | `rich` | The core: `Console`, markup, `Text`, `Style`, tables, panels, trees, columns, layout, progress, live displays, Markdown, syntax, JSON, logging, prompts, export. A line-for-line port of rich 15.0.0, proven byte-for-byte against it. | [Core](core/index.md) |
| [`rs-rich-ext`](https://crates.io/crates/rs-rich-ext) | `rich_ext` | Everything that is not in upstream rich: diagnostics, hyperlinks, logging adapters and tracing spans, structured data, CLI authoring, diffs, test and QA tooling, capability detection, accessibility, workflow renderables (commands, task trees, transfers, countdowns, notifications, tables, badges, size bars, formatters, experimental redaction), charts (sparklines, bars, line charts, gauges, heatmaps, status matrices, KPI cards, timelines), and Cargo dependency and JSON Schema trees. Mostly opt-in features. | [Extensions](ext/index.md), [Charts](ext/charts.md) |
| `rs-rich-plugin-api` (new in 0.0.12) | `rich_plugin_api`, or `rich_ext::plugin` | The plugin contract: implement `Plugin` to add highlighters, code highlighters, themes, box styles, source and fence renderers, transforms and components. Depends on core only. | [Plugins](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/PLUGINS.md) |
| `rs-rich-lumis` (new in 0.0.12) | `rich_lumis` | The lumis syntax highlighter (tree-sitter, over 100 languages, 250+ Neovim themes, plus `ansi_dark`/`ansi_light`), for `Syntax`, Markdown or the plugin host. | [Plugins](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/PLUGINS.md) |
| `rs-rich-mermaid` (new in 0.0.12) | `rich_mermaid` | Mermaid diagrams: flowcharts and ER diagrams drawn as text in every direction (through `rs-rich-diagram`'s layout), sequence diagrams on lifelines, every diagram type through `mmdc` (optional), and ```` ```mermaid ```` fences in Markdown. | [Plugins](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/docs/PLUGINS.md) |
| `rs-rich-diagram` (new in 0.0.15) | `rich_diagram` | Graph diagrams: a graph model with a chaining builder, the layered layout Mermaid's flowcharts draw through, and a `Diagram` renderable in box drawing or ASCII that crops to the width it is given; DOT (Graphviz) sources parsed natively, a `dot` fence plugin (`plugin` feature) and Graphviz's own SVG (`graphviz` feature). | [Diagrams](diagram/index.md) |
| `rs-rich-data` (new in 0.0.16) | `rich_data` | Tabular data: CSV, TSV, JSON Lines, serde and Arrow row sources, type inference, column statistics, bounded profiles, data-quality reports, SQL result sets and windows over long inputs, and ER diagrams of a schema. | [Tabular data](data/index.md), [Schemas](data/schemas.md), [Developer views](data/developer-views.md) |
| [`rs-rich-macros`](https://crates.io/crates/rs-rich-macros) | through `rich_ext`, or `rich_macros` | Compile-time checked markup and styles (`richf!`, `markup!`, `style!`, `theme_key!`), `#[derive(RichRecord)]`, `#[derive(Inspectable)]` and `#[inspect]`. Re-exported by ext's `macros` feature, with its print macros; or a direct dependency beside rs-rich-ext. | [Macros](ext/macros.md) |
| [`rs-rich-art`](https://crates.io/crates/rs-rich-art) | `rich_art` | FIGlet banners, images as ASCII, Braille, blocks, quadrants, Sixel, Kitty or iTerm2 graphics, animated GIFs, perceptual image diffs. | [Art](art/index.md) |
| `rs-rich-interact` (new in 0.0.13) | `rich_interact` | Interactive components: fuzzy pickers, input, confirm, forms, pagers, a text area, file, colour, asset and date pickers and data explorers, composable with containers, overlays and a keymap; the terminal session and its keys, natural dates and time zones. | [Interactive](interact/index.md) |
| `rs-rich-intuituive` (new in 0.0.17) | `intuituive` | intuiTUIve, a framework for full-screen terminal apps: signals and memos, a retained tree of nodes (text, rich renderables, rich-interact components, logs), widgets, focus, keys and clicks, sprites and pixel buffers, and only the changed cells sent to the terminal. | [intuiTUIve](intuituive/index.md) |
| `rs-rich-web` (new in 0.0.18) | `rich_web` | Serving intuiTUIve apps, or any terminal program on a PTY, to a web browser: one per tab over a WebSocket, drawn by a vendored xterm.js page or, for apps, a DOM renderer with ARIA, behind a URL token, an origin check and a session cap. | [Serving an app to a browser](intuituive/web.md) |
| `rs-rich-embed` (new in 0.0.18) | `rich_embed` | Other programs and web pages inside an intuiTUIve app: a terminal pane that runs any program (a shell, `htop`, a terminal browser) with scrollback, and a web view with an address bar, each over a swappable backend (`PtyHost`, `WebEngine`); a headless Chrome over DevTools and Browsh's HTTP mode behind features. | [Embedding programs and pages](intuituive/embed.md) |
| `rs-rich-ratatui` (new in 0.0.17) | `rich_ratatui` | ratatui interop: any rich renderable as a ratatui widget, ratatui widgets as rich-interact components (`interact` feature), and the style, colour, line and buffer-cell conversions underneath. | [Using rich with ratatui](ratatui.md) |
| `rs-rich-record` (new in 0.0.13) | `rich_record` | Scripted terminal recordings (tapes) in a real PTY, rendered as PNG, SVG, casts, GIF, APNG and MP4, with every frame at a set rate, held keys and the Kitty, Sixel and iTerm2 images a program draws; behind `rich record`. | [Terminal recordings](../recordings.md) |
| `rs-rich-micro` (new in 0.0.14) | `rich_micro` | Micro assets: emoji-sized inline images written `:micro:name:`, `.richmicro` packages, a layered registry (built-in, user, trusted project, inline), placeholder cells that keep layouts exact, and drawing with Kitty, iTerm2, Sixel or half-blocks, with an emoji or text fallback. | [Micro assets](micro/index.md) |
| [`rs-rich-cli`](https://crates.io/crates/rs-rich-cli) | the `rich` binary | Upstream rich-cli's commands, plus image, gif, inspect, diff, view, hex, unicode, env, capture, ANSI explain, mermaid, dot, deps, schema, chart, the interactive commands (choose, filter, input, confirm, pager, write, file, color, asset, explore, date), micro, banner, shell, log, profile, approve, jump, record, plugins, bench compare, batch, watch, config, completions, docs and doctor. | [CLI](cli/index.md) |

Each crate versions independently; see [the home page](../index.md) for the
current numbers.

## How it fits together

```text
                        your program                         the `rich` binary
                            │                                      │
            ┌───────────────┼───────────────┐                      │ composes the
            ▼               ▼               ▼                      │ libraries below
       rich_ext  ───────▶  rich  ◀─────── rich_art                  │
   (extensions,        (faithful       (banners, images,     ◀─────┘
    features)           core)           GIFs, image diff)
       │  ▲
       │  └── rich_macros (proc-macros behind ext's `macros` feature)
       ▼
   the extension registry, extended theme and capability data are
   installed onto a core Console; core never depends on ext
```

The dependency graph only points inwards: `rich` knows nothing about the other
crates. That is what keeps the core a faithful mirror of upstream rich while
everything new lives in `rich-ext` (see [AGENTS.md](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/AGENTS.md)).

### One render, step by step

Everything you print goes through the same pipeline:

1. **A renderable.** Anything implementing `rich::Renderable`: `Text`, a
   `Table`, a `Panel`, your own type, or a rich-ext view such as a diagnostic.
2. **Measure.** The console asks the renderable for its minimum and maximum
   width (`Measurement`), so containers can lay children out.
3. **Render to segments.** Given `ConsoleOptions` (width, height, colour system,
   capabilities), the renderable returns `Segment`s: runs of text, each with a
   `Style`, plus control codes.
4. **Write or export.** The `Console` turns segments into ANSI for a terminal, or
   records them for HTML, SVG or plain-text export.

Because steps 2 and 3 only depend on the options you pass in, rendering is
deterministic: the same renderable at the same width and capabilities gives the
same bytes. The screenshot tests, the golden parity tests and this guide's
images all rely on that.

## Features at a glance

| Crate | Feature | Turns on |
|---|---|---|
| `rs-rich` | *(default)* `syntax`, `markdown` | `Syntax` with syntect as its highlighter, and `Markdown` (pulldown-cmark; implies `code`). With `default-features = false` everything else in the faithful core remains, without syntect, its bincode 1.x or pulldown-cmark. |
| | `code` | `Syntax` and the `CodeHighlighter` plumbing without syntect (`syntax` implies it). Code highlights through a highlighter you give it or register (such as `rich_ext::sql`), and is plain otherwise. `features = ["code", "markdown"]` keeps `Syntax` and `Markdown` without syntect. |
| | `syntax-cache`, `json-escape-safe` | Opt-in divergences from upstream, documented in [Divergences](../DIVERGENCES.md). |
| | `onig` | Oniguruma instead of pure-Rust `fancy-regex` for syntax highlighting: 2–4× faster, same output, needs a C compiler ([Divergences #26](../DIVERGENCES.md)). |
| `rs-rich-ext` | *(default)* `syntax`, `markdown` | Core's two features, plus what needs them: `rst`, `cli_doc::markdown_view`, the `syntect` registry entry and `testing::conformance`. Without `syntax`, `source_view`, `SourceDiff` and `PatchView` render unhighlighted. |
| | *(always)* | Registry, highlighters, hyperlinks, diagnostics, stack traces, dashboard, live coordinator, `RichHandler` and `SpanView`, layouts, targets, capabilities, fidelity, accessibility, ANSI explain, diffs, CLI authoring model, and the workflow modules: `workflow`, `transfer`, `countdown`, `notify`, `cancel`, `table`, `badge`, `size_bar`, `format`, `redact`, plus the inspector views `source_view`, `hex`, `unicode_inspect` and `env_inspect`. |
| | `macros` | rs-rich-macros's macros (`richf!`, `#[derive(RichRecord)]`, `#[derive(Inspectable)]`, …) and the print macros. |
| | `anyhow` | `Diagnostic::from_anyhow`. |
| | `log`, `tracing` | Logging adapters. |
| | `data`, `yaml`, `toml`, `xml`, `jsonpath` | Structured data parsing and views. |
| | `deps` | Cargo dependency trees and supply-chain reports (with `data`). |
| | `clap` | Build help, errors and completions from a `clap::Command`. |
| | `testing` | Render snapshots and the highlighter conformance kit. |
| | `qa` | The QA tools and the assertion macros (with `testing`). |
| | `test-report` | JUnit and libtest result reports. |
| | `serde` | `Serialize` for capability, accessibility and ANSI reports. |
| `rs-rich-art` | `image`, `animation`, `sixel` | Image art, GIF playback, Sixel graphics. |
| `rs-rich-diagram` | `plugin`, `graphviz` | The `dot` fence and source renderer plugin; Graphviz's own SVG through the `dot` program. |
| `rs-rich-cli` | `fetch`, `art`, `mermaid`, `record`, `interact`, `wasm-plugins` (default) | URLs; images, GIFs, image diffs and micro assets; Mermaid; `rich record`; the interactive commands; sandboxed WASM plugins. `lumis`, `mmdc` and `dylib-plugins` are opt-in. |

## Where to start

- **Printing nicer output from a Rust program:** read [Console and printing](core/console.md),
  then [Text, markup and style](core/text-and-style.md) and [Tables](core/tables.md).
  The shorter [tutorial](../tutorial/index.md) covers the same ground in six steps.
- **Reporting errors well:** [Diagnostics](ext/diagnostics.md) and
  [Logging](ext/logging.md).
- **Showing config files or API responses:** [Structured data](ext/structured-data.md).
- **Drawing data or structure:** [Charts](ext/charts.md),
  [Diagrams](diagram/index.md) and
  [Dependency graphs and JSON Schemas](ext/sources.md).
- **Tables from data files, profiles and schemas:** [Tabular data](data/index.md),
  [Schemas](data/schemas.md) and [Developer views](data/developer-views.md).
- **Writing a CLI:** [CLI authoring](ext/cli-authoring.md) for help, errors,
  completions and man pages, with or without clap.
- **Testing terminal output:** [Diffs and test reports](ext/diffs-and-test-reports.md)
  and [QA tooling](ext/qa.md).
- **Adapting to whatever terminal you are on:** [Capabilities and fidelity](ext/capabilities.md)
  and [Accessibility](ext/accessibility.md).
- **Using the `rich` command:** the [CLI guide](cli/index.md), then the
  [walkthrough](cli/walkthrough.md). The [smoke test](cli/smoke.md) runs every
  command end to end.

## Running the examples yourself

Every example named on these pages lives in a crate's `examples/` folder and
starts with the command that runs it, for instance:

```bash
cargo run -p rs-rich --example guide_tables
cargo run -p rs-rich-ext --example guide_data --features data,yaml,toml,xml,jsonpath
```

Add `-- --svg DIR` to write the example's screenshots into `DIR` instead of
printing them. `python3 scripts/capture_guide.py` regenerates every guide
screenshot this way, and `python3 scripts/smoke_cli.py --screenshots
docs/media/guide` regenerates the CLI ones.
