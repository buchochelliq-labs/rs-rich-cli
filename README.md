# rs-rich-cli

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/buchochelliq-labs/rs-rich-cli/main/docs/assets/rs-rich/hero-dark.svg">
  <img src="https://raw.githubusercontent.com/buchochelliq-labs/rs-rich-cli/main/docs/assets/rs-rich/hero-light.svg" alt="rs-rich: Python's rich, in Rust. Styled text, tables, Markdown and progress bars in the terminal; cargo add rs-rich; and intuiTUIve for full apps" width="100%">
</picture>

[![CI](https://github.com/buchochelliq-labs/rs-rich-cli/actions/workflows/ci.yml/badge.svg)](https://github.com/buchochelliq-labs/rs-rich-cli/actions/workflows/ci.yml)
[![crates.io](https://img.shields.io/crates/v/rs-rich.svg)](https://crates.io/crates/rs-rich)
[![docs.rs](https://img.shields.io/docsrs/rs-rich)](https://docs.rs/rs-rich)
[![MSRV](https://img.shields.io/crates/msrv/rs-rich.svg)](docs/stability.md#msrv)
[![License](https://img.shields.io/crates/l/rs-rich.svg)](LICENSE)
[![Docs site](https://img.shields.io/badge/docs-site-blue)](https://buchochelliq-labs.github.io/rs-rich-cli/)

**Python's [`rich`](https://github.com/Textualize/rich), ported to Rust and held to
it byte for byte**, with the [`rich-cli`](https://github.com/Textualize/rich-cli)
tool and a stack built on top: charts and diagrams, pickers and forms, a
reactive terminal UI framework (intuiTUIve), a terminal recorder, and images
in the terminal. Tracking **`rich` 15.0.0** and **`rich-cli` 1.8.1**
([`UPSTREAM.toml`](UPSTREAM.toml)); every parity claim is a golden test
captured from the real Python library.

**📖 [Documentation, tutorial and gallery](https://buchochelliq-labs.github.io/rs-rich-cli/)**

![rich rendering Markdown, a CSV table and Python source in a real terminal](docs/media/tapes/hero/hero.gif)

| A game on intuiTUIve | A Yazi-style file manager |
|---|---|
| ![The raycaster example: a first-person maze drawn in half blocks, with a status bar of digits](docs/media/tapes/raycast/start.png) | ![The files example previewing a Rust file in three columns](docs/media/tapes/files/files.png) |

Every picture here is a [terminal recording](https://buchochelliq-labs.github.io/rs-rich-cli/recordings/)
made by `rich record` from a script in [`docs/tapes/`](docs/tapes/), re-run
by CI on every change.

## Install and try

```bash
cargo install --locked rs-rich-cli
rich --print '[bold magenta]Hello[/] [green]World[/]'
rich README.md          # Markdown, JSON, CSV, source, notebooks, images…
rich --demo             # the guided tour; Ctrl+C stops
```

In Rust, `cargo add rs-rich` and `use rich::Console`:

```rust
use rich::Console;

let console = Console::new();
console.print_str("[bold red]Hello[/] [green]World[/] — 42");
```

[Getting started](docs/getting-started.md) has a complete program; the
[tutorial](docs/tutorial/index.md) builds up from there.

## New in 0.1.1

To be published, planned about 6 January 2027
([release notes](docs/releases/0.1.1.md)): the overhaul of Noctiluca and
Cornacai, the flagship apps built on intuiTUIve. Compatible with 0.1.0.

- **Tide, intuiTUIve's design language and default theme:** roles in
  place of colours, a selection bar in place of reverse video, levels with
  shadows, forms for 256 and 16 colours, and the page painted under every
  cell. [Migration](docs/releases/0.1.1.md#migration) says how to keep
  0.1.0's look.
- **Noctiluca:** a projection that holds up on real sites, a pixel view
  first where the terminal can show it (Kitty, Sixel, iTerm2 or block
  characters, asked of the terminal), tabs, history and the session.
- **Cornacai:** one prompt for every question with the safe choice
  focused, a review of each hunk, help, a status bar and one-line tool
  calls.
- **Both apps on the theme**, with `--theme` and `--stylesheet`.

0.1.0, published on 2026-12-09 ([release notes](docs/releases/0.1.0.md)),
was the API review of the stable set: 0.1.x releases are compatible with
it, and a breaking change needs 0.2.0.

The [changelog](CHANGELOG.md) lists every change.

> **Early releases, and the versions say so.** The crates version independently
> by ordinary SemVer; the number is *not* tied to the upstream release. Expect
> breaking API changes. Which upstream version is tracked lives in
> [`UPSTREAM.toml`](UPSTREAM.toml). See [AGENTS.md](AGENTS.md) for why the
> version is not mirrored.

## Workspace

Each package follows independent SemVer. The Python releases being tracked are
recorded separately in [`UPSTREAM.toml`](UPSTREAM.toml).

A `vX.Y.Z` tag selects a coordinated workspace release; a `<crate>-vX.Y.Z`
tag selects only that crate. See [the release documentation](docs/BRANCHING.md#releases).

These are the manifest versions in this checkout. Publication status is recorded
in the release notes; the crates.io links show available packages.

<!-- BEGIN MANIFEST VERSIONS -->
| Package | Manifest version |
|---|---|
| [`rs-rich`](https://crates.io/crates/rs-rich) | `0.1.1` |
| [`rs-rich-plugin-api`](https://crates.io/crates/rs-rich-plugin-api) | `0.1.1` |
| [`rs-rich-macros`](https://crates.io/crates/rs-rich-macros) | `0.1.1` |
| [`rs-rich-ext`](https://crates.io/crates/rs-rich-ext) | `0.1.1` |
| [`rs-rich-cli`](https://crates.io/crates/rs-rich-cli) | `0.1.1` |
| [`rs-rich-art`](https://crates.io/crates/rs-rich-art) | `0.1.1` |
| [`rs-rich-mermaid`](https://crates.io/crates/rs-rich-mermaid) | `0.1.1` |
| [`rs-rich-lumis`](https://crates.io/crates/rs-rich-lumis) | `0.1.1` |
| [`rs-rich-record`](https://crates.io/crates/rs-rich-record) | `0.1.1` |
| [`rs-rich-interact`](https://crates.io/crates/rs-rich-interact) | `0.1.1` |
| [`rs-rich-micro`](https://crates.io/crates/rs-rich-micro) | `0.1.1` |
| [`rs-rich-diagram`](https://crates.io/crates/rs-rich-diagram) | `0.1.1` |
| [`rs-rich-data`](https://crates.io/crates/rs-rich-data) | `0.1.1` |
| [`rs-rich-ratatui`](https://crates.io/crates/rs-rich-ratatui) | `0.1.1` |
| [`rs-rich-intuituive`](https://crates.io/crates/rs-rich-intuituive) | `0.1.1` |
| [`rs-rich-web`](https://crates.io/crates/rs-rich-web) | `0.1.1` |
| [`rs-rich-embed`](https://crates.io/crates/rs-rich-embed) | `0.1.1` |
| [`rs-rich-marketplace`](https://crates.io/crates/rs-rich-marketplace) | `0.1.1` |
| [`rs-rich-acp`](https://crates.io/crates/rs-rich-acp) | `0.1.1` |
| [`noctiluca`](https://crates.io/crates/noctiluca) | `0.1.1` |
| [`cornacai`](https://crates.io/crates/cornacai) | `0.1.1` |
<!-- END MANIFEST VERSIONS -->

| | Package | Role | Import / installed name |
|---|---|---|---|
| <img src="docs/assets/intuituive/mascot/crates/rs-rich.svg" width="56" alt=""> | `rs-rich` | faithful port of Python rich 15.0.0 | `use rich` |
| <img src="docs/assets/intuituive/mascot/crates/rs-rich-ext.svg" width="56" alt=""> | `rs-rich-ext` | additions and plugin registry | `use rich_ext` |
| <img src="docs/assets/intuituive/mascot/crates/rs-rich-macros.svg" width="56" alt=""> | `rs-rich-macros` | checked markup and derive macros (via `rs-rich-ext`'s `macros` feature) | `use rich_ext::richf` |
| <img src="docs/assets/intuituive/mascot/crates/rs-rich-cli.svg" width="56" alt=""> | `rs-rich-cli` | CLI tracking Python rich-cli 1.8.1 | executable `rich` |
| <img src="docs/assets/intuituive/mascot/crates/rs-rich-art.svg" width="56" alt=""> | `rs-rich-art` | FIGlet, image→ASCII, animated GIFs | `use rich_art` |
| <img src="docs/assets/intuituive/mascot/crates/rs-rich-plugin-api.svg" width="56" alt=""> | `rs-rich-plugin-api` | the plugin contract: highlighters, themes, boxes, renderers, fence renderers, components | `use rich_plugin_api` |
| <img src="docs/assets/intuituive/mascot/crates/rs-rich-mermaid.svg" width="56" alt=""> | `rs-rich-mermaid` | Mermaid flowcharts drawn as text, ```` ```mermaid ```` fences | `use rich_mermaid` |
| <img src="docs/assets/intuituive/mascot/crates/rs-rich-diagram.svg" width="56" alt=""> | `rs-rich-diagram` | graph model, layered layout and `Diagram` renderable; DOT (Graphviz) sources and ```` ```dot ```` fences | `use rich_diagram` |
| <img src="docs/assets/intuituive/mascot/crates/rs-rich-data.svg" width="56" alt=""> | `rs-rich-data` | tabular data: CSV/TSV, JSONL, serde and Arrow row sources, type inference and column statistics | `use rich_data` |
| <img src="docs/assets/intuituive/mascot/crates/rs-rich-ratatui.svg" width="56" alt=""> | `rs-rich-ratatui` | ratatui interop: rich renderables as ratatui widgets, buffer and style conversions, ratatui widgets in rich-interact | `use rich_ratatui` |
| <img src="docs/assets/intuituive/mascot/crates/rs-rich-intuituive.svg" width="56" alt=""> | `rs-rich-intuituive` | intuiTUIve: a reactive, retained terminal UI framework (signals, a retained tree, widgets, sprites and pixel buffers) on rich-interact | `use intuituive` |
| <img src="docs/assets/intuituive/mascot/crates/rs-rich-web.svg" width="56" alt=""> | `rs-rich-web` | serving intuiTUIve apps, or any terminal program, to a web browser over a WebSocket, drawn by a vendored xterm.js or an accessible DOM renderer | `use rich_web` |
| <img src="docs/assets/intuituive/mascot/crates/rs-rich-embed.svg" width="56" alt=""> | `rs-rich-embed` | a terminal pane and a web view for intuiTUIve apps, over swappable PTY and browser backends | `use rich_embed` |
| <img src="docs/assets/intuituive/mascot/crates/rs-rich-lumis.svg" width="56" alt=""> | `rs-rich-lumis` | the lumis (tree-sitter) code highlighter | `use rich_lumis` |
| <img src="docs/assets/intuituive/mascot/crates/rs-rich-record.svg" width="56" alt=""> | `rs-rich-record` | scripted terminal recordings (`rich record`): screenshots, casts, GIF, APNG and MP4, with terminal graphics and held keys | `use rich_record` |
| <img src="docs/assets/intuituive/mascot/crates/rs-rich-interact.svg" width="56" alt=""> | `rs-rich-interact` | interactive components: pickers, input, forms, pagers, explorers; the terminal session, keys, natural dates and time zones | `use rich_interact` |
| <img src="docs/assets/intuituive/mascot/crates/rs-rich-micro.svg" width="56" alt=""> | `rs-rich-micro` | micro assets: emoji-sized inline images written `:micro:name:` | `use rich_micro` |
| <img src="docs/assets/intuituive/mascot/crates/rs-rich-marketplace.svg" width="56" alt=""> | `rs-rich-marketplace` | the plugin marketplace client: a minisign-signed index and its key chain, listings, version resolution, verified installs and the lockfile | `use rich_marketplace` |
| | `rs-rich-acp` | a client for the Agent Client Protocol: drive coding agents over JSON-RPC on stdio, with typed messages, permission requests and file and terminal capabilities sandboxed to the workspace (Cornacai's protocol layer) | `use rich_acp` |
| <img src="docs/assets/noctiluca/lanternfish-hero.svg" width="56" alt=""> | `noctiluca` | a terminal web browser on intuiTUIve and rs-rich-embed's Chrome engine: page text as terminal text, controls as widgets, images as media regions | the `noctiluca` binary; `use noctiluca` |
| | `cornacai` | a terminal client for coding agents over the Agent Client Protocol (kor-NAH-kai: Portuguese *cornaca*, the elephant's rider, plus "AI"): streamed answers, permission prompts, edits reviewed as diffs, a shell pane | the `cornacai` binary; `use cornacai` |
| <img src="docs/assets/intuituive/mascot/crates/rs-rich-py.svg" width="56" alt=""> | `rs-rich` (PyPI) | Python bindings: Rich's API over the Rust core, plus the port's crates (`rs_rich.ext`, `rs_rich.chart`, `rs_rich.diagram`, `rs_rich.interact`, `rs_rich.tui`, ...) | `import rs_rich` |

The published package names carry an `rs-` prefix because `rich` is already taken
on crates.io by an unrelated crate. The library targets keep the short names, so
you still write `use rich::…`.

The dependency arrow only ever points one way: `rich-cli → rich-ext → rich` and
`rich-cli → rich-art → rich`, with `rich-ext → rich-macros` behind ext's optional
`macros` feature; the other crates sit beside them (the full graph is in
[AGENTS.md](AGENTS.md)). Core depends on none of them, and nothing depends back
on the CLI. This keeps the core a clean mirror and
makes upstream syncs a mechanical diff-and-port. See
[docs/ARCHITECTURE.md](docs/ARCHITECTURE.md).

## Status

**Usable, not complete.** Read that literally — the parts listed as done are
byte-parity tested against real Python `rich` 15.0.0, and the parts that aren't
listed genuinely aren't there.

**Ported and parity-tested:** colour (truecolor/256/standard downgrade) · styles ·
markup · `Text` (wrapping, justification incl. full, overflow, spans, `markup()`) ·
`Console` (capture, export to HTML/SVG, paging, control codes) · `Segment` ·
themes · highlighters · `Table` · `Panel` · `Rule` · `Align` · `Padding` ·
`Columns` · `Constrain` · `Tree` · `Layout` · `Screen` · `Markdown` · `Syntax` ·
`JSON` · `Pretty` · `Progress` (incl. `track()` and
`RenderableColumn`) · `Spinner` · `Status` · `Live` · `LogRender` · `Bar` ·
`Prompt` · emoji · filesize.

**Not ported:** Windows legacy-console support (a console without VT
processing shows raw escape sequences; use Windows Terminal), Jupyter integration, and `inspect`/`repr` of Python objects
(no Rust equivalent — see [#19](https://github.com/buchochelliq-labs/rs-rich-cli/issues/19)).
A `log`/`tracing` handler (`RichHandler`) lives in `rs-rich-ext`.

**Known to differ from upstream**, deliberately and with reasons, in
[docs/DIVERGENCES.md](docs/DIVERGENCES.md) — most notably syntax highlighting uses
`syntect` rather than Pygments, so highlighted code is *not* byte-identical.

Per-module detail is in [docs/PORTING.md](docs/PORTING.md). What comes next, and
why, is in [docs/ROADMAP.md](docs/ROADMAP.md); the tracking epic is
[#16](https://github.com/buchochelliq-labs/rs-rich-cli/issues/16).

## Releases

Each release has notes in [`docs/releases/`](docs/releases/) (the newest
published one is [0.1.0](docs/releases/0.1.0.md)), and
[`CHANGELOG.md`](CHANGELOG.md) lists every change. What comes next is in the
[roadmap](docs/ROADMAP.md) and the [plan to 1.0.0](docs/plans/1.0.0.md):
0.1.1, an overhaul of Noctiluca and Cornacai, then 0.1.2's hardening and
the release candidate. The
manifest table above describes this checkout; crates.io is the source for
published versions.

## Leaner builds

`Syntax` (syntect) and `Markdown` (pulldown-cmark) are default features of
`rs-rich` and `rs-rich-ext`. If you use neither, turn them off and drop
syntect, its bincode 1.x and a second `fancy-regex` from your build:

```toml
rs-rich = { version = "0.1.0", default-features = false }
rs-rich-ext = { version = "0.1.0", default-features = false }  # if you use it
```

## The `rich` command

The CLI covers upstream's `--markdown` · `--rst` · `--syntax` · `--json` · `--csv` ·
`--ipynb` · `--print` · `--rule` · `--panel` · `--padding` · `--pager` ·
`--export-html` · `--export-svg`, the alignment and width flags, and every
other rich-cli 1.8.1 option. Beyond upstream it has subcommands to:

- read and compare: `inspect`, `view`, `diff` (text, patches, images and
  merge conflicts), `hex`, `unicode`, `ansi explain`, `log`, `profile`;
- draw data and structure: `chart`, `dot`, `mermaid`, `deps`, `schema`;
- ask in a script: `choose`, `filter`, `input`, `confirm`, `write`, `file`,
  `color`, `date`, `pager`, `explore`, `approve`, `jump`;
- record and present: `record` (tapes into PNG, SVG, GIF, APNG, MP4 and
  casts), `capture`, `banner`, `shell`, `micro`, and `serve` (a program in a
  browser, behind the off-by-default `serve` feature).

See [Using the CLI](docs/cli.md), the [CLI walkthrough](docs/guide/cli/walkthrough.md)
and the [CLI reference](docs/cli-reference.md). What the command line promises
(stable and experimental commands, exit codes, the `--report json` envelope,
flags and precedence) is [the CLI contract](docs/cli-contract.md).

## Develop

```bash
cargo fmt --all
cargo clippy --all-targets -- -D warnings
cargo test
```

Golden parity fixtures are captured from the real Python library:

```bash
pip install "rich==15.0.0"
python scripts/capture_golden.py
```

## Extending

Add your own highlighters/renderables in `rich-ext` and register them onto a
`Console` — the core never needs to know. See [docs/PLUGINS.md](docs/PLUGINS.md).

Plugins, micro packs and themes come from the plugin marketplace: search it
with `rich plugin search` or `rich plugin browse`
([the CLI guide](docs/cli.md#install-plugins-from-the-marketplace-0022)), on
the web at the marketplace's own site,
[marketplace.buchochelliq-labs.com](https://marketplace.buchochelliq-labs.com/),
or on the docs site's [Marketplace page](https://buchochelliq-labs.github.io/rs-rich-cli/latest/marketplace/).
Packages marked `✓ official` are rs-rich's own.

## Contributing / maintaining

The maintenance contract — the mirror/ext boundary, versioning, the parity
workflow, and how to sync a new upstream release — is in
[AGENTS.md](AGENTS.md) and [CONTRIBUTING.md](CONTRIBUTING.md). There are two
skills to drive the common flows: `sync-upstream` and `port-module`.

To report a vulnerability, see [SECURITY.md](SECURITY.md); the
[threat model](docs/design/threat-model.md) covers what runs other code or
serves a network.

## License

MIT — matching upstream `rich`. See [LICENSE](LICENSE).
