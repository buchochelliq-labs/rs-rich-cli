//! Copy rendered output as Markdown, HTML or plain text.
//!
//! [`markdown_export`](crate::markdown_export) writes Markdown from a
//! renderable you hold. This module starts from what is already rendered:
//! rows of [`Segment`]s, as a pager pages them, as
//! [`Console::render_lines`] returns them, or as a region of a
//! [`Screen`]. That is what a person sees and selects, so it is what a copy
//! action has.
//!
//! Segments carry resolved styles, not style names, so structure is read
//! back from what is drawn. Only what can be told apart reliably is
//! recovered; everything else stays preformatted text:
//!
//! | on screen | Markdown | HTML |
//! |---|---|---|
//! | a link (`Style::link`) | `[text](url)` | `<a href>` |
//! | bold, italic, strike | `**`, `*`, `~~` | `<strong>`, `<em>`, `<s>` |
//! | a boxed table (dividers on its top edge) | a GFM table, the rows above its first divider line the header | `<table>` |
//! | a box without dividers (a panel) | a blockquote, its title in bold | `<blockquote>` |
//! | tree guides (`├── `, `└── `, the bold, double and ASCII sets) | a nested list | nested `<ul>` |
//! | bullets (`•`, `-`, `*`) and numbers (`1.`) | list items, nested by indent | `<ul>` / `<ol>` |
//! | a line of `─`, `━`, `═` or `-`, alone or around a title | `---` | `<hr>` |
//! | a line on its own, all underlined (rich's Markdown h1 and h2) | `#` (bold too) or `##` | `<h1>` / `<h2>` |
//! | prose | a paragraph | `<p>` |
//! | box drawing or aligned columns | a ```` ```text ```` fence, its links listed after it | `<pre>` |
//!
//! Plain text is each line as shown, trailing spaces trimmed. Links are
//! kept for `http`, `https`, `mailto`, `ftp` and `file` URLs and relative
//! ones; any other scheme (`javascript:`) leaves just the text. HTML is a
//! fragment, escaped.
//!
//! When you hold the renderable and want Markdown, prefer
//! [`GfmExporter`](crate::markdown_export::GfmExporter): it reads a table's
//! columns rather than its drawing.
//!
//! ```
//! use rich::{Console, Table};
//! use rich_ext::copy_as::CopyAs;
//!
//! let mut table = Table::new();
//! table.add_column("name");
//! table.add_column("site");
//! table.add_row(&["rich", "[link=https://example.com]docs[/link]"]);
//!
//! let console = Console::builder().force_terminal(false).build();
//! let markdown = CopyAs::Markdown.renderable(&console, &table, 40);
//! assert_eq!(
//!     markdown,
//!     "| name | site |\n| --- | --- |\n| rich | [docs](https://example.com) |"
//! );
//! let html = CopyAs::Html.renderable(&console, &table, 40);
//! assert!(html.contains("<th>name</th>"));
//! assert!(html.contains("<a href=\"https://example.com\">docs</a>"));
//! ```

use std::fmt::Write as _;

use rich::cells::char_cell_width;
use rich::{Console, Renderable, Segment, Style};

use crate::surface::{Rect, Screen};

/// The format a copy is written in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CopyAs {
    /// The lines as shown, trailing spaces trimmed.
    #[default]
    Text,
    /// Markdown (GitHub-flavoured: tables, strike).
    Markdown,
    /// An HTML fragment.
    Html,
}

/// What part of a [`Screen`] to copy.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Selection {
    /// Every cell.
    All,
    /// A block: the same columns of each row.
    Rect(Rect),
    /// A stream, as a mouse drag selects text: from `start` to the end of
    /// its row, the rows between, and the start of `end`'s row to `end`,
    /// inclusive. `(column, row)`; the two may come in either order.
    Range {
        /// Where the selection starts, as `(column, row)`.
        start: (u16, u16),
        /// Where it ends, inclusive.
        end: (u16, u16),
    },
}

impl CopyAs {
    /// Every format, in [`next`](Self::next)'s order.
    pub const ALL: [CopyAs; 3] = [CopyAs::Text, CopyAs::Markdown, CopyAs::Html];

    /// `text` (or `plain`, `txt`), `markdown` (or `md`) or `html`, in any
    /// case.
    pub fn parse(name: &str) -> Option<CopyAs> {
        match name.trim().to_ascii_lowercase().as_str() {
            "text" | "plain" | "txt" => Some(CopyAs::Text),
            "markdown" | "md" => Some(CopyAs::Markdown),
            "html" | "htm" => Some(CopyAs::Html),
            _ => None,
        }
    }

    /// `text`, `markdown` or `html`.
    pub fn name(self) -> &'static str {
        match self {
            CopyAs::Text => "text",
            CopyAs::Markdown => "markdown",
            CopyAs::Html => "html",
        }
    }

    /// The next format, for a key that cycles through them.
    #[must_use]
    pub fn next(self) -> CopyAs {
        match self {
            CopyAs::Text => CopyAs::Markdown,
            CopyAs::Markdown => CopyAs::Html,
            CopyAs::Html => CopyAs::Text,
        }
    }

    /// Rendered `lines` in this format, without a final newline.
    ///
    /// ```
    /// use rich::{Segment, Style};
    /// use rich_ext::copy_as::CopyAs;
    ///
    /// let link = Style::parse("bold link https://example.com").unwrap();
    /// let lines = vec![vec![
    ///     Segment::new("see ", None),
    ///     Segment::new("the docs", Some(link)),
    ///     Segment::new("   ", None),
    /// ]];
    /// assert_eq!(CopyAs::Text.lines(&lines), "see the docs");
    /// assert_eq!(CopyAs::Markdown.lines(&lines), "see [**the docs**](https://example.com)");
    /// assert_eq!(
    ///     CopyAs::Html.lines(&lines),
    ///     "<p>see <a href=\"https://example.com\"><strong>the docs</strong></a></p>"
    /// );
    /// ```
    pub fn lines(self, lines: &[Vec<Segment>]) -> String {
        let lines: Vec<Line<'_>> = lines.iter().map(|line| Line::new(line)).collect();
        match self {
            CopyAs::Text => text(&lines),
            CopyAs::Markdown => {
                let blocks = parse(&lines);
                join(blocks.iter().map(markdown_block), "\n\n")
            }
            CopyAs::Html => {
                let blocks = parse(&lines);
                join(blocks.iter().map(html_block), "\n")
            }
        }
    }

    /// `renderable` rendered by `console` at `width` cells, in this format.
    pub fn renderable(
        self,
        console: &Console,
        renderable: &dyn Renderable,
        width: usize,
    ) -> String {
        let options = console.options().update_width(width.max(1));
        self.lines(&console.render_lines(renderable, &options, false))
    }

    /// The `selection` of `screen`'s cells, in this format.
    ///
    /// ```
    /// use rich::{Segment, Style};
    /// use rich_ext::copy_as::{CopyAs, Selection};
    /// use rich_ext::surface::{Rect, Screen};
    ///
    /// let mut screen = Screen::new(12, 2);
    /// let bold = Style::parse("bold").unwrap();
    /// screen.write_lines(
    ///     Rect::new(0, 0, 12, 2),
    ///     &[
    ///         vec![Segment::new("one ", None), Segment::new("two", Some(bold))],
    ///         vec![Segment::new("three four", None)],
    ///     ],
    /// );
    /// let range = Selection::Range { start: (4, 0), end: (4, 1) };
    /// assert_eq!(CopyAs::Text.screen(&screen, range), "two\nthree");
    /// assert_eq!(CopyAs::Markdown.screen(&screen, range), "**two**\nthree");
    /// let block = Selection::Rect(Rect::new(0, 0, 3, 2));
    /// assert_eq!(CopyAs::Text.screen(&screen, block), "one\nthr");
    /// ```
    pub fn screen(self, screen: &Screen, selection: Selection) -> String {
        self.lines(&selected_lines(screen, selection))
    }
}

/// The rows of `screen` that `selection` covers, as segments.
fn selected_lines(screen: &Screen, selection: Selection) -> Vec<Vec<Segment>> {
    let area = screen.area();
    let rows: Vec<(u16, u16, u16)> = match selection {
        Selection::All => (0..area.height).map(|y| (y, 0, area.width)).collect(),
        Selection::Rect(rect) => {
            let rect = rect.intersection(area);
            (rect.y..rect.bottom())
                .map(|y| (y, rect.x, rect.right()))
                .collect()
        }
        Selection::Range { start, end } => {
            let (start, end) = if (start.1, start.0) <= (end.1, end.0) {
                (start, end)
            } else {
                (end, start)
            };
            let last = end.1.min(area.height.saturating_sub(1));
            (start.1..=last)
                .filter(|&y| y < area.height)
                .map(|y| {
                    let from = if y == start.1 { start.0 } else { 0 };
                    let to = if y == end.1 {
                        end.0.saturating_add(1)
                    } else {
                        area.width
                    };
                    (y, from.min(area.width), to.min(area.width))
                })
                .collect()
        }
    };
    rows.into_iter()
        .map(|(y, from, to)| {
            let mut line: Vec<Segment> = Vec::new();
            let mut run = String::new();
            let mut style = None;
            for x in from..to {
                let cell = screen.cell(x, y);
                if cell.is_continuation() {
                    continue;
                }
                if style != Some(cell.style) && !run.is_empty() {
                    let id = style.expect("a run has a style");
                    line.push(Segment::new(
                        std::mem::take(&mut run),
                        screen.style(id).cloned(),
                    ));
                }
                style = Some(cell.style);
                run.push_str(cell.text());
            }
            if let Some(id) = style.filter(|_| !run.is_empty()) {
                line.push(Segment::new(run, screen.style(id).cloned()));
            }
            line
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Lines as cells

/// One character on screen (with any zero-width characters after it) and
/// its style.
#[derive(Clone, Debug)]
struct Glyph<'a> {
    text: String,
    width: usize,
    style: Option<&'a Style>,
}

impl<'a> Glyph<'a> {
    fn is_space(&self) -> bool {
        self.text.chars().all(char::is_whitespace)
    }

    fn first(&self) -> char {
        self.text.chars().next().unwrap_or(' ')
    }

    fn flags(&self) -> Flags {
        let on = |value: Option<bool>| value == Some(true);
        self.style.map_or_else(Flags::default, |style| Flags {
            bold: on(style.bold()),
            italic: on(style.italic()),
            strike: on(style.strike()),
        })
    }

    fn link(&self) -> Option<&'a str> {
        self.style.and_then(Style::link).and_then(safe_url)
    }

    fn underlined(&self) -> bool {
        self.style.and_then(Style::underline) == Some(true)
    }
}

/// A line of glyphs, with the column each starts at.
#[derive(Clone, Debug, Default)]
struct Line<'a> {
    glyphs: Vec<Glyph<'a>>,
    starts: Vec<usize>,
}

impl<'a> Line<'a> {
    fn new(segments: &'a [Segment]) -> Line<'a> {
        let mut glyphs: Vec<Glyph<'a>> = Vec::new();
        for segment in segments.iter().filter(|s| !s.control) {
            for c in segment.text.chars() {
                let c = if c == '\t' { ' ' } else { c };
                if c.is_control() {
                    continue;
                }
                let width = char_cell_width(c);
                match glyphs.last_mut() {
                    Some(last) if width == 0 => last.text.push(c),
                    _ => glyphs.push(Glyph {
                        text: c.to_string(),
                        width,
                        style: segment.style.as_ref(),
                    }),
                }
            }
        }
        Line::from_glyphs(glyphs)
    }

    fn from_glyphs(glyphs: Vec<Glyph<'a>>) -> Line<'a> {
        let mut starts = Vec::with_capacity(glyphs.len());
        let mut column = 0;
        for glyph in &glyphs {
            starts.push(column);
            column += glyph.width;
        }
        Line { glyphs, starts }
    }

    fn plain(&self) -> String {
        self.glyphs.iter().map(|g| g.text.as_str()).collect()
    }

    fn width(&self) -> usize {
        self.glyphs.iter().map(|g| g.width).sum()
    }

    fn is_blank(&self) -> bool {
        self.glyphs.iter().all(Glyph::is_space)
    }

    /// Leading blank columns.
    fn indent(&self) -> usize {
        self.glyphs
            .iter()
            .position(|g| !g.is_space())
            .map_or(0, |at| self.starts[at])
    }

    /// The glyph starting at `column`.
    fn at(&self, column: usize) -> Option<&Glyph<'a>> {
        let index = self.starts.binary_search(&column).ok()?;
        self.glyphs.get(index)
    }

    /// The glyphs starting in `from..to`, as a line of their own.
    fn slice(&self, from: usize, to: usize) -> Line<'a> {
        let glyphs = self
            .glyphs
            .iter()
            .zip(&self.starts)
            .filter(|(_, start)| (from..to).contains(*start))
            .map(|(glyph, _)| glyph.clone())
            .collect();
        Line::from_glyphs(glyphs)
    }

    /// From glyph `skip` on.
    fn skip(&self, skip: usize) -> Line<'a> {
        Line::from_glyphs(self.glyphs.iter().skip(skip).cloned().collect())
    }

    /// Without blank glyphs at either end.
    fn trim(&self) -> Line<'a> {
        let start = self.glyphs.iter().position(|g| !g.is_space());
        let Some(start) = start else {
            return Line::default();
        };
        let end = self
            .glyphs
            .iter()
            .rposition(|g| !g.is_space())
            .unwrap_or(start);
        Line::from_glyphs(self.glyphs[start..=end].to_vec())
    }

    /// Without blank glyphs at the end.
    fn trim_end(&self) -> Line<'a> {
        let end = self.glyphs.iter().rposition(|g| !g.is_space());
        match end {
            Some(end) => Line::from_glyphs(self.glyphs[..=end].to_vec()),
            None => Line::default(),
        }
    }

    /// `self`, a space, then `other` (a wrapped cell or item read as one).
    fn joined(&self, other: &Line<'a>) -> Line<'a> {
        let mut glyphs = self.glyphs.clone();
        if !glyphs.is_empty() && !other.glyphs.is_empty() {
            glyphs.push(Glyph {
                text: " ".into(),
                width: 1,
                style: None,
            });
        }
        glyphs.extend(other.glyphs.iter().cloned());
        Line::from_glyphs(glyphs)
    }
}

fn text(lines: &[Line<'_>]) -> String {
    let plain: Vec<String> = lines
        .iter()
        .map(|line| line.plain().trim_end().to_string())
        .collect();
    let first = plain.iter().position(|l| !l.is_empty());
    let last = plain.iter().rposition(|l| !l.is_empty());
    match (first, last) {
        (Some(first), Some(last)) => plain[first..=last].join("\n"),
        _ => String::new(),
    }
}

// ---------------------------------------------------------------------------
// Structure

#[derive(Debug)]
enum Block<'a> {
    Paragraph(Vec<Line<'a>>),
    Pre(Vec<Line<'a>>),
    Heading(usize, Line<'a>),
    Rule(Option<Line<'a>>),
    List(Vec<Item<'a>>),
    Table {
        header: Option<Vec<Line<'a>>>,
        rows: Vec<Vec<Line<'a>>>,
    },
    Quote {
        title: Option<Line<'a>>,
        body: Vec<Block<'a>>,
    },
}

#[derive(Debug)]
struct Item<'a> {
    depth: usize,
    /// `None` for a bullet, the number for an ordered item.
    number: Option<String>,
    line: Line<'a>,
}

fn parse<'a>(lines: &[Line<'a>]) -> Vec<Block<'a>> {
    let widest = lines
        .iter()
        .map(|line| line.trim_end().width())
        .max()
        .unwrap_or(0);
    // A code block's lines are its text, never a list, rule or heading.
    let structure = |i: usize| {
        if code(&lines[i]) {
            None
        } else {
            structure(lines, i, widest)
        }
    };
    let mut blocks = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if lines[i].is_blank() {
            i += 1;
            continue;
        }
        if let Some((block, next)) = structure(i) {
            blocks.push(block);
            i = next;
            continue;
        }
        // Prose or a drawing: up to a blank line or a structure.
        let mut end = i + 1;
        while end < lines.len() && !lines[end].is_blank() && structure(end).is_none() {
            end += 1;
        }
        let block = &lines[i..end];
        if let Some(table) = simple_table(block) {
            blocks.push(table);
        } else if block.iter().any(preformatted) {
            blocks.push(Block::Pre(block.to_vec()));
        } else {
            blocks.push(Block::Paragraph(block.iter().map(Line::trim).collect()));
        }
        i = end;
    }
    blocks
}

/// The structure that starts at line `i`, and the line after it.
fn structure<'a>(lines: &[Line<'a>], i: usize, widest: usize) -> Option<(Block<'a>, usize)> {
    // A rule on its own, or across everything: not the line under a
    // table's header.
    let alone = (i == 0 || lines[i - 1].is_blank()) && lines.get(i + 1).is_none_or(Line::is_blank);
    let ruled = alone || lines[i].trim_end().width() >= widest;
    boxed(lines, i)
        .or_else(|| tree(lines, i))
        .or_else(|| quote(lines, i))
        .or_else(|| rule(&lines[i]).filter(|_| ruled).map(|rule| (rule, i + 1)))
        .or_else(|| list(lines, i))
        .or_else(|| heading(lines, i).map(|heading| (heading, i + 1)))
}

/// A line of a code block: its background painted from the first column
/// to the last.
fn code(line: &Line<'_>) -> bool {
    let painted = |g: Option<&Glyph<'_>>| g.and_then(|g| g.style?.bgcolor()).is_some();
    !line.is_blank() && painted(line.glyphs.first()) && painted(line.glyphs.last())
}

/// Box drawing, block elements, or columns lined up with spaces.
fn preformatted(line: &Line<'_>) -> bool {
    // A code block paints its background from the first column.
    let painted = !line.is_blank()
        && line
            .glyphs
            .first()
            .is_some_and(|g| g.style.and_then(Style::bgcolor).is_some());
    painted
        || line
            .glyphs
            .iter()
            .any(|g| matches!(g.first(), '\u{2500}'..='\u{259f}'))
        || line.trim().plain().contains("  ")
}

const TOP_LEFT: &str = "┌┏╭╔┍┎╒╓+";
const TOP_RIGHT: &str = "┐┓╮╗┑┒╕╖+";
const TOP_DIVIDER: &str = "┬┳╦┯┰╤╥";
const VERTICAL: &str = "│┃║╎╏┆┇┊┋|";
const BOTTOM_LEFT: &str = "└┗╰╚┕┖╘╙+";
const HORIZONTAL: &str = "─━═╌╍┄┅┈┉-=";

fn is_in(set: &str, glyph: Option<&Glyph<'_>>) -> bool {
    glyph.is_some_and(|g| g.text.chars().count() == 1 && set.contains(g.first()))
}

/// A table or panel drawn with a box, from its top edge at line `i`.
fn boxed<'a>(lines: &[Line<'a>], i: usize) -> Option<(Block<'a>, usize)> {
    let top = &lines[i];
    let x0 = top.indent();
    let corner = top.at(x0)?;
    if !is_in(TOP_LEFT, Some(corner)) {
        return None;
    }
    let ascii = corner.first() == '+';
    let last = top.glyphs.iter().rposition(|g| !g.is_space())?;
    let x1 = top.starts[last];
    if x1 <= x0 + 1 || !is_in(TOP_RIGHT, top.glyphs.get(last)) {
        return None;
    }
    let dividers: Vec<usize> = (x0 + 1..x1)
        .filter(|&x| {
            let glyph = top.at(x);
            if ascii {
                glyph.is_some_and(|g| g.first() == '+')
            } else {
                is_in(TOP_DIVIDER, glyph)
            }
        })
        .collect();
    // Rows between the edges, and where the lines between them are.
    let mut rows: Vec<&Line<'a>> = Vec::new();
    let mut groups: Vec<Vec<&Line<'a>>> = vec![Vec::new()];
    let mut j = i + 1;
    let end = loop {
        let line = lines.get(j)?;
        let edge = line.at(x0);
        if ascii && is_in(VERTICAL, edge) && divider_line(&line.slice(x0, x1 + 1)) {
            // ASCII boxes draw the line under the header from bar to bar.
            groups.push(Vec::new());
        } else if is_in(VERTICAL, edge) {
            if !is_in(VERTICAL, line.at(x1))
                || dividers.iter().any(|&x| !is_in(VERTICAL, line.at(x)))
            {
                return None;
            }
            rows.push(line);
            groups.last_mut().expect("a group").push(line);
        } else if is_in(BOTTOM_LEFT, edge) {
            let row_follows = lines.get(j + 1).is_some_and(|l| is_in(VERTICAL, l.at(x0)));
            if edge.is_some_and(|g| g.first() == '+') && row_follows {
                groups.push(Vec::new());
            } else {
                break j + 1;
            }
        } else if edge.is_some_and(|g| matches!(g.first(), '\u{2500}'..='\u{257f}')) {
            // A tee: the line between rows.
            groups.push(Vec::new());
        } else {
            return None;
        }
        j += 1;
    };
    groups.retain(|group| !group.is_empty());
    if dividers.is_empty() && groups.len() <= 1 {
        let title = top.slice(x0 + 1, x1);
        let title = strip_horizontal(&title);
        let body: Vec<Line<'a>> = rows.iter().map(|row| row.slice(x0 + 1, x1)).collect();
        let block = Block::Quote {
            title: (!title.glyphs.is_empty()).then_some(title),
            body: parse(&body),
        };
        return Some((block, end));
    }
    let mut bounds = vec![x0];
    bounds.extend(&dividers);
    bounds.push(x1);
    let cells = |line: &Line<'a>| -> Vec<Line<'a>> {
        bounds
            .windows(2)
            .map(|pair| line.slice(pair[0] + 1, pair[1]).trim())
            .collect()
    };
    let merged = |group: &[&Line<'a>]| -> Vec<Line<'a>> {
        let mut merged: Vec<Line<'a>> = vec![Line::default(); bounds.len() - 1];
        for line in group {
            for (cell, part) in merged.iter_mut().zip(cells(line)) {
                *cell = cell.joined(&part);
            }
        }
        merged
    };
    // A row whose first cell is blank goes on with the row above it: a
    // cell wrapped onto more lines.
    let rows_of = |group: &[&Line<'a>]| -> Vec<Vec<Line<'a>>> {
        let mut rows: Vec<Vec<Line<'a>>> = Vec::new();
        for line in group {
            let parts = cells(line);
            match rows.last_mut() {
                Some(row) if parts[0].glyphs.is_empty() => {
                    for (cell, part) in row.iter_mut().zip(parts) {
                        *cell = cell.joined(&part);
                    }
                }
                _ => rows.push(parts),
            }
        }
        rows
    };
    let (header, rows) = match groups.split_first() {
        None => (None, Vec::new()),
        Some((only, [])) => (None, rows_of(only)),
        Some((head, body)) => (
            Some(merged(head)),
            body.iter().flat_map(|group| rows_of(group)).collect(),
        ),
    };
    Some((Block::Table { header, rows }, end))
}

/// rich's quote bar (`▌ `) down the left of each line.
fn quote<'a>(lines: &[Line<'a>], i: usize) -> Option<(Block<'a>, usize)> {
    let barred = |line: &Line<'a>| -> Option<Line<'a>> {
        let at = line.glyphs.iter().position(|g| !g.is_space())?;
        (line.glyphs[at].first() == '▌').then(|| {
            let mut rest = line.skip(at + 1);
            if rest.glyphs.first().is_some_and(Glyph::is_space) {
                rest = rest.skip(1);
            }
            rest
        })
    };
    let mut body = Vec::new();
    let mut j = i;
    while let Some(inner) = lines.get(j).and_then(barred) {
        body.push(inner);
        j += 1;
    }
    (!body.is_empty()).then(|| {
        let block = Block::Quote {
            title: None,
            body: parse(&body),
        };
        (block, j)
    })
}

/// A table without vertical lines (rich's `SIMPLE_HEAD`, its Markdown
/// tables): header lines, a rule under them, rows in columns with blank
/// columns between them.
fn simple_table<'a>(block: &[Line<'a>]) -> Option<Block<'a>> {
    let ruled = |line: &Line<'_>| {
        let line = line.trim();
        line.glyphs.len() >= 3 && line.glyphs.iter().all(|g| is_in("─━═-", Some(g)))
    };
    let under = block.iter().position(ruled)?;
    if under == 0 || under + 1 >= block.len() || block[under + 1..].iter().any(ruled) {
        return None;
    }
    let text: Vec<&Line<'a>> = block.iter().filter(|line| !ruled(line)).collect();
    let width = text.iter().map(|line| line.width()).max()?;
    let mut inked = vec![false; width];
    for line in &text {
        for (glyph, &start) in line.glyphs.iter().zip(&line.starts) {
            if !glyph.is_space() {
                inked[start..start + glyph.width.max(1)].fill(true);
            }
        }
    }
    let mut columns: Vec<(usize, usize)> = Vec::new();
    let mut x = 0;
    while x < width {
        if inked[x] {
            let start = x;
            while x < width && inked[x] {
                x += 1;
            }
            columns.push((start, x));
        }
        x += 1;
    }
    if columns.len() < 2 {
        return None;
    }
    let cells = |line: &Line<'a>| -> Vec<Line<'a>> {
        columns
            .iter()
            .map(|&(from, to)| line.slice(from, to).trim())
            .collect()
    };
    let mut header: Vec<Line<'a>> = vec![Line::default(); columns.len()];
    for line in &block[..under] {
        for (cell, part) in header.iter_mut().zip(cells(line)) {
            *cell = cell.joined(&part);
        }
    }
    let mut rows: Vec<Vec<Line<'a>>> = Vec::new();
    for line in &block[under + 1..] {
        let parts = cells(line);
        match rows.last_mut() {
            Some(row) if parts[0].glyphs.is_empty() => {
                for (cell, part) in row.iter_mut().zip(parts) {
                    *cell = cell.joined(&part);
                }
            }
            _ => rows.push(parts),
        }
    }
    Some(Block::Table {
        header: Some(header),
        rows,
    })
}

/// Only rule characters (`-`, `=`, `+`, `|`, `:` and box drawing), with at
/// least one horizontal one.
fn divider_line(line: &Line<'_>) -> bool {
    let mut horizontal = false;
    for glyph in line.glyphs.iter().filter(|g| !g.is_space()) {
        let c = glyph.first();
        horizontal |= is_in(HORIZONTAL, Some(glyph));
        if !("-=+|:".contains(c) || ('\u{2500}'..='\u{257f}').contains(&c)) {
            return false;
        }
    }
    horizontal
}

/// `line` without the edge drawn around a title, trimmed.
fn strip_horizontal<'a>(line: &Line<'a>) -> Line<'a> {
    let edge = |g: &Glyph<'_>| g.is_space() || is_in(HORIZONTAL, Some(g));
    let start = line.glyphs.iter().position(|g| !edge(g));
    let Some(start) = start else {
        return Line::default();
    };
    let end = line.glyphs.iter().rposition(|g| !edge(g)).unwrap_or(start);
    Line::from_glyphs(line.glyphs[start..=end].to_vec())
}

const TREE_GUIDES: [&str; 5] = ["│   ", "┃   ", "║   ", "|   ", "    "];
const TREE_BRANCHES: [&str; 8] = [
    "├── ",
    "└── ",
    "┣━━ ",
    "┗━━ ",
    "╠══ ",
    "╚══ ",
    "+-- ",
    "`-- ",
];

/// The depth of a tree branch line (`├── label` is 1) and how many glyphs
/// its guides take.
fn branch(line: &Line<'_>, indent: usize) -> Option<(usize, usize)> {
    let chars: Vec<char> = line.plain().chars().collect();
    let mut at = indent;
    let mut depth = 0;
    while at + 4 <= chars.len() {
        let chunk: String = chars[at..at + 4].iter().collect();
        if TREE_BRANCHES.contains(&chunk.as_str()) {
            return Some((depth + 1, at + 4));
        }
        if !TREE_GUIDES.contains(&chunk.as_str()) {
            return None;
        }
        depth += 1;
        at += 4;
    }
    None
}

/// A tree: a label, then branch lines under it.
fn tree<'a>(lines: &[Line<'a>], i: usize) -> Option<(Block<'a>, usize)> {
    let first = &lines[i];
    let indent = first.indent();
    // Prefix glyphs are one cell each, so glyph and column indices agree
    // up to the label.
    let indent_glyphs = first.glyphs.iter().position(|g| !g.is_space())?;
    if indent != indent_glyphs {
        return None;
    }
    let mut items = Vec::new();
    let mut j = i;
    if branch(first, indent).is_none() {
        // The root: a label with a branch under it.
        let next = lines.get(i + 1)?;
        if branch(next, indent) != Some((1, indent + 4)) {
            return None;
        }
        items.push(Item {
            depth: 0,
            number: None,
            line: first.trim(),
        });
        j += 1;
    }
    while let Some(line) = lines.get(j) {
        if line.is_blank() {
            break;
        }
        if let Some((depth, skip)) = branch(line, indent) {
            items.push(Item {
                depth,
                number: None,
                line: line.skip(skip).trim(),
            });
        } else if let Some(last) = items.last_mut().filter(|_| line.indent() > indent) {
            // A label on more than one line: guides, then the rest of it.
            let rest = line.slice(indent + 4 * last.depth, usize::MAX).trim();
            last.line = last.line.joined(&rest);
        } else {
            break;
        }
        j += 1;
    }
    let branches = items.iter().filter(|item| item.depth > 0).count();
    (branches > 0).then(|| (Block::List(normalize(items)), j))
}

/// A list item's marker: `(indent, number, columns before the text)`.
/// rich's Markdown writes numbers without a dot (` 1 first`); those
/// count only indented, and see [`list`].
fn marker(line: &Line<'_>) -> Option<(usize, Option<String>, usize)> {
    let indent = line.indent();
    let plain = line.plain();
    let rest = plain.trim_start();
    for bullet in ["• ", "- ", "* ", "◦ ", "▪ ", "‣ "] {
        if rest.starts_with(bullet) && !rest[bullet.len()..].trim().is_empty() {
            return Some((indent, None, indent + 2));
        }
    }
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if (1..=9).contains(&digits) {
        let after = &rest[digits..];
        if (after.starts_with(". ") || after.starts_with(") ")) && !after[2..].trim().is_empty() {
            return Some((
                indent,
                Some(rest[..digits].to_string()),
                indent + digits + 2,
            ));
        }
        if indent > 0 && after.starts_with(' ') && !after.trim().is_empty() {
            return Some((
                indent,
                Some(rest[..digits].to_string()),
                indent + digits + 1,
            ));
        }
    }
    None
}

/// Bullets or numbers, nested by indent.
fn list<'a>(lines: &[Line<'a>], i: usize) -> Option<(Block<'a>, usize)> {
    let (_, number, _) = marker(&lines[i])?;
    let bare = |line: &Line<'_>| {
        let plain = line.plain();
        let rest = plain.trim_start();
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        digits > 0 && rest[digits..].starts_with(' ')
    };
    // Numbers without dots: only a run of them, counting up.
    if let Some(number) = number.filter(|_| bare(&lines[i])) {
        let next = lines.get(i + 1).and_then(marker).and_then(|(_, n, _)| n);
        let following = number.parse::<u64>().ok().map(|n| (n + 1).to_string());
        if next.is_none() || next != following {
            return None;
        }
    }
    let mut items: Vec<Item<'a>> = Vec::new();
    let mut indents: Vec<usize> = Vec::new();
    let mut text_at = 0;
    let mut j = i;
    while let Some(line) = lines.get(j) {
        if line.is_blank() {
            break;
        }
        if let Some((indent, number, at)) = marker(line) {
            while indents.last().is_some_and(|&last| last > indent) {
                indents.pop();
            }
            if indents.last() != Some(&indent) {
                indents.push(indent);
            }
            items.push(Item {
                depth: indents.len() - 1,
                number,
                line: line.slice(at, usize::MAX).trim(),
            });
            text_at = at;
        } else if line.indent() >= text_at && !items.is_empty() {
            let last = items.last_mut().expect("an item");
            last.line = last.line.joined(&line.trim());
        } else {
            break;
        }
        j += 1;
    }
    Some((Block::List(normalize(items)), j))
}

/// Depths that start at 0 and go down one level at a time.
fn normalize(mut items: Vec<Item<'_>>) -> Vec<Item<'_>> {
    let lowest = items.iter().map(|item| item.depth).min().unwrap_or(0);
    let mut previous: Option<usize> = None;
    for item in &mut items {
        let depth = item.depth - lowest;
        item.depth = match previous {
            None => 0,
            Some(previous) => depth.min(previous + 1),
        };
        previous = Some(item.depth);
    }
    items
}

/// A rule, perhaps with a title in it.
fn rule<'a>(line: &Line<'a>) -> Option<Block<'a>> {
    let line = line.trim();
    let rule_char = |g: &Glyph<'_>| is_in("─━═-", Some(g));
    let lead = line.glyphs.iter().take_while(|g| rule_char(g)).count();
    if lead == line.glyphs.len() {
        return (lead >= 3).then_some(Block::Rule(None));
    }
    let trail = line
        .glyphs
        .iter()
        .rev()
        .take_while(|g| rule_char(g))
        .count();
    if lead < 3 || trail < 3 {
        return None;
    }
    let title = Line::from_glyphs(line.glyphs[lead..line.glyphs.len() - trail].to_vec());
    let spaced = title.glyphs.first().is_some_and(Glyph::is_space)
        && title.glyphs.last().is_some_and(Glyph::is_space);
    let title = title.trim();
    (spaced && !title.glyphs.is_empty()).then_some(Block::Rule(Some(title)))
}

/// A line on its own, all underlined: rich's Markdown h1 (bold underline)
/// or h2 (underline).
fn heading<'a>(lines: &[Line<'a>], i: usize) -> Option<Block<'a>> {
    let alone = (i == 0 || lines[i - 1].is_blank()) && lines.get(i + 1).is_none_or(Line::is_blank);
    if !alone {
        return None;
    }
    let line = lines[i].trim();
    let mut ink = line.glyphs.iter().filter(|g| !g.is_space()).peekable();
    ink.peek()?;
    let mut bold = true;
    for glyph in ink {
        if !glyph.underlined() || glyph.link().is_some() {
            return None;
        }
        bold &= glyph.flags().bold;
    }
    Some(Block::Heading(if bold { 1 } else { 2 }, line))
}

// ---------------------------------------------------------------------------
// Inline

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Flags {
    bold: bool,
    italic: bool,
    strike: bool,
}

/// Consecutive glyphs with one link and one set of flags.
struct Run<'a> {
    text: String,
    link: Option<&'a str>,
    flags: Flags,
}

/// `header`: a heading or a table's header, bold already, so not marked
/// bold.
fn runs<'a>(line: &Line<'a>, header: bool) -> Vec<Run<'a>> {
    let mut runs: Vec<Run<'a>> = Vec::new();
    for glyph in &line.glyphs {
        let (link, mut flags) = (glyph.link(), glyph.flags());
        flags.bold &= !header;
        match runs.last_mut() {
            Some(run) if run.link == link && run.flags == flags => run.text.push_str(&glyph.text),
            _ => runs.push(Run {
                text: glyph.text.clone(),
                link,
                flags,
            }),
        }
    }
    runs
}

/// `runs` grouped by link, in order.
fn by_link<'r, 'a>(runs: &'r [Run<'a>]) -> Vec<(Option<&'a str>, &'r [Run<'a>])> {
    let mut groups = Vec::new();
    let mut start = 0;
    for at in 1..=runs.len() {
        if at == runs.len() || runs[at].link != runs[start].link {
            groups.push((runs[start].link, &runs[start..at]));
            start = at;
        }
    }
    groups
}

/// Only links a reader can follow safely: web, mail, FTP, file and
/// relative ones.
fn safe_url(url: &str) -> Option<&str> {
    let url = url.trim();
    if url.is_empty() || url.chars().any(char::is_control) {
        return None;
    }
    let scheme_end = url.find(':');
    let path_start = url.find(['/', '?', '#']);
    match scheme_end {
        Some(end) if path_start.is_none_or(|path| end < path) => {
            let scheme = url[..end].to_ascii_lowercase();
            ["http", "https", "mailto", "ftp", "file"]
                .contains(&scheme.as_str())
                .then_some(url)
        }
        _ => Some(url),
    }
}

/// `text` with whatever would be read as Markdown escaped.
fn md_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (at, c) in text.char_indices() {
        if "\\`*_[]<>|~".contains(c) || (c == '&' && entity(&text[at + 1..])) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Whether text after an `&` would be read as a character reference
/// (`copy;`, `#65;`, `#x41;`).
fn entity(after: &str) -> bool {
    let name = after.strip_prefix('#').unwrap_or(after);
    let len = name.chars().take_while(char::is_ascii_alphanumeric).count();
    len > 0 && name[len..].starts_with(';')
}

/// A line that would start a heading, quote or list escaped.
fn md_escape_start(line: String) -> String {
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 && line[digits..].starts_with(['.', ')']) {
        return format!("{}\\{}", &line[..digits], &line[digits..]);
    }
    let rest = line.trim_start_matches(['#', '>', '+', '-', '=']);
    if rest.len() < line.len() && (rest.is_empty() || rest.starts_with(' ')) {
        return format!("\\{line}");
    }
    line
}

fn md_url(url: &str) -> String {
    url.replace(' ', "%20")
        .replace('(', "%28")
        .replace(')', "%29")
        .replace('<', "%3C")
        .replace('>', "%3E")
}

/// One run in Markdown, its emphasis inside any space at its ends.
fn md_run(run: &Run<'_>, extra: Flags) -> String {
    let flags = Flags {
        bold: run.flags.bold || extra.bold,
        italic: run.flags.italic || extra.italic,
        strike: run.flags.strike || extra.strike,
    };
    let core = run.text.trim();
    if core.is_empty() || flags == Flags::default() {
        return md_escape(&run.text);
    }
    let lead = &run.text[..run.text.len() - run.text.trim_start().len()];
    let trail = &run.text[run.text.trim_end().len()..];
    let mut open = String::new();
    if flags.strike {
        open.push_str("~~");
    }
    if flags.bold {
        open.push_str("**");
    }
    if flags.italic {
        open.push('*');
    }
    let close: String = open.chars().rev().collect();
    format!("{lead}{open}{}{close}{trail}", md_escape(core))
}

fn md_inline(line: &Line<'_>, extra: Flags, header: bool) -> String {
    let runs = runs(line, header);
    let mut out = String::new();
    for (link, group) in by_link(&runs) {
        let inner: String = group.iter().map(|run| md_run(run, extra)).collect();
        match link {
            Some(url) => {
                let _ = write!(out, "[{inner}]({})", md_url(url));
            }
            None => out.push_str(&inner),
        }
    }
    out
}

fn html_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn html_inline(line: &Line<'_>, header: bool) -> String {
    let runs = runs(line, header);
    let mut out = String::new();
    for (link, group) in by_link(&runs) {
        if let Some(url) = link {
            let _ = write!(out, "<a href=\"{}\">", html_escape(url));
        }
        for run in group {
            let flags = if run.text.trim().is_empty() {
                Flags::default()
            } else {
                run.flags
            };
            let tags = [
                (flags.bold, "strong"),
                (flags.italic, "em"),
                (flags.strike, "s"),
            ];
            for (on, tag) in tags {
                if on {
                    let _ = write!(out, "<{tag}>");
                }
            }
            out.push_str(&html_escape(&run.text));
            for (on, tag) in tags.iter().rev() {
                if *on {
                    let _ = write!(out, "</{tag}>");
                }
            }
        }
        if link.is_some() {
            out.push_str("</a>");
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Blocks

fn join(parts: impl Iterator<Item = String>, separator: &str) -> String {
    parts
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(separator)
}

/// `lines` without the indent they share and their trailing spaces.
fn dedent<'a>(lines: &[Line<'a>]) -> Vec<Line<'a>> {
    let indent = lines
        .iter()
        .filter(|line| !line.is_blank())
        .map(Line::indent)
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|line| line.slice(indent, usize::MAX).trim_end())
        .collect()
}

/// The links in `lines`, each once: `(text, url)`.
fn links(lines: &[Line<'_>]) -> Vec<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    for line in lines {
        let runs = runs(line, false);
        for (link, group) in by_link(&runs) {
            if let Some(url) = link {
                let text: String = group.iter().map(|run| run.text.as_str()).collect();
                let pair = (text.trim().to_string(), url.to_string());
                if !found.contains(&pair) {
                    found.push(pair);
                }
            }
        }
    }
    found
}

fn markdown_block(block: &Block<'_>) -> String {
    let none = Flags::default();
    match block {
        Block::Paragraph(lines) => join(
            lines
                .iter()
                .map(|line| md_escape_start(md_inline(line, none, false))),
            "\n",
        ),
        Block::Pre(lines) => {
            let lines = dedent(lines);
            let body: Vec<String> = lines.iter().map(Line::plain).collect();
            let body = body.join("\n");
            let longest = longest_run(&body, '`');
            let fence = "`".repeat(longest.max(2) + 1);
            let mut out = format!("{fence}text\n{body}\n{fence}");
            let links = links(&lines);
            if !links.is_empty() {
                out.push('\n');
                for (text, url) in links {
                    let _ = write!(out, "\n- [{}]({})", md_escape(&text), md_url(&url));
                }
            }
            out
        }
        Block::Heading(level, line) => {
            format!("{} {}", "#".repeat(*level), md_inline(line, none, true))
        }
        Block::Rule(None) => "---".into(),
        Block::Rule(Some(title)) => {
            let bold = Flags { bold: true, ..none };
            format!("---\n\n{}", md_inline(title, bold, false))
        }
        Block::List(items) => {
            // Where each depth's text starts.
            let mut at: Vec<usize> = vec![0];
            let mut out = Vec::new();
            for item in items {
                at.truncate(item.depth + 1);
                let indent = at[item.depth];
                let marker = match &item.number {
                    Some(number) => format!("{number}. "),
                    None => "- ".into(),
                };
                at.push(indent + marker.len());
                out.push(format!(
                    "{}{marker}{}",
                    " ".repeat(indent),
                    md_inline(&item.line, none, false)
                ));
            }
            out.join("\n")
        }
        Block::Table { header, rows } => {
            let columns = header
                .as_ref()
                .map(Vec::len)
                .into_iter()
                .chain(rows.iter().map(Vec::len))
                .max()
                .unwrap_or(0)
                .max(1);
            let row = |cells: &[Line<'_>], header: bool| -> String {
                let mut out = String::from("|");
                for column in 0..columns {
                    let cell = cells
                        .get(column)
                        .map(|c| md_inline(c, none, header))
                        .unwrap_or_default();
                    if cell.is_empty() {
                        out.push_str(" |");
                    } else {
                        let _ = write!(out, " {cell} |");
                    }
                }
                out
            };
            let mut out = vec![row(header.as_deref().unwrap_or(&[]), true)];
            out.push(format!("|{}", " --- |".repeat(columns)));
            out.extend(rows.iter().map(|cells| row(cells, false)));
            out.join("\n")
        }
        Block::Quote { title, body } => {
            let mut inner = Vec::new();
            if let Some(title) = title {
                let bold = Flags { bold: true, ..none };
                inner.push(md_inline(title, bold, false));
            }
            inner.extend(body.iter().map(markdown_block));
            let inner = join(inner.into_iter(), "\n\n");
            inner
                .lines()
                .map(|line| {
                    if line.is_empty() {
                        ">".to_string()
                    } else {
                        format!("> {line}")
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        }
    }
}

fn longest_run(text: &str, c: char) -> usize {
    let (mut longest, mut current) = (0, 0);
    for ch in text.chars() {
        current = if ch == c { current + 1 } else { 0 };
        longest = longest.max(current);
    }
    longest
}

fn html_block(block: &Block<'_>) -> String {
    match block {
        Block::Paragraph(lines) => {
            format!(
                "<p>{}</p>",
                join(lines.iter().map(|line| html_inline(line, false)), "\n")
            )
        }
        Block::Pre(lines) => {
            let lines = dedent(lines);
            let body: Vec<String> = lines.iter().map(|line| html_inline(line, false)).collect();
            format!("<pre>{}</pre>", body.join("\n"))
        }
        Block::Heading(level, line) => format!("<h{level}>{}</h{level}>", html_inline(line, true)),
        Block::Rule(None) => "<hr>".into(),
        Block::Rule(Some(title)) => {
            format!(
                "<hr>\n<p><strong>{}</strong></p>",
                html_inline(title, false)
            )
        }
        Block::List(items) => {
            let mut out = String::new();
            let mut at = 0;
            html_list(items, &mut at, 0, &mut out);
            out.trim_end().to_string()
        }
        Block::Table { header, rows } => {
            let mut out = String::from("<table>\n");
            if let Some(header) = header {
                out.push_str("<thead>\n<tr>");
                for cell in header {
                    let _ = write!(out, "<th>{}</th>", html_inline(cell, true));
                }
                out.push_str("</tr>\n</thead>\n");
            }
            out.push_str("<tbody>\n");
            for row in rows {
                out.push_str("<tr>");
                for cell in row {
                    let _ = write!(out, "<td>{}</td>", html_inline(cell, false));
                }
                out.push_str("</tr>\n");
            }
            out.push_str("</tbody>\n</table>");
            out
        }
        Block::Quote { title, body } => {
            let mut out = String::from("<blockquote>\n");
            if let Some(title) = title {
                let _ = writeln!(out, "<p><strong>{}</strong></p>", html_inline(title, false));
            }
            for block in body {
                out.push_str(&html_block(block));
                out.push('\n');
            }
            out.push_str("</blockquote>");
            out
        }
    }
}

/// The items from `at` on at `depth`, as lists, children nested.
fn html_list(items: &[Item<'_>], at: &mut usize, depth: usize, out: &mut String) {
    let mut open: Option<&'static str> = None;
    // The number an `<ol>` would give the next item.
    let mut next = 1;
    while let Some(item) = items.get(*at) {
        if item.depth < depth {
            break;
        }
        let tag = if item.number.is_some() { "ol" } else { "ul" };
        let number = item.number.as_deref().and_then(|n| n.parse::<u64>().ok());
        if open != Some(tag) {
            if let Some(previous) = open {
                let _ = writeln!(out, "</{previous}>");
            }
            match number.filter(|&n| n != 1) {
                Some(start) => {
                    let _ = writeln!(out, "<{tag} start=\"{start}\">");
                    next = start;
                }
                None => {
                    let _ = writeln!(out, "<{tag}>");
                    next = 1;
                }
            }
            open = Some(tag);
        }
        match number.filter(|&n| n != next) {
            Some(n) => {
                let _ = write!(out, "<li value=\"{n}\">");
                next = n;
            }
            None => out.push_str("<li>"),
        }
        next += 1;
        let _ = write!(out, "{}", html_inline(&item.line, false));
        *at += 1;
        if items.get(*at).is_some_and(|next| next.depth > depth) {
            out.push('\n');
            html_list(items, at, depth + 1, out);
        }
        out.push_str("</li>\n");
    }
    if let Some(tag) = open {
        let _ = writeln!(out, "</{tag}>");
    }
}

#[cfg(test)]
mod tests;
