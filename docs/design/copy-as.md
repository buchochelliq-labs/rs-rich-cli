# Copy as Markdown, HTML or plain text (#370)

**Status:** implemented (rs-rich-ext `copy_as`, rs-rich-interact's pager). This note records what exists, what is missing and the
smallest API that fills the gap.

## What exists

| Piece | Where | What it does | Why it is not enough |
|---|---|---|---|
| `Console::export_text` / `export_html` / `export_svg` | `crates/rich` | upstream's recorded-output exporters: a styled `<pre>` page, an SVG terminal | a faithful mirror; they keep colours, not structure, and must not change |
| `markdown_export::GfmExporter` | `rs-rich-ext` | GitHub-flavoured Markdown **from a renderable you hold**: reads a `Table`'s columns, a `Tree`'s children, a `Panel`'s title through core accessors | needs the renderable; nothing for output that is already rendered (lines in a pager, cells on a screen, a selection) and no HTML |
| `clipboard` (OSC 52, `CopyFormat` text/CSV/JSON of a table row) | `rs-rich-ext`, `rs-rich-interact` | puts a string on the terminal's clipboard | only formats table rows; nothing for a page of content |
| `Screen::lines` / `Screen::plain` | `rs-rich-ext::surface` | a screen's cells back as segments or text | no region, no structure |

So a renderable can become Markdown, but what a person is *looking at* (a
pager's page, a region of a screen) can only be copied as plain text, and
loses its links even then.

## The gap and the API

A new module, `rich_ext::copy_as`, turns **rendered lines** (rows of
`Segment`s, which is what every renderer, `Console::render_lines`, a pager
and `Screen::lines` already produce) into one of three formats:

```rust
pub enum CopyAs { Text, Markdown, Html }

impl CopyAs {
    pub fn parse(name: &str) -> Option<CopyAs>;  // "text"/"plain", "markdown"/"md", "html"
    pub fn name(self) -> &'static str;
    pub fn next(self) -> CopyAs;                  // for a key that cycles
    pub fn lines(self, lines: &[Vec<Segment>]) -> String;
    pub fn renderable(self, console: &Console, renderable: &dyn Renderable, width: usize) -> String;
    pub fn screen(self, screen: &Screen, selection: Selection) -> String;
}

pub enum Selection { All, Rect(Rect), Range { start: (u16, u16), end: (u16, u16) } }
```

`Selection::Rect` is a block selection; `Range` is a stream selection, as a
mouse drag selects text: from `start` to the end of its row, whole rows
between, and the start of `end`'s row to `end` (inclusive).

### What is recovered

Segments carry resolved `Style`s, not style names, so structure is read back
from what is on screen. Only what can be told apart reliably is recovered;
anything else is kept as preformatted text, never guessed into a wrong
structure.

| On screen | Markdown | HTML |
|---|---|---|
| `Style.link` | `[text](url)` | `<a href>` |
| bold, italic, strike | `**`, `*`, `~~` | `<strong>`, `<em>`, `<s>` |
| a boxed table (top corner, column dividers on the top edge, rows between vertical bars) | a GFM table, the rows above the first divider line as its header | `<table>` with `<thead>` |
| a header, a rule under it, columns with blank columns between (`SIMPLE_HEAD`, rich's Markdown tables) | a GFM table | `<table>` |
| a box without dividers (a panel), title in the top edge | a blockquote, the title in bold, the body read again | `<blockquote>` |
| rich's quote bar (`▌ `) | a blockquote | `<blockquote>` |
| tree guides (`├── `, `└── `, `│   `, the bold, double and ASCII sets) | a nested list | nested `<ul>` |
| bullets (`•`, `-`, `*`) and numbers (`1.`, or rich's ` 1 ` when they count up) | list items, nested by indent | `<ul>` / `<ol>` |
| a line of `─`, `━`, `═` or `-`, alone or around a title, on its own or across everything | `---` (and the title in bold) | `<hr>` |
| a code block (background from the first column) | a ```` ```text ```` fence | `<pre>` |
| a line alone that is all underlined (rich's Markdown h1 is bold underline, h2 underline) | `#` / `##` | `<h1>` / `<h2>` |
| a block of prose lines | a paragraph, lines kept | `<p>` |
| a block with box drawing or aligned columns (two spaces inside a line) | a ```` ```text ```` fence, its links listed after it | `<pre>` with links and emphasis |

Plain text is the lines as shown, trailing spaces trimmed: what a terminal's
own copy gives, minus the padding.

Links are kept only for `http`, `https`, `mailto`, `ftp` and `file` URLs and
scheme-less (relative) ones: a `javascript:` link becomes its text. HTML
output is a fragment (no `<html>`), escaped; Markdown escapes the characters
that would change its meaning.

### Why not the alternatives

- **Change `export_html`.** It is upstream's; the mirror does not change.
- **Extend `GfmExporter`.** It reads renderables; a pager, a screen and a
  selection have only segments. `copy_as` complements it: when the
  renderable is at hand and Markdown is wanted, `markdown_export` is still
  the exact path, and `copy_as` says so in its docs.
- **Keep style names in segments.** A core change for a feature; not allowed.

## The user-facing path

The pager (`rich_interact::components::Pager`, behind `rich pager` and every
`Pager::new`) gets three keys, in the shape `TableView` already uses for
copying rows:

- **Ctrl+Y** copies the page on screen,
- **Alt+Y** copies the whole content,
- **Alt+F** cycles the format: text, Markdown, HTML.

The status line reports "copied page as markdown" or why it could not
(through `clipboard::report`). No new CLI flag: `rich --export-html` stays
upstream's, and a flag would duplicate `markdown_export` for renderables.

## Out of scope

- Alignment of table columns (could be read from cell padding later).
- A table cell wrapped onto more lines is joined back when its first column
  is blank on the lines after; a table whose first column is legitimately
  blank on some rows will have those rows joined to the row above.
- Headings other than rich's default h1 and h2 styles.
- Mouse selection in intuiTUIve; `CopyAs::screen` with `Selection` is the
  piece such a feature would call.
