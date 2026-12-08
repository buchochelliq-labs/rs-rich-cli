# rs-rich (Python)

<img src="https://raw.githubusercontent.com/buchochelliq-labs/rs-rich-cli/main/docs/assets/intuituive/mascot/crates/rs-rich-py.svg" width="96" align="right" alt="Memo the elephant with a friendly two-colour snake">

Rich-compatible terminal rendering for Python, backed by
[rs-rich](https://github.com/buchochelliq-labs/rs-rich-cli), a Rust port of
[Rich](https://github.com/Textualize/rich).

```bash
pip install rs-rich
```

Documentation: <https://buchochelliq-labs.github.io/rs-rich-cli/python/>, with a
[getting started guide](https://buchochelliq-labs.github.io/rs-rich-cli/python/getting-started/)
and an API reference for every module.

Move a Rich program over by changing its imports:

```python
from rs_rich.console import Console   # was: from rich.console import Console
from rs_rich.table import Table       # was: from rich.table import Table

table = Table(title="Star Wars Movies")
table.add_column("Released", justify="right", style="cyan", no_wrap=True)
table.add_column("Title", style="magenta")
table.add_row("Dec 20, 2019", "Star Wars: The Rise of Skywalker")

console = Console()
console.print(table)
```

All rendering happens in Rust. The Python package only maps Rich's classes
and arguments onto the Rust ones, so output matches Rich 15.0.0 byte for
byte (the documentation's Python section lists the few known differences).
What the port cannot do (Jupyter output, a handful of `Table` options) raises
`NotImplementedError` rather than rendering something different.

## What is in it

| | Modules |
|---|---|
| All of Rich's API | `rs_rich` (`print`, `print_json`, `inspect`, ...), `console`, `text`, `style`, `color`, `theme`, `markup`, `emoji`, `segment`, `measure`, `box`, `errors`, `terminal_theme`, `table`, `panel`, `rule`, `padding`, `align`, `constrain`, `styled`, `bar`, `spinner`, `columns`, `containers`, `layout`, `tree`, `markdown`, `syntax`, `pretty`, `json`, `highlighter`, `traceback`, `live`, `live_render`, `status`, `screen`, `pager`, `progress`, `progress_bar`, `prompt`, `logging` |
| rs-rich's extensions | `rs_rich.ext` and its 45 submodules: diagnostics, structured data, diffs and test reports, transforms, workflows, tables and badges, terminal capabilities, frames, inspectors, live layouts, CLI docs, testing and QA, GitHub Markdown export and the SQL highlighter |
| Interactive components | `rs_rich.interact`: fuzzy `Select` and `MultiSelect`, `Input`, `Confirm`, `Form` and `Pager`, run on the terminal or headless (scripted keys in, frames out), with a fuzzy matcher |
| Terminal apps | `rs_rich.tui`: intuiTUIve, the reactive TUI framework, with the Rust API name for name: `App`, signals, every node and widget, menus, themes, stylesheets, accessibility, `Widget` subclasses, `spawn` and `spawn_async`, headless runs, serving to a browser (`serve`), terminal panes and web views |
| Micro assets | `rs_rich.micro`: emoji-sized images written `:micro:name:`, a layered registry with a built-in library, `MicroMarkup` drawn through Kitty, iTerm2, Sixel or half-blocks (fallbacks elsewhere), and `micro_create_package` for your own |
| Images, charts and diagrams | `rs_rich.art` (images, Sixel, FIGlet, GIFs, image diffs; Pillow images when Pillow is installed), `rs_rich.chart` (sparklines, bars, line charts, gauges, heatmaps, KPI cards, timelines), `rs_rich.diagram` (graphs and DOT), `rs_rich.mermaid` |
| Plugins | `rs_rich.plugins`: write highlighters, code highlighters, themes, boxes, renderers, fence renderers and transforms in Python, checked by the Rust plugin host |
| The command line | `python -m rs_rich` and the `rich-rs` script: rs-rich's `rich` command, with `choose`, `filter`, `input`, `confirm` and `pager` |

Your own classes render through `__rich__`, `__rich_console__` and
`__rich_measure__`, anywhere a renderable goes.

The `lumis` (tree-sitter) code highlighter is a separate build
(`maturin build --features lumis`), and Mermaid's `mmdc` backend needs
`--features mmdc` and Mermaid's own CLI. Both are in source builds only, and
provisional.

## Versions and support

- **CPython 3.11 and later**, including free-threaded 3.14t (a wheel of its
  own). PyPy and GraalPy are not supported.
- **Wheels** for Linux (x86-64 and arm64, glibc and musl), macOS (arm64 and
  x86-64) and Windows (x86-64 and arm64); elsewhere pip builds the sdist,
  which needs Rust 1.90 or later.
- **SemVer on the Python API.** The package has its own version and is
  released from `python-v…` tags; it bundles the rs-rich Rust crates from
  the same commit. `rs_rich.data`, `rs_rich.diagram`, `rs_rich.mermaid`,
  lumis and `rs_rich.tui`'s serving names are provisional and may change in
  a minor release; everything else changes only in a major release, after a
  `DeprecationWarning`. See
  [Stability](https://buchochelliq-labs.github.io/rs-rich-cli/python/stability/).
- Every exception derives from `rs_rich.errors.RichError`
  ([Exceptions](https://buchochelliq-labs.github.io/rs-rich-cli/python/errors/)).
- The wheel carries the MIT licence and `THIRD_PARTY.md`, the notices of
  everything compiled into it.
