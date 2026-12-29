# rs-rich

![rs-rich: Python's rich, in Rust. Styled text, tables, Markdown and progress bars in the terminal, held to rich byte for byte; cargo add rs-rich. Beside it, a terminal window with a panel of crates and a progress bar, and intuiTUIve's mark and Memo the elephant, for full apps.](assets/rs-rich/hero-dark.svg#only-dark){ .rs-hero }
![rs-rich: Python's rich, in Rust. Styled text, tables, Markdown and progress bars in the terminal, held to rich byte for byte; cargo add rs-rich. Beside it, a terminal window with a panel of crates and a progress bar, and intuiTUIve's mark and Memo the elephant, for full apps.](assets/rs-rich/hero-light.svg#only-light){ .rs-hero }

<div class="project-badges" markdown="1">

[CI](https://github.com/buchochelliq-labs/rs-rich-cli/actions/workflows/ci.yml)
[crates.io](https://crates.io/crates/rs-rich)
[docs.rs](https://docs.rs/rs-rich)
[MSRV](stability.md#msrv)
[MIT licence](https://github.com/buchochelliq-labs/rs-rich-cli/blob/main/LICENSE)
[GitHub](https://github.com/buchochelliq-labs/rs-rich-cli)

</div>

Python's [`rich`](https://github.com/Textualize/rich), ported to Rust and
held to it byte for byte: rich text, colour, tables, Markdown and progress
bars in the terminal, with the [`rich-cli`](https://github.com/Textualize/rich-cli)
tool. On top of it: charts and diagrams, pickers and forms, intuiTUIve (a
reactive framework for terminal apps), a terminal recorder, and images in
the terminal.

![rich rendering Markdown, a CSV table and Python source in a real terminal](media/tapes/hero/hero.gif)

**[Play the terminal recordings](recordings.md)** · [Browse the gallery](gallery.md) ·
[Start with the CLI](cli.md) · [Learn the library](tutorial/index.md) · [Read the full guide](guide/index.md)

```bash
cargo install --locked rs-rich-cli
rich --print '[bold magenta]Hello[/] [green]World[/]'
```

For Rust applications: `cargo add rs-rich`. Read [Getting started](getting-started.md)
for a complete library example.

<div class="rs-subsite" markdown>

![intuiTUIve's mark](assets/intuituive/mark.svg){ .rs-mark width="64" }

<div markdown>

**[intuiTUIve](guide/intuituive/index.md): full terminal apps, built on rs-rich.**
Describe the screen once as a tree of nodes and keep your state in
signals; when a signal changes, only the cells that changed are redrawn.
It has a section of its own on this site, with a tutorial, a page per
topic and a widget index.

</div>

</div>

## New in 0.1.2

![Memo, intuiTUIve's elephant, in the cartoon look](assets/intuituive/mascot/memo-cartoon.svg){ .tui-mascot width="128" }
0.1.2, to be published ([release notes](releases/0.1.2.md)), is the security
review and its fixes, and Noctiluca's faults on real sites. It is compatible
with 0.1.1, and upgrading is recommended.

- **[The security review](releases/0.1.2.md#the-security-review)** of
  everything that runs other code, reads what others wrote or serves a network.
- **[Noctiluca](guide/noctiluca/status.md):** question-and-answer threads, code
  hosts' diffs, small icons, pictures that never loaded, and video on Windows.
- **[Cornacai](guide/cornacai.md):** prompts that show all they ask before they
  can be allowed, and a host program that gives the first prompt.
- **[Migration](releases/0.1.2.md#migration):** what is stricter.

0.1.1 ([release notes](releases/0.1.1.md)), published on 2026-12-22, was the
overhaul of Noctiluca and Cornacai, with Tide, intuiTUIve's default theme.
0.1.0 ([release notes](releases/0.1.0.md)), published on 2026-12-09, was
the API review of the stable set. Earlier releases are under
[Releases](releases/0.1.2.md) in the navigation; the
[roadmap](ROADMAP.md) says what comes next.

### Which version are these docs for?

The version menu in the header picks the docs of a release. A release is
named by `rs-rich-cli`'s version, and its docs match the crates of that
release: the other crates' versions are in that release's
[version table](#versions-in-this-checkout). A release's docs keep the fixes
made to them after it shipped, until main moves on to the next release's
crates. **dev (main)** documents what
is on `main` and not released yet. The site's root and `/latest/` show the
newest release, and every other version says so in a banner with a link to
it. The site keeps the newest releases that fit GitHub Pages' 1 GB, up to
six; older releases' docs stay in the repository, under `docs/` at their
`rs-rich-cli-vX.Y.Z` tags.

## What it does

<div class="grid cards" markdown>

- **Console markup**

    `[bold red]text[/]` — nested tags, themes, emoji shortcodes, and automatic
    highlighting of numbers, paths, URLs and booleans.

- **Layout**

    Tables, panels, trees, columns, rules, alignment and padding, all of which
    measure and wrap correctly against terminal cell widths.

- **Documents**

    Markdown, JSON and syntax-highlighted source, rendered to the terminal.

- **Live output**

    Progress bars, spinners and status displays that refresh in place.

- **The `rich` command**

    Render files from the shell, plus tools: `inspect` structured data, `diff`
    text and patches, `view`, `hex`, `unicode`, `env`, `capture` and `doctor`;
    `chart`, `dot`, `mermaid`, `deps` and `schema` to draw data and structure;
    `choose`, `input`, `pager` and `explore` for scripts.
    See the [CLI guide](guide/cli/walkthrough.md).

- **Charts**

    Sparklines, bars, histograms, Braille line and scatter charts, gauges,
    heatmaps, status matrices, KPI cards and timelines, each with an ASCII
    form and a reading that does not depend on colour. See
    [Charts](guide/ext/charts.md).

- **Diagrams**

    Graphs drawn with box-drawing characters through one layered layout, from
    code, Mermaid flowcharts or DOT (Graphviz) sources; Cargo dependency
    graphs and JSON Schemas. See [Diagrams](guide/diagram/index.md) and
    [Dependency graphs and JSON Schemas](guide/ext/sources.md).

- **Interactive components**

    Fuzzy pickers, input, forms, pagers and explorers, composable into your
    own views. See [Interactive](guide/interact/index.md).

- **Terminal apps**

    intuiTUIve: signals, a retained tree, layout, focus, tables, trees,
    a command line, sprites and pixel buffers, tested headless and served
    to a browser. See [Terminal apps](guide/intuituive/index.md).

- **Terminal recordings**

    `rich record` runs a tape in a real terminal and writes screenshots,
    a cast, a GIF, an animated PNG and an MP4, images and held keys
    included. See [Terminal recordings](recordings.md).

- **Micro assets**

    Emoji-sized inline images written `:micro:name:`, drawn with Kitty,
    iTerm2 or Sixel graphics, with a text fallback everywhere else. See
    [Micro assets](guide/micro/index.md).

- **Python**

    `rs_rich`, Rich's API over the Rust core, with the port's extensions,
    charts and diagrams. See the
    [Python documentation](https://buchochelliq-labs.github.io/rs-rich-cli/python/).

- **Rust ergonomics**

    Diagnostics and stack traces, checked-markup macros, `clap` help, `tracing`
    and `log` handlers, and serde-driven structured data, in `rs-rich-ext`.

- **Workflow renderables**

    Command steps, task trees, transfers, countdowns, badges, size bars and
    formatters for build and deploy tools. See [Workflows](guide/ext/workflows.md).

- **Art**

    FIGlet banners, images and GIFs as ASCII, Braille, blocks, quadrants or
    Sixel, with dithering and alpha backgrounds. See [Art](guide/art/index.md).

- **Accessibility and capabilities**

    Detect what the terminal supports, degrade to a fidelity level, render
    decoration-free text for screen readers and check theme contrast. See
    [Capabilities](guide/ext/capabilities.md) and
    [Accessibility](guide/ext/accessibility.md).

</div>

## Byte-parity with Python rich

Golden fixtures compare covered output against Python `rich` 15.0.0 in CI.
Coverage and known differences are documented in [Module status](PORTING.md)
and [Divergences](DIVERGENCES.md); not every implemented feature is byte-identical.

That promise is why the honest bits matter:

!!! warning "Early releases with independent crate versions"

    The API takes breaking changes regularly, and the port is deliberately
    incomplete. What is implemented is parity-tested; what isn't is listed
    plainly in [Module status](PORTING.md), and what deliberately differs is in
    [Divergences](DIVERGENCES.md) — most notably syntax highlighting, which uses
    `syntect` rather than Pygments and is therefore *not* byte-identical.

## Released crates

Each crate's newest version is on its crates.io page, linked below (the
docs load nothing from other sites, so they show no live badges). The
packages carry an `rs-` prefix because `rich` was taken on crates.io; the
library targets keep the short names, so you write `use rich::Console`.

| | crate | newest version | docs | what it is |
|---|---|---|---|---|
| ![](assets/intuituive/mascot/crates/rs-rich.svg){ width="56" } | [`rs-rich`](https://crates.io/crates/rs-rich) | [on crates.io](https://crates.io/crates/rs-rich) | [docs.rs](https://docs.rs/rs-rich) | the library — `use rich::…` |
| ![](assets/intuituive/mascot/crates/rs-rich-cli.svg){ width="56" } | [`rs-rich-cli`](https://crates.io/crates/rs-rich-cli) | [on crates.io](https://crates.io/crates/rs-rich-cli) | [CLI reference](cli-reference.md) | the `rich` command (no supported Rust API) |
| ![](assets/intuituive/mascot/crates/rs-rich-ext.svg){ width="56" } | [`rs-rich-ext`](https://crates.io/crates/rs-rich-ext) | [on crates.io](https://crates.io/crates/rs-rich-ext) | [docs.rs](https://docs.rs/rs-rich-ext) | extensions + plugin registry |
| ![](assets/intuituive/mascot/crates/rs-rich-macros.svg){ width="56" } | [`rs-rich-macros`](https://crates.io/crates/rs-rich-macros) | [on crates.io](https://crates.io/crates/rs-rich-macros) | [docs.rs](https://docs.rs/rs-rich-macros) | checked markup and derive macros, used through `rs-rich-ext` |
| ![](assets/intuituive/mascot/crates/rs-rich-art.svg){ width="56" } | [`rs-rich-art`](https://crates.io/crates/rs-rich-art) | [on crates.io](https://crates.io/crates/rs-rich-art) | [docs.rs](https://docs.rs/rs-rich-art) | FIGlet text, image→ASCII, GIFs |
| ![](assets/intuituive/mascot/crates/rs-rich-plugin-api.svg){ width="56" } | [`rs-rich-plugin-api`](https://crates.io/crates/rs-rich-plugin-api) | [on crates.io](https://crates.io/crates/rs-rich-plugin-api) | [docs.rs](https://docs.rs/rs-rich-plugin-api) | the plugin contract |
| ![](assets/intuituive/mascot/crates/rs-rich-mermaid.svg){ width="56" } | [`rs-rich-mermaid`](https://crates.io/crates/rs-rich-mermaid) | [on crates.io](https://crates.io/crates/rs-rich-mermaid) | [docs.rs](https://docs.rs/rs-rich-mermaid) | Mermaid flowcharts as text |
| ![](assets/intuituive/mascot/crates/rs-rich-lumis.svg){ width="56" } | [`rs-rich-lumis`](https://crates.io/crates/rs-rich-lumis) | [on crates.io](https://crates.io/crates/rs-rich-lumis) | [docs.rs](https://docs.rs/rs-rich-lumis) | the lumis (tree-sitter) highlighter |
| ![](assets/intuituive/mascot/crates/rs-rich-record.svg){ width="56" } | [`rs-rich-record`](https://crates.io/crates/rs-rich-record) | [on crates.io](https://crates.io/crates/rs-rich-record) | [docs.rs](https://docs.rs/rs-rich-record) | scripted terminal recordings |
| ![](assets/intuituive/mascot/crates/rs-rich-interact.svg){ width="56" } | [`rs-rich-interact`](https://crates.io/crates/rs-rich-interact) | [on crates.io](https://crates.io/crates/rs-rich-interact) | [docs.rs](https://docs.rs/rs-rich-interact) | interactive components |
| ![](assets/intuituive/mascot/crates/rs-rich-micro.svg){ width="56" } | [`rs-rich-micro`](https://crates.io/crates/rs-rich-micro) | [on crates.io](https://crates.io/crates/rs-rich-micro) | [docs.rs](https://docs.rs/rs-rich-micro) | micro assets |
| ![](assets/intuituive/mascot/crates/rs-rich-diagram.svg){ width="56" } | [`rs-rich-diagram`](https://crates.io/crates/rs-rich-diagram) | [on crates.io](https://crates.io/crates/rs-rich-diagram) | [docs.rs](https://docs.rs/rs-rich-diagram) | graph diagrams and DOT (new in 0.0.15; published with the cohort) |
| ![](assets/intuituive/mascot/crates/rs-rich-data.svg){ width="56" } | [`rs-rich-data`](https://crates.io/crates/rs-rich-data) | [on crates.io](https://crates.io/crates/rs-rich-data) | [docs.rs](https://docs.rs/rs-rich-data) | tabular data: row sources, inference and statistics (new in 0.0.16) |
| ![](assets/intuituive/mascot/crates/rs-rich-ratatui.svg){ width="56" } | [`rs-rich-ratatui`](https://crates.io/crates/rs-rich-ratatui) | [on crates.io](https://crates.io/crates/rs-rich-ratatui) | [docs.rs](https://docs.rs/rs-rich-ratatui) | ratatui interop: rich renderables as ratatui widgets (new in 0.0.17) |
| ![](assets/intuituive/mascot/crates/rs-rich-intuituive.svg){ width="56" } | [`rs-rich-intuituive`](https://crates.io/crates/rs-rich-intuituive) | [on crates.io](https://crates.io/crates/rs-rich-intuituive) | [docs.rs](https://docs.rs/rs-rich-intuituive) | intuiTUIve: a reactive, retained TUI framework (new in 0.0.17) |
| ![](assets/intuituive/mascot/crates/rs-rich-web.svg){ width="56" } | [`rs-rich-web`](https://crates.io/crates/rs-rich-web) | [on crates.io](https://crates.io/crates/rs-rich-web) | [docs.rs](https://docs.rs/rs-rich-web) | serving intuiTUIve apps and terminal programs to a browser (new in 0.0.18) |
| ![](assets/intuituive/mascot/crates/rs-rich-embed.svg){ width="56" } | [`rs-rich-embed`](https://crates.io/crates/rs-rich-embed) | [on crates.io](https://crates.io/crates/rs-rich-embed) | [docs.rs](https://docs.rs/rs-rich-embed) | a terminal pane and a web view for intuiTUIve apps (new in 0.0.18) |
| ![](assets/intuituive/mascot/crates/rs-rich-marketplace.svg){ width="56" } | [`rs-rich-marketplace`](https://crates.io/crates/rs-rich-marketplace) | [on crates.io](https://crates.io/crates/rs-rich-marketplace) | [docs.rs](https://docs.rs/rs-rich-marketplace) | the plugin marketplace client: signed index, resolution, verified installs |
| | [`rs-rich-acp`](https://crates.io/crates/rs-rich-acp) | [on crates.io](https://crates.io/crates/rs-rich-acp) | [docs.rs](https://docs.rs/rs-rich-acp) | an Agent Client Protocol client: JSON-RPC over stdio, typed messages, a sandboxed workspace |
| ![](assets/noctiluca/lanternfish-32.svg){ width="56" } | [`noctiluca`](https://crates.io/crates/noctiluca) | [on crates.io](https://crates.io/crates/noctiluca) | [docs.rs](https://docs.rs/noctiluca) · [guide](guide/noctiluca.md) | Noctiluca, a terminal web browser on intuiTUIve |
| | [`cornacai`](https://crates.io/crates/cornacai) | [on crates.io](https://crates.io/crates/cornacai) | [docs.rs](https://docs.rs/cornacai) · [guide](guide/cornacai.md) | Cornacai, a terminal client for coding agents |

<a id="versions-prepared-in-this-checkout"></a>
<a id="versions-in-this-checkout"></a>

### Versions these docs describe

The crates' versions in the source these docs were built from: a release's
docs list that release's crates, and dev (main)'s the versions on `main`,
published or not. Each crate versions independently; see
[Branching and releases](BRANCHING.md).

<!-- BEGIN MANIFEST VERSIONS -->
| Package | Manifest version |
|---|---|
| [`rs-rich`](https://crates.io/crates/rs-rich) | `0.1.2` |
| [`rs-rich-plugin-api`](https://crates.io/crates/rs-rich-plugin-api) | `0.1.2` |
| [`rs-rich-macros`](https://crates.io/crates/rs-rich-macros) | `0.1.2` |
| [`rs-rich-ext`](https://crates.io/crates/rs-rich-ext) | `0.1.2` |
| [`rs-rich-cli`](https://crates.io/crates/rs-rich-cli) | `0.1.2` |
| [`rs-rich-art`](https://crates.io/crates/rs-rich-art) | `0.1.2` |
| [`rs-rich-mermaid`](https://crates.io/crates/rs-rich-mermaid) | `0.1.2` |
| [`rs-rich-lumis`](https://crates.io/crates/rs-rich-lumis) | `0.1.2` |
| [`rs-rich-record`](https://crates.io/crates/rs-rich-record) | `0.1.2` |
| [`rs-rich-interact`](https://crates.io/crates/rs-rich-interact) | `0.1.2` |
| [`rs-rich-micro`](https://crates.io/crates/rs-rich-micro) | `0.1.2` |
| [`rs-rich-diagram`](https://crates.io/crates/rs-rich-diagram) | `0.1.2` |
| [`rs-rich-data`](https://crates.io/crates/rs-rich-data) | `0.1.2` |
| [`rs-rich-ratatui`](https://crates.io/crates/rs-rich-ratatui) | `0.1.2` |
| [`rs-rich-intuituive`](https://crates.io/crates/rs-rich-intuituive) | `0.1.2` |
| [`rs-rich-web`](https://crates.io/crates/rs-rich-web) | `0.1.2` |
| [`rs-rich-embed`](https://crates.io/crates/rs-rich-embed) | `0.1.2` |
| [`rs-rich-marketplace`](https://crates.io/crates/rs-rich-marketplace) | `0.1.2` |
| [`rs-rich-acp`](https://crates.io/crates/rs-rich-acp) | `0.1.2` |
| [`noctiluca`](https://crates.io/crates/noctiluca) | `0.1.2` |
| [`cornacai`](https://crates.io/crates/cornacai) | `0.1.2` |
<!-- END MANIFEST VERSIONS -->

## Where next

| Section | What it is |
|---|---|
| ![](assets/rs-rich/getting-started.svg){ .rs-icon width="20" } [Getting started](getting-started.md) | Install, check it worked, and a first program |
| ![](assets/rs-rich/tutorial.svg){ .rs-icon width="20" } [Tutorial](tutorial/index.md) | From a line of text to a live progress display |
| ![](assets/rs-rich/guide.svg){ .rs-icon width="20" } [Guide](guide/index.md) | Every crate, with examples CI compiles |
| ![](assets/intuituive/mark.svg){ .rs-mark width="20" } [intuiTUIve](guide/intuituive/index.md) | The framework for full terminal apps, built on rs-rich |
| ![](assets/noctiluca/favicon.svg){ .rs-mark width="20" } [Noctiluca](guide/noctiluca.md) | A web browser for the terminal, built on intuiTUIve |
| ![](assets/rs-rich/gallery.svg){ .rs-icon width="20" } [Gallery](gallery.md) | What each renderable looks like |
| ![](assets/rs-rich/recordings.svg){ .rs-icon width="20" } [Terminal recordings](recordings.md) | Tapes of the CLI and the apps, played in the page |
| ![](assets/rs-rich/demos.svg){ .rs-icon width="20" } [CLI and art videos](demos.md) | The CLI and the art crate, on video |
| ![](assets/rs-rich/using-cli.svg){ .rs-icon width="20" } [Using the CLI](cli.md) | The `rich` command, task by task |
| ![](assets/rs-rich/cli-reference.svg){ .rs-icon width="20" } [CLI reference](cli-reference.md) | Every command and flag |
| ![](assets/rs-rich/python.svg){ .rs-icon width="20" } [Python](https://buchochelliq-labs.github.io/rs-rich-cli/python/) | `rs_rich`, Rich's API over the Rust core |
| ![](assets/rs-rich/recipes.svg){ .rs-icon width="20" } [Workflow recipes](recipes.md) | The CLI in scripts and CI |
| ![](assets/rs-rich/image-diff.svg){ .rs-icon width="20" } [Comparing images](image-diff.md) | Perceptual image diffs |
| ![](assets/rs-rich/troubleshooting.svg){ .rs-icon width="20" } [Troubleshooting](troubleshooting.md) | When the output is not what you expected |
| ![](assets/rs-rich/known-issues.svg){ .rs-icon width="20" } [Known issues](known-issues.md) | What is known not to work yet |
| ![](assets/rs-rich/plans.svg){ .rs-icon width="20" } [Development plans](plans/1.0.0.md) | What each release sets out to do |
| ![](assets/rs-rich/releases.svg){ .rs-icon width="20" } [Releases](releases/0.1.2.md) | What each release shipped |
| ![](assets/rs-rich/parity.svg){ .rs-icon width="20" } [Parity with Python rich](parity.md) | What matches upstream, and how it is proven |
| ![](assets/rs-rich/contributing.svg){ .rs-icon width="20" } [Contributing](BRANCHING.md) | Branches, architecture and design notes |
