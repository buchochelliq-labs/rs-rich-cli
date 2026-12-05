# Layout

The layout renderables arrange *other* renderables: put a border around them,
pad them, align them, place them side by side, or divide the screen into
regions. Each one wraps a child given as a `Box<dyn Renderable>`, so they
nest in any combination, and each is `Send + Sync` itself, as every
renderable is.

| Type | Does | Upstream |
|---|---|---|
| [`Panel`](#panel) | a border with a title | `rich.panel.Panel` |
| [`Padding`](#padding) | blank space around a child | `rich.padding.Padding` |
| [`Align`](#align) | left, centre or right within the width | `rich.align.Align` |
| [`Columns`](#columns) | items packed into as many columns as fit | `rich.columns.Columns` |
| [`Rule`](#rule) | a horizontal line with an optional title | `rich.rule.Rule` |
| [`Layout`](#layout) | split the screen into rows and columns | `rich.layout.Layout` |
| [`Constrain`](#constrain-and-styled) | cap a child's width | `rich.constrain.Constrain` |
| [`Styled`](#constrain-and-styled) | apply a style under a whole child | `rich.styled.Styled` |

The examples use these imports:

```rust
--8<-- "crates/rich/examples/guide_layout.rs:imports"
```

## Panel

<div class="rich-playground-pair" markdown>

```rust
--8<-- "crates/rich/examples/guide_layout.rs:panel"
```

```text { .rich-playground data-kind="panel" data-title="[bold]Title[/]" data-align="left" data-subtitle="subtitle" data-box="DOUBLE" data-padding="1,4,1,4" data-border-style="cyan" data-width="60" }
Panels take [b]any[/b] renderable,
including other panels.
```

</div>

![A plain panel and a double-bordered panel with aligned title and subtitle](../../media/guide/guide_layout-panel.svg)

| Method | Default | Effect |
|---|---|---|
| `title(markup)`, `subtitle(markup)` | none | text in the top and bottom border |
| `title_align(..)`, `subtitle_align(..)` | `Center` | `HorizontalAlign::Left`, `Center`, `Right` |
| `box_set(BOX)` | `ROUNDED` | the border characters ([gallery](#box-styles)) |
| `padding((top, right, bottom, left))` | `(0, 1, 0, 1)` | space between border and content |
| `border_style(Style)` | none | style of the border and title line |

A panel fills the width it is given. `Panel::fit(child)` sizes it to its
content instead, as upstream's `Panel.fit` does, and `.width(n)` fixes it.

## Padding

```rust
--8<-- "crates/rich/examples/guide_layout.rs:padding"
```

![Padding with explicit, uniform and symmetric amounts, shaded](../../media/guide/guide_layout-padding.svg)

- `Padding::new(child, (top, right, bottom, left))` — CSS order, like upstream.
- `Padding::uniform(child, n)` and `Padding::symmetric(child, vertical, horizontal)`.
- `.style(s)` styles the padding (and the blank lines above and below).

## Align

```rust
--8<-- "crates/rich/examples/guide_layout.rs:align"
```

![Left, centre and right aligned text, and a centred table](../../media/guide/guide_layout-align.svg)

`Align` renders its child, then places the resulting block of lines within
the width. It works on anything narrower than the width — text, a table, a
tree. A child that fills the width (a `Panel`) has nothing to align;
`Constrain` it first.

## Columns

<div class="rich-playground-pair" markdown>

```rust
--8<-- "crates/rich/examples/guide_layout.rs:columns"
```

```text { .rich-playground data-kind="columns" data-width="60" }
rs-rich
rs-rich-ext
rs-rich-cli
rs-rich-art
rs-rich-macros
syntect
serde_json
pulldown-cmark
fancy-regex
terminal_size
```

</div>

![Ten names packed into columns](../../media/guide/guide_layout-columns.svg)

`Columns::new(Vec<String>)` fits as many columns as the width allows, filling
row by row with a one-space gap. Items are plain text (not markup). For
columns of other renderables, use [`Layout::split_row`](#layout) or a
[`Table::grid()`](tables.md#grids).

## Rule

<div class="rich-playground-pair" markdown>

```rust
--8<-- "crates/rich/examples/guide_layout.rs:rule"
```

```text { .rich-playground data-kind="rule" data-width="60" }
[b]Centred title[/b]
```

</div>

![A plain rule, a titled rule, a left-aligned rule and a custom-character rule](../../media/guide/guide_layout-rule.svg)

- `Rule::line()` has no title; `Rule::new(markup)` has a centred one.
- `.align(HorizontalAlign::Left | Right)` moves the title.
- `.characters("=-")` repeats any string; `.style(s)` styles the line (default
  theme name: `rule.line`).

## Layout

[`Layout`](https://docs.rs/rs-rich/latest/rich/layout/struct.Layout.html)
divides a fixed-size region into rows and columns, like a tiling window
manager. A leaf holds a renderable; a branch splits its space among children.

```rust
--8<-- "crates/rich/examples/guide_layout.rs:layout"
```

![A header, a sidebar and main area in a 1:3 ratio, and a footer](../../media/guide/guide_layout-layout.svg)

- `split_column(children)` stacks children top to bottom; `split_row(children)`
  places them left to right.
- Each child takes `.size(n)` (fixed rows or cells), or a share of what is left
  by `.ratio(n)` (default 1), never less than `.minimum_size(n)` (default 1).
- Every leaf is rendered at exactly its region's width **and height**: content
  is cropped or padded to fit.
- A layout fills a height: `options.height` when set (as above, via
  `print_with`), otherwise the console's full height. Printing one with the
  default options fills the whole screen — usually what you want for a full-screen
  display, rarely what you want inline.

`Layout` is the core of a full-screen dashboard: redraw it in a
[`Live`](progress-and-live.md#live) display on each update.

## Constrain and Styled

```rust
--8<-- "crates/rich/examples/guide_layout.rs:constrain"
```

![A panel constrained to 30 cells, and a styled panel](../../media/guide/guide_layout-constrain.svg)

- `Constrain::new(child, Some(width))` renders the child at no more than
  `width` cells (`None` leaves it alone). It is how you get a panel, rule or
  table narrower than the terminal.
- `Styled::new(child, style)` lays `style` under every segment the child
  renders; the child's own styles still win where they are set.

## Box styles

Panels and tables draw their borders from a
[`Box`](https://docs.rs/rs-rich/latest/rich/box/struct.Box.html) — a set of
characters for each edge, corner and divider. The constants in
[`rich::r#box`](https://docs.rs/rs-rich/latest/rich/box/index.html), drawn as
small tables so the header separator shows:

```rust
--8<-- "crates/rich/examples/guide_layout.rs:boxes"
```

![Every box style: ASCII, ASCII2, ASCII_DOUBLE_HEAD, SQUARE, SQUARE_DOUBLE_HEAD, MINIMAL, MINIMAL_HEAVY_HEAD, MINIMAL_DOUBLE_HEAD, SIMPLE, SIMPLE_HEAD, SIMPLE_HEAVY, HORIZONTALS, ROUNDED, HEAVY, HEAVY_EDGE, HEAVY_HEAD, DOUBLE, DOUBLE_EDGE, MARKDOWN, NONE](../../media/guide/guide_layout-boxes.svg)

A panel uses only the outer edges; the head and row separators matter for
tables.

## More of upstream's options

The options above are the common ones; upstream's others are ported too:

```rust
use rich::{Align, Columns, Console, Layout, Panel, Text, VerticalAlign};

// A panel of a fixed height, its body centred both ways.
let body = Align::center(Box::new(Text::new("ready"))).vertical(VerticalAlign::Middle);
let panel = Panel::new(Box::new(body)).height(5).style("on grey11");

// Columns filled top to bottom first, under a title.
let names = ["core", "ext", "art", "cli", "record"].map(String::from).to_vec();
let columns = Columns::new(names).column_first(true).title("crates");

// A layout's regions by name: find one and give it new content.
let mut layout = Layout::new();
layout.split_column(vec![Layout::new().name("header").size(3), Layout::new().name("body")]);
if let Some(header) = layout.get_mut("header") {
    header.update(Box::new(Text::new("rs-rich")));
}

let console = Console::new();
console.print(&panel);
console.print(&columns);
```

`Panel::highlight`, `Align`'s `width` and `style`, `Columns`'
`right_to_left`, `align` and `padding`, `Layout::visible` and the
placeholder an empty region draws, and `Rule::end` follow upstream; see the
API pages below.

## See also

- [Tables](tables.md) — grids for side-by-side alignment
- [Progress and live displays](progress-and-live.md) — redraw a layout in place
- [Tutorial: layout](../../tutorial/04-layout.md)
- API: [`Panel`](https://docs.rs/rs-rich/latest/rich/panel/struct.Panel.html) ·
  [`Padding`](https://docs.rs/rs-rich/latest/rich/padding/struct.Padding.html) ·
  [`Align`](https://docs.rs/rs-rich/latest/rich/align/struct.Align.html) ·
  [`Columns`](https://docs.rs/rs-rich/latest/rich/columns/struct.Columns.html) ·
  [`Rule`](https://docs.rs/rs-rich/latest/rich/rule/struct.Rule.html) ·
  [`Layout`](https://docs.rs/rs-rich/latest/rich/layout/struct.Layout.html) ·
  [`Constrain`](https://docs.rs/rs-rich/latest/rich/constrain/struct.Constrain.html) ·
  [`Styled`](https://docs.rs/rs-rich/latest/rich/styled/struct.Styled.html)
