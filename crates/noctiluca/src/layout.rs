//! The page as lines of cells, two ways:
//!
//! - [`reader`]: reader mode, the blocks reflowed into one readable column,
//!   with media regions and controls as pieces of their own between the
//!   text;
//! - [`projection`]: Chrome's own geometry snapped to cells, so columns
//!   stay side by side. The first projection (0.1): each box goes at its
//!   snapped place, its text rewrapped to its width, and a skyline per
//!   column pushes a box down below what is already in its columns. So
//!   text never shares a cell with text, and a column that grew pushes
//!   what is under it, not what is beside it. Controls show as faces and
//!   media as framed placeholders with their alt text. Fixed and sticky
//!   layers go on a pinned strip above the page, a docked strip under it,
//!   or their static place in it ([`Place`]); a block an opaque box above
//!   covers is not drawn, and a short text over a picture is drawn in the
//!   picture's cells ([`Projection::overlays`]).
//!
//! Every string here comes from the [model](crate::model), which has
//! cleaned it already.

use std::collections::HashMap;

use rich::Text;
use rich::cells::cell_len;

use crate::adapt::{Adapt, Rule};
use crate::engine::NodeId;
use crate::model::{
    Block, BlockKind, Check, Control, Log, MediaKind, Page, Place, Role, Run, SourcePage, Table,
};

mod source;

/// A run of text on a line with one style (a rich style definition).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Span {
    /// The text.
    pub text: String,
    /// Its style, as a rich style definition (`bold blue`); empty: none.
    pub style: String,
    /// The control it belongs to.
    pub control: Option<usize>,
    /// A small picture drawn over its cells (an emote, a badge): its
    /// source, a key of [`Page::inline_pictures`]. The text stands in
    /// where pictures are not drawn.
    pub picture: Option<String>,
}

impl Span {
    /// A run of `text` in `style`, with no control and no picture.
    pub fn new(text: impl Into<String>, style: impl Into<String>) -> Span {
        Span {
            text: text.into(),
            style: style.into(),
            control: None,
            picture: None,
        }
    }
}

/// A line of spans.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Line {
    /// The spans, left to right.
    pub spans: Vec<Span>,
}

impl Line {
    /// The line's text, without its styles.
    pub fn plain(&self) -> String {
        self.spans.iter().map(|s| s.text.as_str()).collect()
    }

    /// The line's width in cells.
    pub fn width(&self) -> usize {
        self.spans.iter().map(|s| cell_len(&s.text)).sum()
    }
}

/// The control the cell at `column` of `line` belongs to, if any: what a
/// click there uses.
pub fn control_at(line: &Line, column: usize) -> Option<usize> {
    let mut at = 0;
    for span in &line.spans {
        let width = cell_len(&span.text);
        if column < at + width {
            return span.control;
        }
        at += width;
    }
    None
}

/// What the views are asked to mark.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    /// Link hint labels, by control.
    pub hints: HashMap<usize, String>,
    /// Text to highlight (find in page), compared without case.
    pub find: Option<String>,
    /// The match find is on, highlighted more: (line, nth match on it).
    pub current: Option<(usize, usize)>,
    /// The terminal adaptations to apply (the defaults, or none for the
    /// faithful projection).
    pub adapt: Adapt,
    /// Where the user has scrolled each live log; a log not here follows
    /// its newest entries.
    pub logs: HashMap<NodeId, LogScroll>,
    /// The control under the pointer: drawn as a link, so a link the
    /// page gave the look of plain text (a headline) shows as one.
    pub hover: Option<usize>,
    /// Pictures are drawn (in an image protocol or in cells): reader mode
    /// then names a picture only when it could not be drawn.
    pub pictures: bool,
    /// Pictures are drawn in a terminal graphics protocol (Kitty, Sixel,
    /// iTerm2), not in cells: a picture of two cells shows what it is.
    pub graphics: bool,
}

/// Where a live log is scrolled.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LogScroll {
    /// At its newest entries, following them as they come.
    #[default]
    Follow,
    /// Scrolled up: this entry is the last in view, whatever comes after.
    Paused(u64),
}

/// `state` moved by `by` entries (up when negative) in `log`: moving down
/// to its newest entry follows it again.
pub fn scroll_log(log: &Log, state: LogScroll, by: isize) -> LogScroll {
    let Some(last) = log.entries.len().checked_sub(1) else {
        return LogScroll::Follow;
    };
    let at = match state {
        LogScroll::Follow => last,
        LogScroll::Paused(key) => log.entries.iter().position(|e| e.key == key).unwrap_or(0),
    };
    let to = (at as isize + by).clamp(0, last as isize) as usize;
    if to == last {
        LogScroll::Follow
    } else {
        LogScroll::Paused(log.entries[to].key)
    }
}

/// `state` of a log as `previous` was, kept for `next`, the log read
/// again: a log paused on an entry the page made again (a framework
/// rendering its list anew, or the log read another way, so its entries'
/// keys changed) stays paused on the entry of the same words, the one
/// whose entries before it match most, the newest of equals (#892).
pub(crate) fn hold_log(previous: &Log, next: &Log, state: LogScroll) -> LogScroll {
    let LogScroll::Paused(key) = state else {
        return state;
    };
    if next.entries.iter().any(|e| e.key == key) {
        return state;
    }
    let Some(at) = previous.entries.iter().position(|e| e.key == key) else {
        return state;
    };
    let words = |log: &Log, i: usize| log.entries[i].text();
    let said = words(previous, at);
    let mut best: Option<(usize, usize)> = None;
    for (j, entry) in next.entries.iter().enumerate() {
        if entry.text() != said {
            continue;
        }
        let score = (1..=3)
            .take_while(|&k| k <= at && k <= j && words(previous, at - k) == words(next, j - k))
            .count();
        if best.is_none_or(|(s, _)| score >= s) {
            best = Some((score, j));
        }
    }
    best.map_or(state, |(_, j)| LogScroll::Paused(next.entries[j].key))
}

#[cfg(test)]
thread_local! { static TEST_LOG_ENTRY_WRAPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) }; }
fn entry_lines(entry: &crate::model::Entry, width: usize, page: &Page, marks: &Marks) -> Vec<Line> {
    #[cfg(test)]
    TEST_LOG_ENTRY_WRAPS.with(|n| n.set(n.get() + 1));
    wrap(&spans(&entry.runs, "", page, marks), width, &[], &[])
}

/// The `rows` lines of `log` in view at `width` cells: its newest (or,
/// scrolled up, those up to the entry it is paused on) with the
/// [live tail](Rule::LiveTail); without it, from the entry Chrome shows
/// first. Padded to `rows`.
/// Entries outside that window do not need text layout.
pub fn log_lines(log: &Log, width: usize, rows: usize, page: &Page, marks: &Marks) -> Vec<Line> {
    if rows == 0 {
        return Vec::new();
    }
    let position = |key| log.entries.iter().position(|entry| entry.key == key);
    let (first, end, reverse) = if marks.adapt.on(Rule::LiveTail) {
        match marks.logs.get(&log.node).copied().unwrap_or_default() {
            LogScroll::Follow => (0, log.entries.len(), true),
            LogScroll::Paused(key) => match position(key) {
                Some(at) => (0, at + 1, true),
                None => (0, log.entries.len(), false),
            },
        }
    } else {
        (
            log.first_shown.and_then(position).unwrap_or(0),
            log.entries.len(),
            false,
        )
    };
    let mut lines = Vec::new();
    for offset in 0..end - first {
        let index = if reverse {
            end - 1 - offset
        } else {
            first + offset
        };
        let entry = entry_lines(&log.entries[index], width, page, marks);
        if reverse {
            lines.extend(entry.into_iter().rev());
        } else {
            lines.extend(entry);
        }
        if lines.len() >= rows {
            break;
        }
    }
    lines.truncate(rows);
    if reverse {
        lines.reverse();
    }
    // Paused near its start of a log longer than its rows, the log holds
    // still with its rows full: the entries after the paused one fill
    // what those before it do not. A log shorter than its rows shows to
    // the paused entry.
    if reverse && lines.len() < rows {
        let mut after = Vec::new();
        for entry in &log.entries[end..] {
            if lines.len() + after.len() >= rows {
                break;
            }
            after.extend(entry_lines(entry, width, page, marks));
        }
        if lines.len() + after.len() >= rows {
            lines.append(&mut after);
        }
    }
    lines.truncate(rows);
    lines.resize(rows, Line::default());
    lines
}

/// The style of a link hint's label, here and over Chrome's pixels: the
/// theme's `hint` role (its page ink on the accent ground, bold), which
/// reads whatever the terminal's own colours are. Named colours (`black
/// on yellow`) came out grey on mustard in some schemes.
pub(crate) const HINT_STYLE: &str = "hint";
/// A match of find in page, and the one find is on: theme styles too.
pub(crate) const FIND_STYLE: &str = "find.match";
pub(crate) const FIND_CURRENT_STYLE: &str = "find.current";

/// Lines as rich text, one per row, no wrapping.
pub fn to_text(lines: &[Line], marks: &Marks, first_row: usize) -> Text {
    let mut text = Text::new("").no_wrap(true);
    for (n, line) in lines.iter().enumerate() {
        if n > 0 {
            text.append("\n", None);
        }
        // Text's spans are byte offsets; matches are char offsets.
        let start = text.plain().len();
        for span in &line.spans {
            let hovered = marks.hover.is_some() && span.control == marks.hover;
            // (A hint's label keeps its own look: it is a theme style's
            // name, which takes no more words.)
            let style = if hovered && span.picture.is_none() && span.style != HINT_STYLE {
                Some(format!("{} {HOVER_STYLE}", span.style).as_str().into())
            } else {
                (!span.style.is_empty()).then(|| span.style.as_str().into())
            };
            text.append(&span.text, style);
        }
        if let Some(query) = marks.find.as_deref().filter(|q| !q.is_empty()) {
            let plain = line.plain();
            let byte = |c: usize| plain.char_indices().nth(c).map_or(plain.len(), |(b, _)| b);
            for (k, (at, len)) in matches(&plain, query).into_iter().enumerate() {
                let current = marks.current == Some((first_row + n, k));
                let style = if current {
                    FIND_CURRENT_STYLE
                } else {
                    FIND_STYLE
                };
                text.stylize(style, start + byte(at), start + byte(at + len));
            }
        }
    }
    text
}

/// The look of the control under the pointer: a link's.
const HOVER_STYLE: &str = "underline bright_blue";

/// Where `query` is in `line`, without case: (char start, char length).
pub fn matches(line: &str, query: &str) -> Vec<(usize, usize)> {
    let hay: Vec<char> = line.chars().flat_map(char::to_lowercase).collect();
    let needle: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    // Lowercasing can change a char count; only exact one-to-one cases
    // highlight.
    if needle.is_empty() || hay.len() != line.chars().count() {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut at = 0;
    while at + needle.len() <= hay.len() {
        if hay[at..at + needle.len()] == needle[..] {
            out.push((at, needle.len()));
            at += needle.len();
        } else {
            at += 1;
        }
    }
    out
}

/// The style of a run in a block. `inline` says the block is running
/// text: a link in it is underlined, as links in a sentence are. A link
/// that is its whole block (a card's headline, a menu's entry, a story's
/// title) is not: a page of them underlined and blue reads as one link,
/// and no browser draws them so. It keeps the page's colour instead.
fn run_style(run: &Run, base: &str, page: &Page, adapt: Adapt, inline: bool) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if !base.is_empty() {
        parts.push(base);
    }
    if run.bold {
        parts.push("bold");
    }
    if run.italic {
        parts.push("italic");
    }
    if run.code {
        parts.push("cyan");
    }
    let link = run
        .control
        .and_then(|i| page.controls.get(i))
        .is_some_and(|control| control.role == Role::Link);
    let background = crate::adapt::background();
    // Adapted, saturated colours stay, made readable; off, the page's own
    // colours, lightness inverted on a dark terminal. A link in running
    // text is the terminal's link colour; any other text keeps the
    // page's (an author's name in a chat, a red kicker).
    let raw = !adapt.on(Rule::PageColors);
    let color = run.color.as_deref().and_then(|css| {
        if raw {
            crate::adapt::raw_color(css, background)
        } else if !(link && inline) {
            crate::adapt::page_color(css, background)
        } else {
            None
        }
    });
    if let Some(color) = &color {
        parts.push(color);
    }
    // A button among words (a chat author's name, no brackets) with no
    // colour of the page's: the link colour says it can be used.
    let button = run
        .control
        .and_then(|i| page.controls.get(i))
        .is_some_and(|control| control.role == Role::Button);
    if button && color.is_none() && run.picture.is_none() {
        parts.push("bright_blue");
    }
    if run.picture.is_some() {
        parts.push("italic bright_black");
    }
    if link && inline {
        parts.push(if raw && color.is_some() {
            "underline"
        } else {
            "underline bright_blue"
        });
    }
    parts.join(" ")
}

/// Whether `runs` are running text with links in it, not links alone:
/// some of their words (a letter or a digit, not the bars and dots
/// between a menu's entries) belong to no link.
fn running_text(runs: &[Run], page: &Page) -> bool {
    runs.iter().any(|run| {
        run.picture.is_none()
            && run.twin != Some(crate::model::Twin::Shown)
            && !run
                .control
                .and_then(|i| page.controls.get(i))
                .is_some_and(|control| control.role == Role::Link)
            && run.text.chars().any(char::is_alphanumeric)
    })
}

/// The spans of `runs`, a hint label in front of each control's first run.
fn spans(runs: &[Run], base: &str, page: &Page, marks: &Marks) -> Vec<Span> {
    let mut out = Vec::new();
    let mut last = None;
    let inline = running_text(runs, page);
    for run in runs {
        // Of a pair of screen-reader twins, one is drawn: the spoken one,
        // adapted; the shown parts, faithful.
        let spoken = marks.adapt.on(Rule::ScreenReaderTwins);
        match run.twin {
            Some(crate::model::Twin::Shown) if spoken => continue,
            Some(crate::model::Twin::Spoken) if !spoken => continue,
            _ => {}
        }
        // A decorative picture in a line is dropped, adapted.
        if run
            .picture
            .as_ref()
            .is_some_and(|p| p.decorative && marks.adapt.on(Rule::DecorativeImages))
        {
            continue;
        }
        if run.control.is_some()
            && run.control != last
            && let Some(label) = run.control.and_then(|c| marks.hints.get(&c))
        {
            out.push(Span {
                text: format!("[{label}]"),
                style: HINT_STYLE.into(),
                control: run.control,
                picture: None,
            });
        }
        last = run.control;
        // A small picture in the line keeps its cells, its alt text
        // standing in for it, in one piece. One in front of the line's
        // text too small to show what its alt text says (a chat's badge
        // before the author: two cells for `moderator`) reads as that
        // text instead (the `badge-text` rule); one among the words (an
        // emote) stays a picture.
        let picture = run
            .picture
            .as_ref()
            .filter(|p| !p.src.is_empty() && marks.adapt.on(Rule::InlinePictures));
        let leading = out
            .iter()
            .all(|s: &Span| s.picture.is_some() || s.text.trim().is_empty());
        // (Where pictures are drawn in a graphics protocol, a badge is
        // drawn too: its picture says what it is. Two cells of half
        // blocks do not.)
        if let Some(alt) = picture
            .filter(|_| leading && marks.adapt.on(Rule::BadgeText) && !marks.graphics)
            .and_then(tiny_alt)
        {
            // A long name ("Twelve-Month Subscriber (One-Year Badge)
            // badge") is not read before every message: the badge says
            // nothing then.
            let Some(alt) = alt else {
                continue;
            };
            out.push(Span {
                text: alt,
                style: format!("{} dim", run_style(run, base, page, marks.adapt, inline))
                    .trim()
                    .to_string(),
                control: run.control,
                picture: None,
            });
            continue;
        }
        out.push(Span {
            text: match picture {
                Some(p) => inline_cells(&p.alt, p.width),
                None => run.text.clone(),
            },
            style: run_style(run, base, page, marks.adapt, inline),
            control: run.control,
            picture: picture.map(|p| p.src.clone()),
        });
    }
    out
}

/// Wrap `spans` to `width` cells: words kept whole where they fit, `\n`
/// breaking a line, `first` in front of the first line and `rest` in
/// front of the others.
pub fn wrap(spans: &[Span], width: usize, first: &[Span], rest: &[Span]) -> Vec<Line> {
    let width = width.max(1);
    let prefix_width = |p: &[Span]| p.iter().map(|s| cell_len(&s.text)).sum::<usize>();
    let mut lines = Vec::new();
    let mut line = Line {
        spans: first.to_vec(),
    };
    let mut used = prefix_width(first);
    let avail = |prefix: usize| width.saturating_sub(prefix).max(1);
    // Words: (text, span index), spaces as their own words.
    let mut words: Vec<(String, usize)> = Vec::new();
    for (i, span) in spans.iter().enumerate() {
        let mut word = String::new();
        for c in span.text.chars() {
            if c == ' ' || c == '\n' {
                if !word.is_empty() {
                    words.push((std::mem::take(&mut word), i));
                }
                words.push((c.to_string(), i));
            } else {
                word.push(c);
            }
        }
        if !word.is_empty() {
            words.push((word, i));
        }
    }
    let push = |line: &mut Line, text: &str, i: usize| {
        let span = &spans[i];
        match line.spans.last_mut() {
            Some(last)
                if last.style == span.style
                    && last.control == span.control
                    && last.picture.is_none()
                    && span.picture.is_none()
                    && !last.text.is_empty() =>
            {
                last.text.push_str(text)
            }
            _ => line.spans.push(Span {
                text: text.to_string(),
                style: span.style.clone(),
                control: span.control,
                picture: span.picture.clone(),
            }),
        }
    };
    let mut start_of_line = true;
    // The hanging indent of the line being wrapped (see [`hang`]), and
    // the spans a row it continues on starts with.
    let hanging = |from: usize| {
        if !rest.is_empty() {
            return 0;
        }
        let text: String = words[from..]
            .iter()
            .map(|(word, _)| word.as_str())
            .take_while(|word| *word != "\n")
            .flat_map(str::chars)
            .take(MAX_HANG + 2)
            .collect();
        let cells = hang(&text);
        if cells * 2 <= width { cells } else { 0 }
    };
    let mut indent = hanging(0);
    let continued = |indent: usize| -> Vec<Span> {
        if indent == 0 {
            rest.to_vec()
        } else {
            // (In the style its indent has: a tinted row's ground.)
            let style = spans.first().map_or("", |s| s.style.as_str());
            vec![Span::new("\u{a0}".repeat(indent), style)]
        }
    };
    for (at, (word, i)) in words.iter().enumerate() {
        let (word, i) = (word.as_str(), *i);
        if word == "\n" {
            lines.push(std::mem::replace(
                &mut line,
                Line {
                    spans: rest.to_vec(),
                },
            ));
            used = prefix_width(rest);
            start_of_line = true;
            indent = hanging(at + 1);
            continue;
        }
        if word == " " {
            if start_of_line {
                continue;
            }
            if used < width {
                push(&mut line, " ", i);
                used += 1;
            }
            continue;
        }
        let w = cell_len(word);
        if used + w > width && !start_of_line {
            // Drop the trailing space before breaking.
            if let Some(last) = line.spans.last_mut()
                && last.text.ends_with(' ')
            {
                last.text.pop();
            }
            lines.push(std::mem::replace(
                &mut line,
                Line {
                    spans: continued(indent),
                },
            ));
            used = prefix_width(rest) + indent;
        }
        if w > avail(used.min(width)) && used + w > width {
            // A word longer than a line: break it by characters.
            let mut chunk = String::new();
            for c in word.chars() {
                let cw = cell_len(&c.to_string());
                if used + cell_len(&chunk) + cw > width && !chunk.is_empty() {
                    push(&mut line, &chunk, i);
                    chunk.clear();
                    lines.push(std::mem::replace(
                        &mut line,
                        Line {
                            spans: continued(indent),
                        },
                    ));
                    used = prefix_width(rest) + indent;
                }
                chunk.push(c);
            }
            used += cell_len(&chunk);
            push(&mut line, &chunk, i);
        } else {
            push(&mut line, word, i);
            used += w;
        }
        start_of_line = false;
    }
    if let Some(last) = line.spans.last_mut() {
        while last.text.ends_with(' ') {
            last.text.pop();
        }
    }
    lines.push(line);
    lines
}

/// The most cells a wrapped line's rows hang in by.
const MAX_HANG: usize = 40;

/// The cells a line that keeps its indent hangs by when it wraps: its
/// held indent (no-break spaces, as the model holds the spaces of text
/// that keeps them: a line of code in a table cell), and a diff's `+` or
/// `-` sign with the spaces after it. A row the line continues on starts
/// under the line's own first word, so it reads as the same line, not as
/// a new one with no indent. 0 for a line that starts with a word.
fn hang(text: &str) -> usize {
    let chars: Vec<char> = text.chars().collect();
    let mut cells = chars.iter().take_while(|c| **c == '\u{a0}').count();
    if cells == 0 {
        return 0;
    }
    if matches!(chars.get(cells), Some('+' | '-'))
        && matches!(chars.get(cells + 1), Some(' ' | '\u{a0}'))
    {
        cells += 1;
        cells += chars[cells..]
            .iter()
            .take_while(|c| matches!(**c, ' ' | '\u{a0}'))
            .count();
    }
    if cells >= chars.len() || cells > MAX_HANG {
        return 0;
    }
    cells
}

/// A piece of the reader view.
#[derive(Clone, Debug, PartialEq)]
pub enum Piece {
    /// Lines of text.
    Text(Vec<Line>),
    /// A media region: an index into [`Page::media`], `rows` tall.
    Media {
        /// The region's index into [`Page::media`].
        index: usize,
        /// How many rows it takes.
        rows: u16,
    },
    /// Controls drawn as widgets: one control, or a group of radios.
    Controls(Vec<usize>),
    /// A video's or an audio's controls: an index into [`Page::media`].
    Player(usize),
}

impl Piece {
    /// How many rows it takes.
    pub fn rows(&self) -> usize {
        match self {
            Piece::Text(lines) => lines.len(),
            Piece::Media { rows, .. } => *rows as usize,
            Piece::Controls(controls) => controls.len().max(1),
            Piece::Player(_) => 1,
        }
    }
}

/// How many rows a media region takes in reader mode.
fn media_rows(height_px: f64) -> u16 {
    ((height_px / 20.0).ceil() as u16).clamp(2, 16)
}

/// A table as lines: columns sized to their text, shrunk to fit `width`
/// (the widest first), cells wrapped, a rule under a header row.
fn table_lines(table: &Table, width: usize, page: &Page, marks: &Marks) -> Vec<Line> {
    let mut lines = Vec::new();
    if !table.caption.is_empty() {
        lines.push(Line {
            spans: vec![Span::new(table.caption.clone(), "bold italic")],
        });
    }
    let columns = table.rows.iter().map(Vec::len).max().unwrap_or(0);
    if columns == 0 {
        return lines;
    }
    // A table with no header and no caption whose rows leave cells empty
    // (a list laid out as a table: a rank, an arrow's cell, a title; then
    // a row with only its last cell filled) is not a grid of data: ruled
    // into columns, each title wraps in a third of the width beside two
    // empty boxes. Its rows read as lines: a short first cell (the rank)
    // in front, the other cells after it, wrapped to the whole width
    // under it.
    let empty = |cell: &crate::model::Cell| cell.text().trim().is_empty();
    let headed = table.rows.iter().flatten().any(|cell| cell.header);
    let ragged = table
        .rows
        .iter()
        .filter(|row| row.iter().any(|c| !empty(c)))
        .filter(|row| row.len() < columns || row.iter().any(empty))
        .count();
    let filled = table
        .rows
        .iter()
        .filter(|row| row.iter().any(|c| !empty(c)))
        .count();
    if !headed && table.caption.is_empty() && columns > 1 && 2 * ragged >= filled.max(1) {
        let lead = table
            .rows
            .iter()
            .filter_map(|row| row.first())
            .map(|cell| cell_len(cell.text().trim()))
            .max()
            .unwrap_or(0);
        // A first column of labels a few cells wide hangs in front.
        let hang = if (1..=6).contains(&lead) { lead + 1 } else { 0 };
        for row in &table.rows {
            if row.iter().all(empty) {
                continue;
            }
            let first: Vec<Span> = match row.first().filter(|_| hang > 0) {
                Some(cell) => {
                    // The cell's own runs, so a link in it stays a
                    // control (its click and its hint); the padding is
                    // a span of its own.
                    let mut label = spans(&cell.runs, "bright_black", page, marks);
                    if let Some(span) = label.first_mut() {
                        span.text = span.text.trim_start().to_string();
                    }
                    if let Some(span) = label.last_mut() {
                        span.text = span.text.trim_end().to_string();
                    }
                    let len: usize = label.iter().map(|s| cell_len(&s.text)).sum();
                    label.push(Span::new(" ".repeat(hang.saturating_sub(len)), ""));
                    label
                }
                None => Vec::new(),
            };
            let indent = vec![Span::new(" ".repeat(hang), "")];
            let mut content: Vec<Span> = Vec::new();
            for cell in row.iter().skip(usize::from(hang > 0)) {
                if empty(cell) {
                    continue;
                }
                if !content.is_empty() {
                    content.push(Span::new("  ", ""));
                }
                content.extend(spans(&cell.runs, "", page, marks));
            }
            if content.is_empty() && first.iter().all(|s| s.text.trim().is_empty()) {
                continue;
            }
            lines.extend(wrap(&content, width, &first, &indent));
        }
        return lines;
    }
    let mut widths = vec![1usize; columns];
    for row in &table.rows {
        for (c, cell) in row.iter().enumerate() {
            widths[c] = widths[c].max(cell_len(&cell.text()).min(60));
        }
    }
    let separators = 3 * (columns - 1);
    let budget = width.saturating_sub(separators).max(columns);
    while widths.iter().sum::<usize>() > budget {
        let (widest, _) = widths
            .iter()
            .enumerate()
            .max_by_key(|(_, w)| **w)
            .unwrap_or((0, &1));
        if widths[widest] <= 4 {
            break;
        }
        widths[widest] -= 1;
    }
    for (r, row) in table.rows.iter().enumerate() {
        let cells: Vec<Vec<Line>> = (0..columns)
            .map(|c| match row.get(c) {
                Some(cell) => {
                    let base = if cell.header { "bold" } else { "" };
                    wrap(&spans(&cell.runs, base, page, marks), widths[c], &[], &[])
                }
                None => vec![Line::default()],
            })
            .collect();
        let height = cells.iter().map(Vec::len).max().unwrap_or(1);
        for k in 0..height {
            let mut line = Line::default();
            for (c, cell) in cells.iter().enumerate() {
                if c > 0 {
                    line.spans.push(Span::new(" │ ", "dim"));
                }
                let part = cell.get(k).cloned().unwrap_or_default();
                let pad = widths[c].saturating_sub(part.width());
                line.spans.extend(part.spans);
                if c + 1 < columns {
                    line.spans.push(Span::new(" ".repeat(pad), ""));
                }
            }
            lines.push(line);
        }
        if r == 0 && row.iter().all(|c| c.header) {
            let rule = widths
                .iter()
                .map(|w| "─".repeat(*w))
                .collect::<Vec<_>>()
                .join("─┼─");
            lines.push(Line {
                spans: vec![Span::new(rule, "dim")],
            });
        }
    }
    lines
}

/// The reader's measure: its lines are at most this many cells.
pub const READER_MEASURE: usize = 80;

/// The margin at the left of the reader's column in a view `width` cells
/// wide: what centres its [measure](READER_MEASURE).
pub fn reader_margin(width: u16) -> u16 {
    (width.saturating_sub(READER_MEASURE as u16)) / 2
}

/// Whether the reader shows `page`'s article alone (it has one, and the
/// adaptations are on), not the whole page.
pub fn reads_article(page: &Page, marks: &Marks) -> bool {
    page.article.is_some() && !marks.adapt.is_none()
}

/// Words compared as a reader sees them: runs of white space as one.
fn clean_words(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The page in reader mode at `width` cells: pieces of text, media and
/// controls, in reading order.
pub fn reader(page: &Page, width: u16, marks: &Marks) -> Vec<Piece> {
    #[cfg(test)]
    crate::app::TEST_READER_LAYOUTS.with(|n| n.set(n.get() + 1));
    // A measure: lines a reader's eye can follow, centred in a wide
    // terminal ([`reader_margin`] is the margin the view leaves).
    let width = (width.max(10) as usize).min(READER_MEASURE);
    let mut pieces: Vec<Piece> = Vec::new();
    let mut text: Vec<Line> = Vec::new();
    let mut previous: Option<&BlockKind> = None;
    let flush = |text: &mut Vec<Line>, pieces: &mut Vec<Piece>| {
        while text.last().is_some_and(|l| l.plain().is_empty()) {
            text.pop();
        }
        if !text.is_empty() {
            pieces.push(Piece::Text(std::mem::take(text)));
        }
    };
    // The article alone, when the page has one: not the site's menus, its
    // sidebars and its footer around it. With the adaptations off (`a`),
    // the whole page in its source's order, as before.
    let (b, end) = match page.article.filter(|_| !marks.adapt.is_none()) {
        Some((from, end)) => (from.min(page.blocks.len()), end.min(page.blocks.len())),
        None => (0, page.blocks.len()),
    };
    let article = end - b < page.blocks.len();
    // Its headline first: a page that puts the lead picture before the
    // `<h1>` in its source still opens on the headline.
    let headline = (b..end.min(b + 8))
        .find(|&i| matches!(page.blocks[i].kind, BlockKind::Heading(1)))
        .filter(|&i| article && i > b);
    let mut order: Vec<usize> = headline.into_iter().collect();
    order.extend((b..end).filter(|i| Some(*i) != headline));
    // A picture's credit (an agency's name), read once: dimmed after its
    // figure's caption, or under the picture when it has none. The
    // credit's own paragraph is skipped. (Its text, whether it is still
    // to come after the caption, and how many blocks it may still be
    // looked for in.)
    let mut credit: Option<(String, bool, usize)> = None;
    let credit_line = |credit: &str| {
        wrap(
            &[Span::new(credit.to_string(), "italic bright_black")],
            width,
            &[],
            &[],
        )
    };
    let mut at = 0;
    while at < order.len() {
        let b = order[at];
        at += 1;
        let block = &page.blocks[b];
        if let Some((words, after_caption, left)) = &mut credit {
            if *left == 0 {
                credit = None;
            } else if matches!(block.kind, BlockKind::Paragraph) {
                *left -= 1;
                let plain: String = block.runs.iter().map(|r| r.text.as_str()).collect();
                if clean_words(&plain) == clean_words(words) {
                    if !*after_caption {
                        credit = None;
                    }
                    continue;
                }
            }
        }
        // A drawing with no name (an icon, a rule, a quote mark) says
        // nothing in a column of text.
        if let BlockKind::Media(m) = block.kind
            && page.media[m].kind == MediaKind::Svg
            && page.media[m].alt.trim().is_empty()
            && page.media[m].text.trim().is_empty()
        {
            continue;
        }
        // Inside the article's box, a menu or a sidebar (related links,
        // a share bar) is still not the article.
        if article && block.region.is_some() {
            continue;
        }
        let tight = matches!(
            (previous, &block.kind),
            (Some(BlockKind::ListItem { .. }), BlockKind::ListItem { .. })
                | (Some(BlockKind::Control(_)), BlockKind::Control(_))
        );
        if previous.is_some()
            && !tight
            && !matches!(block.kind, BlockKind::Control(_) | BlockKind::Media(_))
        {
            text.push(Line::default());
        }
        let quote: Vec<Span> = (0..block.quote).map(|_| Span::new("│ ", "dim")).collect();
        let inner = width.saturating_sub(2 * block.quote as usize).max(8);
        match &block.kind {
            BlockKind::Heading(level) => {
                let base = match level {
                    1 => "bold underline",
                    2 => "bold",
                    _ => "bold",
                };
                let mut runs = block.runs.clone();
                for run in &mut runs {
                    run.text = run.text.replace('\n', " ");
                }
                text.extend(wrap(
                    &spans(&runs, base, page, marks),
                    width,
                    &quote,
                    &quote,
                ));
            }
            BlockKind::Paragraph => {
                let base = if block.quote > 0 { "italic" } else { "" };
                let _ = inner;
                text.extend(wrap(
                    &spans(&block.runs, base, page, marks),
                    width,
                    &quote,
                    &quote,
                ));
                // The caption a credit waited for: the credit under it.
                if let Some((words, true, _)) = &credit {
                    text.extend(credit_line(words));
                    credit = None;
                }
            }
            BlockKind::ListItem { depth, marker } => {
                let indent = "  ".repeat(depth.saturating_sub(1) as usize);
                let marker = if marker.is_empty() {
                    String::new()
                } else {
                    format!("{marker} ")
                };
                let hang = " ".repeat(cell_len(&marker).max(2));
                let mut first = quote.clone();
                first.push(Span::new(format!("{indent}{marker}"), "bright_black"));
                if marker.is_empty() {
                    first.push(Span::new(hang.clone(), ""));
                }
                let mut rest = quote.clone();
                rest.push(Span::new(format!("{indent}{hang}"), ""));
                text.extend(wrap(
                    &spans(&block.runs, "", page, marks),
                    width,
                    &first,
                    &rest,
                ));
            }
            BlockKind::Code => {
                let mut first = quote.clone();
                first.push(Span::new("▏", "bright_black"));
                // Code is cut by characters, never by words.
                let code = code_spans(&block.runs, page, marks);
                text.extend(code_rows(&code, width, &first, &first));
            }
            BlockKind::Table(table) => {
                text.extend(table_lines(table, width, page, marks));
            }
            BlockKind::Media(index)
                if marks.adapt.on(Rule::DecorativeImages)
                    && crate::adapt::decoration(page, *index) => {}
            BlockKind::Media(index) if crate::indicator::instead(page, *index, marks.adapt) => {}
            BlockKind::Indicator(index) => {
                if let Some(lines) =
                    crate::indicator::reader_lines(page, *index, width, marks.adapt)
                {
                    text.extend(lines);
                }
            }
            BlockKind::Log(index) => {
                for entry in &page.logs[*index].entries {
                    text.extend(wrap(
                        &spans(&entry.runs, "", page, marks),
                        width,
                        &quote,
                        &quote,
                    ));
                }
            }
            BlockKind::Media(index) => {
                let media = &page.media[*index];
                let kind = match media.kind {
                    MediaKind::Image => "image",
                    MediaKind::Video => "video",
                    MediaKind::Audio => "audio",
                    MediaKind::Canvas => "canvas",
                    MediaKind::Svg => "drawing",
                    MediaKind::Frame => "frame",
                };
                // A picture is named only by words it has: none for one
                // with no alt text (a bare "image" says nothing the
                // picture's place does not), and none when its figure's
                // caption already says the same, so it is read once. A
                // player keeps its kind, which names what its keys work.
                let picture = matches!(
                    media.kind,
                    MediaKind::Image | MediaKind::Svg | MediaKind::Canvas
                );
                // Alt text is for a picture that cannot be drawn: none
                // under one that is (pictures on, its load not ended
                // empty), and none for an icon (a few cells) either way.
                // (With picture descriptions on, the `captions`
                // adaptation, a drawn picture's alt text is read too.)
                let drawn = marks.pictures && !media.empty && !marks.adapt.on(Rule::Captions);
                let icon = media.rect.width <= crate::adapt::WORD_ICON_PX
                    && media.rect.height <= crate::adapt::WORD_ICON_PX;
                let alt = if picture && (media.alt.is_empty() || media.captioned || drawn || icon) {
                    String::new()
                } else if media.alt.is_empty() {
                    kind.to_string()
                } else {
                    format!("{kind}: {}", media.alt)
                };
                if previous.is_some() {
                    text.push(Line::default());
                }
                flush(&mut text, &mut pieces);
                // A video's region shows its poster, then its frames while
                // it plays, over its controls. What it is called goes
                // under the picture, as a caption does.
                if matches!(media.kind, MediaKind::Image | MediaKind::Video) {
                    pieces.push(Piece::Media {
                        index: *index,
                        rows: media_rows(media.rect.height),
                    });
                }
                if !alt.is_empty() {
                    text.extend(wrap(
                        &[Span::new(alt, "italic bright_black")],
                        width,
                        &quote,
                        &quote,
                    ));
                }
                if !media.credit.is_empty() {
                    if media.figure_caption {
                        credit = Some((media.credit.clone(), true, 3));
                    } else {
                        text.extend(credit_line(&media.credit));
                        credit = Some((media.credit.clone(), false, 3));
                    }
                }
                // A drawing's own words (a dial's number), as it reads now.
                if !media.text.is_empty() && media.text != media.alt {
                    text.extend(wrap(
                        &[Span::new(media.text.clone(), "")],
                        width,
                        &quote,
                        &quote,
                    ));
                }
                flush(&mut text, &mut pieces);
                if matches!(media.kind, MediaKind::Video | MediaKind::Audio) {
                    pieces.push(Piece::Player(*index));
                }
            }
            BlockKind::Control(index) => {
                if previous.is_some() && !tight {
                    text.push(Line::default());
                }
                flush(&mut text, &mut pieces);
                // Radios of one group, one after another, are one widget.
                let mut group = vec![*index];
                let control = &page.controls[*index];
                if control.role == Role::Radio && control.group.is_some() {
                    while let Some(BlockKind::Control(next)) = order
                        .get(at)
                        .and_then(|&n| page.blocks.get(n))
                        .map(|b| &b.kind)
                    {
                        let other = &page.controls[*next];
                        if other.role == Role::Radio && other.group == control.group {
                            group.push(*next);
                            at += 1;
                        } else {
                            break;
                        }
                    }
                }
                pieces.push(Piece::Controls(group));
            }
        }
        previous = Some(&page.blocks[b].kind);
    }
    flush(&mut text, &mut pieces);
    pieces
}

/// A text box's lines (a textarea, a code editor), one a row as Chrome
/// draws them, each cut by characters to `width` cells; the first after
/// the box's hint.
fn editor_lines(
    control: &Control,
    index: usize,
    first: &[Span],
    width: usize,
    gutter: &[String],
) -> Vec<Line> {
    let style = if control.disabled { "dim" } else { "" };
    let value = control.value.as_deref().unwrap_or_default();
    // What stands before each line (its number), and as many cells
    // before the rows a long line wraps onto.
    let cells = gutter.iter().map(|g| cell_len(g)).max().unwrap_or(0);
    let width = width.saturating_sub(cells).max(1);
    let mut lines = Vec::new();
    for (k, row) in value.split('\n').enumerate() {
        let lead = if k == 0 { first } else { &[] };
        for (n, mut line) in wrap_chars(&Span::new(row, style), width, lead, &[])
            .into_iter()
            .enumerate()
        {
            for span in &mut line.spans {
                span.control = Some(index);
            }
            if cells > 0 {
                let label = gutter.get(k).filter(|_| n == 0).map_or("", String::as_str);
                let pad = " ".repeat(cells - cell_len(label));
                line.spans
                    .insert(0, Span::new(format!("{label}{pad}"), "bright_black"));
            }
            lines.push(line);
        }
    }
    // A number past the value's last line: the empty line the value ends
    // with, which its text does not say.
    for label in gutter.iter().skip(value.split('\n').count()) {
        lines.push(Line {
            spans: vec![Span::new(label.clone(), "bright_black")],
        });
    }
    lines
}

/// One span cut into lines of `width` cells by characters.
/// A code block's runs as spans: code's colour, and the page's own where
/// it gives one (a highlighter's keywords and strings).
fn code_spans(runs: &[Run], page: &Page, marks: &Marks) -> Vec<Span> {
    runs.iter()
        .filter(|run| run.picture.is_none())
        .map(|run| {
            // (Code's colour once: a `<pre>`'s runs are code already.)
            let base = if run.code { "" } else { "cyan" };
            Span::new(
                run.text.clone(),
                run_style(run, base, page, marks.adapt, false),
            )
        })
        .collect()
}

/// Code's rows: a row for each of its lines, cut by characters to
/// `width` (each row after the first of a line starts with `rest`).
fn code_rows(spans: &[Span], width: usize, first: &[Span], rest: &[Span]) -> Vec<Line> {
    let prefix = |p: &[Span]| p.iter().map(|s| cell_len(&s.text)).sum::<usize>();
    let mut rows = Vec::new();
    let mut line = Line {
        spans: first.to_vec(),
    };
    let mut used = prefix(first);
    for span in spans {
        let mut chunk = String::new();
        for c in span.text.chars() {
            if c == '\n' {
                if !chunk.is_empty() {
                    line.spans.push(Span {
                        text: std::mem::take(&mut chunk),
                        ..span.clone()
                    });
                }
                rows.push(std::mem::replace(
                    &mut line,
                    Line {
                        spans: first.to_vec(),
                    },
                ));
                used = prefix(first);
                continue;
            }
            let w = cell_len(&c.to_string());
            if used + w > width && used > prefix(rest) {
                if !chunk.is_empty() {
                    line.spans.push(Span {
                        text: std::mem::take(&mut chunk),
                        ..span.clone()
                    });
                }
                rows.push(std::mem::replace(
                    &mut line,
                    Line {
                        spans: rest.to_vec(),
                    },
                ));
                used = prefix(rest);
            }
            chunk.push(c);
            used += w;
        }
        if !chunk.is_empty() {
            line.spans.push(Span {
                text: chunk,
                ..span.clone()
            });
        }
    }
    rows.push(line);
    rows
}

fn wrap_chars(span: &Span, width: usize, first: &[Span], rest: &[Span]) -> Vec<Line> {
    let prefix = |p: &[Span]| p.iter().map(|s| cell_len(&s.text)).sum::<usize>();
    let mut lines = Vec::new();
    let mut line = Line {
        spans: first.to_vec(),
    };
    let mut used = prefix(first);
    let mut chunk = String::new();
    for c in span.text.chars() {
        let w = cell_len(&c.to_string());
        if used + w > width && !chunk.is_empty() {
            line.spans
                .push(Span::new(std::mem::take(&mut chunk), span.style.clone()));
            lines.push(std::mem::replace(
                &mut line,
                Line {
                    spans: rest.to_vec(),
                },
            ));
            used = prefix(rest);
        }
        chunk.push(c);
        used += w;
    }
    if !chunk.is_empty() {
        line.spans.push(Span::new(chunk, span.style.clone()));
    }
    lines.push(line);
    lines
}

/// A control's face as the projection draws it in `cells` cells: with
/// [icon buttons](Rule::IconButtons) off, an icon-only button shows as
/// its picture would, a shaded box.
pub fn face_in(control: &Control, adapt: Adapt, cells: usize) -> String {
    if adapt.on(Rule::WrapActionLabels)
        && matches!(control.role, Role::Button | Role::Tab | Role::MenuItem)
    {
        // (A face that is not its name: the words a button shows; an
        // icon's glyph only where it has no name to wrap.)
        let face = control
            .glyph
            .as_deref()
            .filter(|glyph| {
                !control.icon_only
                    || control.name.is_empty()
                    // The words it keeps for screen readers ("Theme").
                    || (glyph.chars().filter(|c| c.is_alphabetic()).count() >= 3
                        && !glyph.ends_with('…'))
                    // An icon's name too wide for its box of a few
                    // cells (an editor's toolbar, a code view's fold
                    // chevron in its gutter): its glyph.
                    || (cells <= 3
                        && cells < cell_len(&control.name) + 2
                        && (!control.name.contains(' ') || glyph.chars().count() <= 2))
            })
            .unwrap_or(&control.name);
        return format!("[ {face} ]");
    }
    if control.icon_only && control.role == Role::Button && !adapt.on(Rule::IconButtons) {
        return "░".repeat(cells.max(1));
    }
    face(control)
}

/// `first` then `spans` on one line of at most `width` cells, its last
/// cell a `…` when cut.
fn cut_line(first: &[Span], spans: &[Span], width: usize) -> Line {
    let mut line = Line::default();
    let mut used = 0;
    let all: Vec<&Span> = first.iter().chain(spans).collect();
    let total: usize = all.iter().map(|s| cell_len(&s.text)).sum();
    // A button's short face (`[B]`) too wide for its cells loses its
    // brackets, not what it says ([`cut_face`]).
    if total > width
        && let [span] = all.as_slice()
        && span.control.is_some()
    {
        let bare = cut_face(&span.text, width);
        if !bare.contains('…') {
            line.spans.push(Span {
                text: bare,
                ..(*span).clone()
            });
            return line;
        }
    }
    for span in all {
        let mut text = String::new();
        for c in span.text.chars() {
            let w = cell_len(&c.to_string());
            if total > width && used + w + 1 > width {
                text.push('…');
                used = width;
                break;
            }
            text.push(c);
            used += w;
        }
        line.spans.push(Span {
            text,
            style: span.style.clone(),
            control: span.control,
            picture: span.picture.clone(),
        });
        if used >= width {
            break;
        }
    }
    line
}

/// At most this many cells wide, a picture in a line whose alt text needs
/// more reads as its alt text ([`tiny_alt`]).
const TINY_PICTURE_CELLS: usize = 3;
/// A tiny picture's alt text is read when it is at most this many cells
/// (a trailing "badge" word left out): a role's name, `moderator`.
const TINY_ALT_CELLS: usize = 14;

/// What a tiny picture in a line reads as, where it is not drawn: `None`
/// when the picture has room for what it shows, or no alt text; else
/// its alt text in one piece (no-break spaces), without a trailing
/// "badge", when that is short ([`TINY_ALT_CELLS`]), and nothing
/// (`Some(None)`) when it is long.
fn tiny_alt(picture: &crate::model::Picture) -> Option<Option<String>> {
    let cells = ((picture.width / 8.0).round() as usize).clamp(1, 12);
    let alt = picture.alt.trim();
    if cells > TINY_PICTURE_CELLS || alt.is_empty() || cell_len(alt) <= cells {
        return None;
    }
    let name = match alt.rsplit_once(char::is_whitespace) {
        Some((name, last)) if last.eq_ignore_ascii_case("badge") => name.trim_end(),
        _ => alt,
    };
    if cell_len(name) > TINY_ALT_CELLS {
        return Some(None);
    }
    Some(Some(
        name.chars()
            .map(|c| if c.is_whitespace() { '\u{a0}' } else { c })
            .collect(),
    ))
}

/// The cells a small picture in a line takes, as text: its alt text (or
/// `▫`) cut or padded to its width in cells (a cell is 8 CSS pixels, one
/// to twelve of them), in one piece (no-break spaces), so wrapping never
/// splits it. The picture is drawn over them; where it is not, the text
/// stands in.
pub fn inline_cells(alt: &str, width_px: f64) -> String {
    let cells = ((width_px / 8.0).round() as usize).clamp(1, 12);
    let alt = if alt.trim().is_empty() {
        "▫"
    } else {
        alt.trim()
    };
    let mut out = String::new();
    let mut used = 0;
    let total = cell_len(alt);
    for c in alt.chars() {
        let c = if c == ' ' { '\u{a0}' } else { c };
        let w = cell_len(&c.to_string());
        if used + w > cells || (total > cells && used + w + 1 > cells) {
            if total > cells && used < cells {
                out.push('…');
                used += 1;
            }
            break;
        }
        out.push(c);
        used += w;
    }
    while used < cells {
        out.push('\u{a0}');
        used += 1;
    }
    out
}

/// A face without the spaces inside its brackets: `[ Send ]` as `[Send]`.
fn compact_face(face: &str) -> String {
    match face.strip_prefix("[ ").and_then(|f| f.strip_suffix(" ]")) {
        Some(name) => format!("[{name}]"),
        None => face.to_string(),
    }
}

/// A control's face in text: what it is and what it holds.
pub fn face(control: &Control) -> String {
    let value = control.value.as_deref().unwrap_or("");
    let name = &control.name;
    match control.role {
        Role::Button | Role::MenuItem | Role::Tab => match &control.glyph {
            // An icon button's glyph; its name is in its hint and lists.
            Some(glyph) => format!("[{glyph}]"),
            None => format!("[ {name} ]"),
        },
        Role::Link => name.clone(),
        Role::CheckBox | Role::Switch => {
            let mark = match control.checked {
                Some(Check::On) => "x",
                Some(Check::Mixed) => "-",
                _ => " ",
            };
            format!("[{mark}] {name}")
        }
        Role::Radio => {
            let mark = if control.checked == Some(Check::On) {
                "•"
            } else {
                " "
            };
            format!("({mark}) {name}")
        }
        Role::Password => format!("{name} [{}]", "•".repeat(8)),
        Role::ComboBox | Role::ListBox => format!("{name} ‹{value} ▾›"),
        Role::Slider => format!("{name} ◀ {value} ▶"),
        Role::TextBox | Role::SearchBox | Role::SpinButton => format!("{name} [{value}_]"),
    }
}

/// A text box of more than one line, laid out more than two rows tall
/// (a textarea, a code editor): drawn as its lines, not as a face.
fn multi_line(control: &Control, ch: f64) -> bool {
    matches!(control.role, Role::TextBox | Role::SearchBox)
        && control.rect.height > 2.0 * ch
        && control.value.as_deref().is_some_and(|v| v.contains('\n'))
}

/// The most blank rows the projection keeps between two boxes.
const MAX_GAP_ROWS: usize = 200;
/// The play mark on a video that is not playing, as the PoC drew it: a
/// light box with a `▶` at the region's bottom left, the rest of the row
/// as it was. `None` for other media, a playing video, or no room.
pub fn play_mark(media: &crate::model::Media, width: usize) -> Option<Line> {
    if media.kind != MediaKind::Video || media.playback.is_some_and(|p| p.playing()) || width < 3 {
        return None;
    }
    Some(Line {
        spans: vec![
            Span::new(" ▶ ", "bold black on white"),
            Span::new("░".repeat(width - 3), "bright_black"),
        ],
    })
}

/// A picture of fewer rows than this, with a name, shows its name where
/// pictures are drawn as cells.
pub const NAMED_PICTURE_ROWS: usize = 3;

/// Whether a picture's `name` reads in a box of `cols` by `rows` cells:
/// all of it fits, or the box is wide enough for most of a name.
pub fn name_reads(name: &str, cols: usize, rows: usize) -> bool {
    const WIDE: usize = 12;
    cols >= 4
        && rows < NAMED_PICTURE_ROWS
        && !name.trim().is_empty()
        && (cols >= WIDE
            || wrap(&[Span::new(name.trim().to_string(), "")], cols, &[], &[]).len() <= rows)
}

/// Pictures at least this many rows tall get an `Image:` line.
const CAPTIONED_ROWS: usize = 3;
fn picture_lines(
    media: &crate::model::Media,
    rows: usize,
    width: usize,
    captioned: bool,
    control: Option<usize>,
) -> Vec<Line> {
    // Its alt text stands in the box until the picture is drawn over it,
    // and where none is (pictures off, one that never loads): one row,
    // centred in the box's rows and cut with `…` to its columns. Never a
    // paragraph wrapped over the box, which reads as the page's prose; and
    // never a word broken inside over rows (`CoolC` / `atStr`).
    let alt: Vec<String> = if captioned || media.alt.trim().is_empty() || width < 4 {
        Vec::new()
    } else if rows >= NAMED_PICTURE_ROWS
        || media
            .alt
            .split_whitespace()
            .any(|word| cell_len(word) > width)
    {
        vec![crate::clean::truncate(media.alt.trim(), width)]
    } else {
        // A small picture's name is the picture: over its rows when they
        // hold all of it, else one row cut with `…` (a logo's long name
        // in a two-row box: `British Broadcast…`, not `British` over
        // `Broadcasting…`, which reads as a label split over rows).
        let alt: Vec<String> = wrap(&[Span::new(media.alt.clone(), "")], width, &[], &[])
            .iter()
            .map(Line::plain)
            .collect();
        if alt.len() > rows {
            vec![crate::clean::truncate(media.alt.trim(), width)]
        } else {
            alt
        }
    };
    let first = (rows - alt.len().min(rows)) / 2;
    // A small picture shown as its name ([`name_reads`]) is its name and
    // nothing else: no placeholder's ground behind it.
    let named = !alt.is_empty()
        && matches!(media.kind, MediaKind::Image | MediaKind::Svg)
        && name_reads(&media.alt, width, rows);
    let fill = if named { " " } else { "░" };
    let mut lines: Vec<_> = (0..rows)
        .map(|r| {
            let label = r
                .checked_sub(first)
                .and_then(|k| alt.get(k))
                .map(|l| crate::clean::truncate(l, width))
                .unwrap_or_default();
            let pad = width.saturating_sub(cell_len(&label));
            Line {
                spans: vec![
                    Span {
                        control,
                        // Named, the words are the picture; otherwise they
                        // only stand in for it, dim.
                        ..Span::new(label, if named { "italic" } else { "italic dim" })
                    },
                    Span {
                        control,
                        ..Span::new(fill.repeat(pad), "bright_black")
                    },
                ],
            }
        })
        .collect();
    if let Some(mark) = play_mark(media, width)
        && let Some(last) = lines.last_mut()
    {
        *last = mark;
    }
    lines
}

/// The text of wrapped `lines` as one run of spans again, a space where a
/// line ended: for wrapping what is left of a paragraph to another width.
fn rejoined(lines: &[Line]) -> Vec<Span> {
    let mut spans: Vec<Span> = Vec::new();
    for line in lines {
        if let (Some(last), Some(next)) = (spans.last().cloned(), line.spans.first()) {
            // Inside one link or one style, the space is part of it.
            let same = last.style == next.style && last.control == next.control;
            spans.push(Span {
                text: " ".into(),
                style: if same { last.style } else { String::new() },
                control: last.control.filter(|_| same),
                picture: None,
            });
        }
        spans.extend(line.spans.iter().cloned());
    }
    spans
}

/// Take `cells` cells off the end of a picture's placeholder row.
fn narrow_placeholder(line: &mut Line, cells: usize) {
    let Some(last) = line.spans.last_mut() else {
        return;
    };
    for _ in 0..cells {
        if !last.text.ends_with('░') {
            break;
        }
        last.text.pop();
    }
}

/// A short run of text ([`Item::run`]) is at most this many cells (and a
/// quarter of the screen): a tab's name, a date, a logo's words.
const RUN_CELLS: usize = 32;

/// A box Chrome put at least this many rows (of the terminal's cell
/// height) under the one above it is set apart from it (a paragraph's
/// margin): it keeps a blank row between them.
const SET_APART: f64 = 0.8;

/// How far apart, in pixels, the tops of two boxes side by side may be
/// for them to be one row (a headline's first line and the picture beside
/// it are a pixel or two apart).
const LEVEL_PIXELS: f64 = 2.5;

/// A picture at most this many rows tall is small (an avatar, an icon):
/// it sits on the row of the text beside it.
const SMALL_PICTURE_ROWS: usize = 3;

/// The rows a button's label may take beyond those Chrome gave its box.
const LABEL_EXTRA_ROWS: usize = 3;

/// The widest gutter, in cells, between two boxes of one row.
const LEVEL_GUTTER_CELLS: usize = 6;

/// One-row boxes on one line at most this many cells apart start on one
/// row (a label and its value).
const LINE_GAP_CELLS: usize = 8;

/// The room Chrome left over a table's row, as a part of a terminal row,
/// that keeps a blank row over it when the rows above pushed it down.
const PUSHED_GAP: f64 = 0.4;

/// How far right of a box's left edge, in cells, a row under it may
/// start and still be in that box's column.
const CONTAINER_INSET: usize = 3;
/// How far above a row, in rows, a box may end and still be the box
/// the row is under: a run too long for its row does not move left of it.
const CONTAINER_ROWS: f64 = 2.5;

/// The most rows a media region takes in the projection.
const MAX_MEDIA_ROWS: usize = 200;

/// The page projected by Chrome's geometry into a canvas `columns` wide,
/// with cells of `cell` CSS pixels: the lines, one per row.
pub fn projection(page: &Page, columns: u16, cell: (f64, f64), marks: &Marks) -> Vec<Line> {
    project(page, columns, cell, marks).lines
}

/// Where a media region landed in the projection: its first row and
/// column, its size in cells, and which of [`Page::media`] it shows. A
/// picture is drawn over these cells.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Region {
    /// Its first row.
    pub row: usize,
    /// Its first column.
    pub column: usize,
    /// Its width in cells.
    pub cols: usize,
    /// Its height in cells.
    pub rows: usize,
    /// Which of [`Page::media`] it shows.
    pub media: usize,
}

impl Region {
    /// Whether it covers row `row`.
    pub fn on(&self, row: usize) -> bool {
        (self.row..self.row + self.rows).contains(&row)
    }
}

/// The [`projection`], with what each row is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Projection {
    /// The lines, one per row.
    pub lines: Vec<Line>,
    /// Each row's key, stable across readings of the page: the node of the
    /// first box on it (its `backendNodeId`) and which of the box's lines
    /// it is. A scroll view anchors on it, so the row in view stays when
    /// the page grows above it.
    pub keys: Vec<u64>,
    /// Where each row is on the page, in CSS pixels from its top: its
    /// box's top plus its line's offset. Chrome's scroll follows it.
    pub y: Vec<f64>,
    /// Each key's row.
    pub rows: HashMap<u64, usize>,
    /// Each live log's place: its node, its first row and its rows.
    pub logs: Vec<(NodeId, usize, usize)>,
    /// The media regions, in the order they were placed.
    pub regions: Vec<Region>,
    /// The small pictures in lines, one row each, with their sources (keys
    /// of [`Page::inline_pictures`]); their `media` is `usize::MAX`.
    pub inline: Vec<(Region, String)>,
    /// Short texts drawn over a picture's cells (a duration badge on a
    /// thumbnail), as (row, column, line): already in [`lines`](Self::lines),
    /// and drawn again over the picture once it shows.
    pub overlays: Vec<(usize, usize, Line)>,
    /// The page's top bars ([`Place::Pinned`]), projected on their own:
    /// drawn above the page, never scrolled.
    pub pinned: Option<Box<Projection>>,
    /// Its bottom bars ([`Place::Docked`]: cookie banners, sign-up bars),
    /// projected on their own: drawn under the page, above the status bar.
    pub docked: Option<Box<Projection>>,
}

/// Which part of the page a projection holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Part {
    Flow,
    Pinned,
    Docked,
    Overlay(usize),
    Foreground(NodeId),
}

/// How far down `part` moves `block`'s boxes, in CSS pixels; `None` when
/// it is not in `part`. `docked` is the top of the highest docked layer.
fn shift(page: &Page, block: &Block, part: Part, pinned: f64, docked: f64) -> Option<f64> {
    let layer_index = block.stack.layer;
    if let Part::Foreground(node) = part {
        return (block.node == node).then_some(-block.rect.y);
    }
    if let Part::Overlay(index) = part {
        let dialog = page.overlays.get(index)?;
        return (layer_index == Some(dialog.layer)).then(|| -page.layers[dialog.layer].rect.y);
    }
    if layer_index.is_some_and(|index| page.overlays.iter().any(|d| d.layer == index)) {
        return None;
    }
    let Some(layer) = layer_index.and_then(|l| page.layers.get(l)) else {
        return (part == Part::Flow).then_some(0.0);
    };
    let base = match (layer.place, part) {
        (Place::Flow, Part::Flow) => 0.0,
        (Place::Pinned, Part::Pinned) => pinned,
        (Place::Docked, Part::Docked) => docked,
        _ => return None,
    };
    Some(layer.top - base - layer.rect.y)
}

impl Projection {
    /// The page's y, in CSS pixels, of row `row` (past the end, the last
    /// row's).
    pub fn y_of(&self, row: usize) -> f64 {
        self.y
            .get(row)
            .or(self.y.last())
            .copied()
            .unwrap_or_default()
    }
}

/// The [`projection`] with its rows' keys and page positions, and the
/// page's pinned and docked strips.
pub fn project(page: &Page, columns: u16, cell: (f64, f64), marks: &Marks) -> Projection {
    project_with_logs(page, columns, cell, marks, &mut Vec::new())
}

/// Project one source-declared dialog independently of the page flow.
/// Its control indices continue to refer to the original page.
pub fn project_overlay(
    page: &Page,
    index: usize,
    columns: u16,
    cell: (f64, f64),
    marks: &Marks,
) -> Option<Projection> {
    page.overlays.get(index)?;
    Some(project_part(
        page,
        None,
        columns,
        cell,
        marks,
        Part::Overlay(index),
        &mut Vec::new(),
    ))
}

pub(crate) fn project_foreground(
    page: &Page,
    node: NodeId,
    columns: u16,
    cell: (f64, f64),
    marks: &Marks,
) -> Projection {
    project_part(
        page,
        None,
        columns,
        cell,
        marks,
        Part::Foreground(node),
        &mut Vec::new(),
    )
}

pub(crate) fn project_source_overlay(
    source: &SourcePage,
    index: usize,
    columns: u16,
    cell: (f64, f64),
    marks: &Marks,
) -> Option<Projection> {
    source.page().overlays.get(index)?;
    Some(project_part(
        source.page(),
        Some(source),
        columns,
        cell,
        marks,
        Part::Overlay(index),
        &mut Vec::new(),
    ))
}

pub(crate) fn project_source_foreground(
    source: &SourcePage,
    node: NodeId,
    columns: u16,
    cell: (f64, f64),
    marks: &Marks,
) -> Projection {
    project_part(
        source.page(),
        Some(source),
        columns,
        cell,
        marks,
        Part::Foreground(node),
        &mut Vec::new(),
    )
}

#[derive(Clone, Debug)]
pub(crate) struct LogSlot {
    pub node: NodeId,
    pub region: Region,
    pub part: Part,
}

pub(crate) fn project_with_logs(
    page: &Page,
    columns: u16,
    cell: (f64, f64),
    marks: &Marks,
    slots: &mut Vec<LogSlot>,
) -> Projection {
    project_pair(page, None, columns, cell, marks, slots)
}

/// Project the exact source relationships paired with this page.
pub fn project_source(
    source: &SourcePage,
    columns: u16,
    cell: (f64, f64),
    marks: &Marks,
) -> Projection {
    project_source_with_logs(source, columns, cell, marks, &mut Vec::new())
}

pub(crate) fn project_source_with_logs(
    source: &SourcePage,
    columns: u16,
    cell: (f64, f64),
    marks: &Marks,
    slots: &mut Vec<LogSlot>,
) -> Projection {
    project_pair(source.page(), Some(source), columns, cell, marks, slots)
}

fn project_pair(
    page: &Page,
    source: Option<&SourcePage>,
    columns: u16,
    cell: (f64, f64),
    marks: &Marks,
    slots: &mut Vec<LogSlot>,
) -> Projection {
    let mut main = project_part(page, source, columns, cell, marks, Part::Flow, slots);
    for (place, part) in [(Place::Pinned, Part::Pinned), (Place::Docked, Part::Docked)] {
        if !page.layers.iter().any(|l| l.place == place) {
            continue;
        }
        let strip = project_part(page, source, columns, cell, marks, part, slots);
        if strip.lines.is_empty() {
            continue;
        }
        let strip = Some(Box::new(strip));
        match part {
            Part::Pinned => main.pinned = strip,
            _ => main.docked = strip,
        }
    }
    main
}

/// A top or bottom bar this tall in rows at most has its one-line items
/// on one row.
const MAX_BAR_ROWS: usize = 4;

/// Cells a run of controls at the right edge keeps for each control when
/// it has to shorten them: `[`, a letter, `…` and `]`.
const MIN_FACE: usize = 4;

/// `face` (a control's face, `[Sign Up]`) cut to `width` cells with `…`,
/// its closing bracket kept.
fn cut_face(face: &str, width: usize) -> String {
    if cell_len(face) <= width {
        return face.to_string();
    }
    // A short face (an icon's glyph, `[B]`) keeps what it says and loses
    // its brackets: its ground still marks it as a button.
    if let Some(bare) = face
        .strip_prefix('[')
        .and_then(|f| f.strip_suffix(']'))
        .map(str::trim)
        .filter(|b| !b.is_empty() && cell_len(b) <= width.min(2))
    {
        return bare.to_string();
    }
    let (inner, close) = match face.strip_suffix(']') {
        Some(inner) if width >= 3 => (inner, "]"),
        _ => (face, ""),
    };
    let room = width.saturating_sub(cell_len(close) + 1);
    let mut out = String::new();
    let mut used = 0;
    for c in inner.chars() {
        let w = cell_len(&c.to_string());
        if used + w > room {
            break;
        }
        out.push(c);
        used += w;
    }
    format!("{}…{close}", out.trim_end())
}

/// The fewest cells a face is cut to so that its row's boxes stay on
/// one row.
const MIN_WHOLE_FACE: usize = 8;

/// A tinted table cell's ground: its left and right in Chrome, and the
/// tint as a rich style (`on rgb(…)`).
type RowFill = (f64, f64, String);

/// A box to place: where Chrome put it, and what it holds.
struct Item {
    source: Option<usize>,
    anchor: Option<f64>,
    allocation: Option<(usize, usize)>,
    top: f64,
    bottom: f64,
    left: f64,
    /// Unclipped source edges for a source-container transform. Terminal
    /// clipping must not erase a pane to the right before it is stacked.
    source_x: (usize, usize),
    x0: usize,
    x1: usize,
    /// Text to wrap to the box's width, with a first-line prefix; or
    /// lines kept as they are (code, media).
    wrap: Option<(Vec<Span>, Vec<Span>)>,
    /// Original code, retained until source allocation gives its final width.
    code: Option<Vec<Span>>,
    lines: Vec<Line>,
    /// The node it shows.
    node: crate::engine::NodeId,
    /// The live log it is.
    log: Option<NodeId>,
    /// A media region's index and its picture's rows (the lines after
    /// are its caption).
    media: Option<(usize, usize, usize)>,
    /// Kept to one line, cut with `…` (a control's face).
    one_line: bool,
    /// A control's face that a full row can hold: never split over rows.
    /// It takes the cells it needs where it can ([`min_cells`]), and is
    /// cut with `…` inside its brackets where it cannot.
    whole: bool,
    /// A whole face whose box holds at least half of it: a button that
    /// shows its label on the page, a little wider in cells than in the
    /// page's font (or clipped by the page to its box). It is cut with
    /// `…` to keep its row's boxes on one row. (Not an icon button named
    /// in words, whose box is a few cells: that one moves whole.)
    shrinks: bool,
    /// A short text Chrome set on one line (a tab's `View history`, a
    /// byline's date, a logo's name): it takes the cells its whole text
    /// needs where there are any free beside it ([`min_cells`]), rather
    /// than wrap a word onto a row of its own. Where there are none, it
    /// wraps as before: unlike a face, it is never cut.
    run: bool,
    /// A table cell's row (the table's node, the row's index): the
    /// cells of a row start on one terminal row.
    row: Option<(crate::engine::NodeId, usize)>,
    /// A picture's `Image:` caption, wrapped under it to the box's
    /// width once the box has its final columns (a snapped grid can
    /// narrow it).
    caption: Option<Vec<Span>>,
    /// A text box of several lines: its control and its hint, its lines
    /// wrapped once the box has its final columns (a snapped grid or a
    /// source allocation can narrow it), and what stands before each
    /// line (its number: [`gutter_rows`]), as wide as the gutter.
    editor: Option<(usize, Vec<Span>, Vec<String>)>,
    /// The float it is in: an index into [`Page::floats`].
    float: Option<usize>,
    /// The group of one-row boxes Chrome put on one line that it is in.
    line: Option<usize>,
}

/// One part of the page projected ([`project`]).
fn project_part(
    page: &Page,
    source: Option<&SourcePage>,
    columns: u16,
    cell: (f64, f64),
    marks: &Marks,
    part: Part,
    slots: &mut Vec<LogSlot>,
) -> Projection {
    let context = source.map(|source| source::Context::new(source, marks.adapt));
    let source = context.as_ref();
    let columns = columns.max(10) as usize;
    let (cw, ch) = (cell.0.max(1.0), cell.1.max(1.0));
    let origin_x = match part {
        Part::Foreground(node) => page
            .blocks
            .iter()
            .find(|b| b.node == node)
            .map_or(0.0, |b| b.rect.x),
        Part::Overlay(index) => page
            .overlays
            .get(index)
            .and_then(|d| page.layers.get(d.layer))
            .map_or(0.0, |layer| layer.rect.x),
        _ => 0.0,
    };
    let mut items: Vec<Item> = Vec::new();
    // The tinted cells of each table row (a diff's added and removed
    // lines): their columns in Chrome and the tint, filled in under the
    // row's text once it is placed.
    let mut row_fills: HashMap<(crate::engine::NodeId, usize), Vec<RowFill>> = HashMap::new();
    // The tops of the highest pinned and docked layers: each strip starts
    // at its first.
    let top_of = |place: Place| {
        page.layers
            .iter()
            .filter(|l| l.place == place)
            .map(|l| l.top)
            .fold(f64::INFINITY, f64::min)
    };
    let (pinned_top, docked_top) = (top_of(Place::Pinned).max(0.0), top_of(Place::Docked));
    let in_part = |block: &Block| shift(page, block, part, pinned_top, docked_top);
    // The pictures this part draws: a box over one of them is in its
    // pixels, or (a short text) drawn in its cells.
    let adapt = marks.adapt;
    // The icons that read as their names in the page's flow: each keeps
    // its icon's box, its name running on over the free cells after it.
    let mut icon_names: std::collections::HashSet<crate::engine::NodeId> =
        std::collections::HashSet::new();
    // Their rows, once placed: (row, the box's columns, the name, the
    // control it is the face of).
    let mut icon_rows: Vec<(usize, usize, usize, String, Option<usize>)> = Vec::new();
    let pictured: std::collections::HashSet<usize> = page
        .blocks
        .iter()
        .filter(|b| !b.stack.covered && in_part(b).is_some())
        .filter_map(|b| match b.kind {
            BlockKind::Media(m) => Some(m),
            _ => None,
        })
        .filter(|&m| {
            let media = &page.media[m];
            !(adapt.on(Rule::DecorativeImages) && crate::adapt::decoration(page, m))
                && !(adapt.on(Rule::TextOverPictures)
                    && crate::adapt::picture_of_text(media, cell.1.max(1.0)))
                && !(adapt.on(Rule::BadgeText) && crate::adapt::icon_of_name(media, marks.graphics))
        })
        .collect();
    // Short texts over a picture: (the picture, the box), placed in its
    // cells once it has its place.
    let mut overlaid: Vec<(usize, Item)> = Vec::new();
    let source_snap = |left: f64, right: f64| -> (usize, usize) {
        let start = (((left - origin_x) / cw).round().max(0.0) as usize).min(usize::MAX - 1);
        (
            start,
            (((right - origin_x) / cw).round().max(0.0) as usize).max(start + 1),
        )
    };
    let snap = |left: f64, right: f64| -> (usize, usize) {
        // Both edges round, so boxes that touch in Chrome touch here and
        // never share a column.
        let x0 = (((left - origin_x) / cw).round().max(0.0) as usize).min(columns - 1);
        let x1 = (((right - origin_x) / cw).round() as usize).clamp(x0 + 1, columns);
        (x0, x1)
    };
    let text_item = |node: crate::engine::NodeId,
                     rect: crate::engine::Rect,
                     left: f64,
                     right: f64,
                     spans: Vec<Span>,
                     first: Vec<Span>| {
        let (x0, x1) = snap(left, right);
        Item {
            source: None,
            anchor: None,
            allocation: None,
            top: rect.y,
            bottom: rect.bottom(),
            left,
            source_x: source_snap(left, right),
            x0,
            x1,
            wrap: Some((spans, first)),
            code: None,
            lines: Vec::new(),
            node,
            log: None,
            media: None,
            one_line: false,
            whole: false,
            shrinks: false,
            run: false,
            row: None,
            caption: None,
            editor: None,
            float: None,
            line: None,
        }
    };
    // Landmarks that collapse: on a narrow terminal, with the rule, in the
    // page's flow (not in a top or bottom bar).
    let collapsed: Vec<bool> = page
        .regions
        .iter()
        .enumerate()
        .map(|(n, r)| {
            part == Part::Flow
                && adapt.on(Rule::CollapseNav)
                && columns < crate::adapt::NARROW_COLUMNS as usize
                && r.collapsible
                && r.rect.height > 1.5 * ch
                && page
                    .blocks
                    .iter()
                    .filter(|b| b.region == Some(n))
                    .all(|b| in_part(b) == Some(0.0))
        })
        .collect();
    // Boxes that shrank: (item, its height before in CSS pixels, its
    // columns before), whose saved rows move what is under them up.
    let mut shrunk: Vec<(usize, f64, usize, usize)> = Vec::new();
    // Columns freed by a collapsed sidebar: (top, bottom, first, end), for
    // the boxes beside it to move into.
    let mut freed: Vec<(f64, f64, usize, usize)> = Vec::new();
    // Controls: one row each, cut rather than wrapped.
    let mut one_row: Vec<usize> = Vec::new();
    // One-row faces in boxes taller than a row and a half.
    let mut tall_faces: Vec<usize> = Vec::new();
    // Text items by what made them, for folding labels into titles: the
    // item, whether its block is a heading, and the block's layer.
    let mut texts: Vec<(usize, bool, Option<usize>)> = Vec::new();
    // The one-row indicators among them (a bar, steps, stars).
    let mut indicator_items: Vec<usize> = Vec::new();
    // The items of each top or bottom bar's blocks, by the bar's layer,
    // with the shift its block took: their rows are settled together.
    let mut bar_items: Vec<(usize, usize, f64)> = Vec::new();
    for (r, region) in page.regions.iter().enumerate() {
        if !collapsed[r] {
            continue;
        }
        // One row: its name, then its links, as many as fit.
        let name = if region.label.is_empty() {
            match region.kind {
                crate::model::RegionKind::Navigation => "Navigation",
                crate::model::RegionKind::Complementary => "Aside",
            }
            .to_string()
        } else {
            region.label.clone()
        };
        let mut row = vec![Span::new(format!("≡ {name}:"), "bold")];
        let mut seen = std::collections::HashSet::new();
        for block in page.blocks.iter().filter(|b| b.region == Some(r)) {
            let links = block.runs.iter().filter_map(|run| run.control);
            let controls = match block.kind {
                BlockKind::Control(c) => vec![c],
                _ => links.collect(),
            };
            for c in controls {
                if seen.insert(c) {
                    let mut first = Vec::new();
                    if let Some(label) = marks.hints.get(&c) {
                        first.push(Span {
                            text: format!("[{label}]"),
                            style: HINT_STYLE.into(),
                            control: Some(c),
                            picture: None,
                        });
                    }
                    row.push(Span::new(" ", ""));
                    row.extend(first);
                    row.push(Span {
                        text: page.controls[c].name.clone(),
                        style: "underline bright_blue".into(),
                        control: Some(c),
                        picture: None,
                    });
                }
            }
        }
        let (x0, mut x1) = snap(region.rect.x, region.rect.right());
        // A sidebar (taller than a few rows) gives its columns to what is
        // beside it, and its row spans the page.
        let side = region.rect.height > 3.0 * ch;
        if side {
            freed.push((region.rect.y, region.rect.bottom(), x0, x1));
            x1 = columns;
        }
        let mut line = wrap(&row, x1 - x0, &[], &[]).swap_remove(0);
        if row.len() > line.spans.len() {
            line.spans.push(Span::new(" …", "dim"));
        }
        let mut rect = region.rect;
        rect.height = ch;
        items.push(Item {
            source: None,
            anchor: None,
            allocation: None,
            top: rect.y,
            bottom: rect.y + ch,
            left: rect.x,
            source_x: source_snap(rect.x, rect.right()),
            x0,
            x1,
            wrap: None,
            code: None,
            lines: vec![line],
            node: region.node,
            log: None,
            media: None,
            one_line: false,
            whole: false,
            shrinks: false,
            run: false,
            row: None,
            caption: None,
            editor: None,
            float: None,
            line: None,
        });
        if !side {
            shrunk.push((items.len() - 1, region.rect.height, x0, x1));
        }
    }
    // A shelf's strip, under its box: what it shows of its items, and
    // the arrows that page it.
    if part == Part::Flow && adapt.on(Rule::Shelves) {
        for shelf in &page.shelves {
            let (x0, x1) = snap(shelf.rect.x, shelf.rect.right());
            let top = shelf.rect.bottom();
            items.push(Item {
                // The shelf's own node: the strip moves with what moves it
                // (a grid above it that gained rows).
                source: source.and_then(|s| s.node_index(shelf.node)),
                anchor: None,
                allocation: None,
                top,
                bottom: top + ch,
                left: shelf.rect.x,
                source_x: source_snap(shelf.rect.x, shelf.rect.right()),
                x0,
                x1,
                wrap: None,
                code: None,
                lines: vec![crate::shelf::strip(
                    &shelf.clipped(columns as f64 * cw),
                    x1 - x0,
                )],
                node: shelf.node,
                log: None,
                media: None,
                one_line: false,
                whole: false,
                shrinks: false,
                run: false,
                row: None,
                caption: None,
                editor: None,
                float: None,
                line: None,
            });
        }
    }
    for (block_index, block) in page.blocks.iter().enumerate() {
        if block.region.is_some_and(|r| collapsed[r]) || block.stack.covered {
            continue;
        }
        let Some(dy) = in_part(block) else {
            continue;
        };
        // A shelf's own arrows: its strip pages it.
        if part == Part::Flow
            && adapt.on(Rule::Shelves)
            && let BlockKind::Control(c) = block.kind
            && crate::shelf::pages_a_shelf(&page.shelves, &page.controls[c], (cw, ch))
        {
            continue;
        }
        // A short text inside a picture whose pixels are Chrome's own of
        // its box is in those pixels already (a duration badge over a
        // thumbnail): drawn again, it stood over its own picture a few
        // pixels off. Without pictures the text is all there is, so it
        // stays. (A link's words too: the thumbnail's link holds
        // them, and the picture and the title still take its hint.)
        // So is text the page sets over such a picture, wholly inside it,
        // however much (a terminal player's lines over its canvas), when
        // it holds no control.
        if matches!(block.kind, BlockKind::Paragraph | BlockKind::Code)
            && block.runs.iter().all(|r| r.picture.is_none())
            && pictured.iter().any(|&m| {
                let media = &page.media[m];
                let r = media.rect;
                let short = matches!(block.kind, BlockKind::Paragraph)
                    && block.rect.height <= 1.5 * ch
                    && block.rect.width <= r.width / 3.0;
                let set_over =
                    block.stack.over == Some(m) && block.runs.iter().all(|r| r.control.is_none());
                marks.pictures
                    && media.captured
                    && media.picture.is_some()
                    && (short || set_over)
                    && block.rect.x >= r.x - 0.5
                    && block.rect.right() <= r.right() + 0.5
                    && block.rect.y >= r.y - 0.5
                    && block.rect.bottom() <= r.bottom() + 0.5
            })
        {
            continue;
        }
        // Art over a picture is in the picture's pixels: it takes no rows.
        let over = block.stack.over.filter(|m| pictured.contains(m));
        if over.is_some() && matches!(block.kind, BlockKind::Media(_)) {
            continue;
        }
        let first_item = items.len();
        // Wholly above or left of the page: text moved off screen for
        // screen readers only (Wikipedia's reference back-links sit
        // 100,000 pixels up), never shown.
        if (block.rect.bottom() < 0.0 || block.rect.right() < 0.0)
            && !source.is_some_and(|s| source::has_alias(s, block_index, marks))
        {
            continue;
        }
        // In a top or bottom bar, wholly above it: a skip link parked at
        // `top: -1000px` until it is focused (focused, the page moves it
        // into view, and the next reading has it there). Chrome shows it
        // nowhere, wherever the page is scrolled.
        if matches!(part, Part::Pinned | Part::Docked) && block.rect.bottom() + dy < 0.0 {
            continue;
        }
        // Scrolled out of a shelf's box sideways: Chrome shows it only
        // once the shelf is paged to it.
        if block
            .stack
            .shelf
            .and_then(|k| page.shelves.get(k))
            .is_some_and(|s| s.clipped(columns as f64 * cw).hides(&block.rect))
        {
            continue;
        }
        // A block's text wraps within the box that holds it; but text that
        // sits well inside that box (after an avatar in a flex row) keeps
        // to where it is, and one line keeps to its own end, so what is
        // beside it keeps its columns.
        let framed = block.frame.width > 0.0;
        let left = if framed && block.rect.x - block.frame.x <= 2.0 * cw {
            block.rect.x.min(block.frame.x)
        } else {
            block.rect.x
        };
        let one_line = block.rect.height <= 1.5 * ch;
        let right = if framed && !(one_line && block.frame.right() - block.rect.right() > 2.0 * cw)
        {
            block.frame.right().max(block.rect.right())
        } else {
            block.rect.right()
        };
        match &block.kind {
            BlockKind::Table(table) => {
                if !table.caption.is_empty() {
                    let caption = vec![Span::new(table.caption.clone(), "bold italic")];
                    let mut rect = block.rect;
                    rect.height = ch;
                    items.push(text_item(
                        block.node,
                        rect,
                        left,
                        right,
                        caption,
                        Vec::new(),
                    ));
                }
                for (r, row) in table.rows.iter().enumerate() {
                    for (c, cell) in row.iter().enumerate() {
                        let base = if cell.header { "bold" } else { "" };
                        let groups = match source {
                            Some(source) => {
                                source::cell_groups(source, block_index, r, c, &cell.runs, marks)
                            }
                            None => vec![source::TextGroup {
                                runs: cell.runs.clone(),
                                owner: None,
                                rect: None,
                            }],
                        };
                        for group in groups {
                            let rect = group.rect.unwrap_or(cell.rect);
                            if rect.bottom() < 0.0 || rect.right() < 0.0 {
                                continue;
                            }
                            let mut spans = spans(&group.runs, base, page, marks);
                            // A table the page paints as a bar (a news
                            // site's orange header row): its cells' text on
                            // the bar's ground.
                            if let Some(rgb) = page
                                .grounds
                                .get(&block.node)
                                .filter(|_| adapt.on(Rule::PageColors))
                            {
                                for span in &mut spans {
                                    if span.picture.is_none() && !span.style.contains(" on ") {
                                        span.style = crate::adapt::on_ground(&span.style, *rgb);
                                    }
                                }
                            }
                            // A cell the page tints (a diff's added or
                            // removed line): its text on the tint.
                            else if let Some(ground) = cell.ground {
                                let ground = if adapt.on(Rule::PageColors) {
                                    Some(crate::adapt::tint(ground, crate::adapt::background()))
                                } else {
                                    crate::adapt::raw_color(
                                        &format!("rgb({},{},{})", ground[0], ground[1], ground[2]),
                                        crate::adapt::background(),
                                    )
                                    .and_then(|c| crate::adapt::rgb_of(&c))
                                    .map(|(r, g, b)| [r as u8, g as u8, b as u8])
                                };
                                if let Some([r0, g0, b0]) = ground {
                                    let fills = row_fills.entry((block.node, r)).or_default();
                                    let fill = (
                                        cell.rect.x,
                                        cell.rect.right(),
                                        format!("on rgb({r0},{g0},{b0})"),
                                    );
                                    if !fills.contains(&fill) {
                                        fills.push(fill);
                                    }
                                }
                                for span in spans.iter_mut().filter(|s| {
                                    s.picture.is_none()
                                        && !s.style.contains(" on ")
                                        && !s.style.starts_with("on ")
                                }) {
                                    if let Some([r, g, b]) = ground {
                                        span.style = format!("{} on rgb({r},{g},{b})", span.style)
                                            .trim()
                                            .to_string();
                                    }
                                }
                            }
                            if spans.iter().all(|s| s.text.trim().is_empty()) {
                                continue;
                            }
                            let mut item = text_item(
                                block.node,
                                rect,
                                rect.x,
                                rect.right(),
                                spans,
                                Vec::new(),
                            );
                            item.row = Some((block.node, r));
                            item.source = group.owner;
                            items.push(item);
                        }
                    }
                }
            }
            BlockKind::Log(index) => {
                let log = &page.logs[*index];
                let (x0, x1) = snap(log.rect.x, log.rect.right());
                let rows = ((log.rect.height / ch).round() as usize).clamp(1, MAX_MEDIA_ROWS);
                items.push(Item {
                    source: None,
                    anchor: None,
                    allocation: None,
                    top: log.rect.y,
                    bottom: log.rect.bottom(),
                    left: log.rect.x,
                    source_x: source_snap(log.rect.x, log.rect.right()),
                    x0,
                    x1,
                    wrap: None,
                    code: None,
                    // Reserve height now; source reflow determines the usable width.
                    lines: vec![Line::default(); rows],
                    node: log.node,
                    log: Some(log.node),
                    media: None,
                    one_line: false,
                    whole: false,
                    shrinks: false,
                    run: false,
                    row: None,
                    caption: None,
                    editor: None,
                    float: None,
                    line: None,
                });
            }
            BlockKind::Media(index)
                if adapt.on(Rule::DecorativeImages) && crate::adapt::decoration(page, *index) => {}
            BlockKind::Media(index) if crate::indicator::instead(page, *index, adapt) => {}
            // Nothing to show and no name: no cell of it.
            BlockKind::Media(index)
                if crate::adapt::nothing_to_show(&page.media[*index])
                    && page.media[*index].alt.trim().is_empty() => {}
            BlockKind::Indicator(index) => {
                // A piece of its own, placed as Chrome placed the box: one
                // row (a bar, steps, stars) grows like a control's face;
                // a dial keeps its lines.
                let indicator = &page.indicators[*index];
                if indicator.media.is_some() && !adapt.on(Rule::Indicators) {
                    continue;
                }
                let (i0, i1) = snap(indicator.rect.x, indicator.rect.right());
                let rows = ((indicator.rect.height / ch).round() as usize).max(1);
                let mut lines = crate::indicator::lines(indicator, i1 - i0, rows, (cw, ch));
                if lines.len() == 1 {
                    one_row.push(items.len());
                    indicator_items.push(items.len());
                    let mut rect = indicator.rect;
                    rect.x = labelled_start(page, indicator, cw);
                    rect.width = indicator.rect.right() - rect.x;
                    let mut item = text_item(
                        indicator.node,
                        rect,
                        rect.x,
                        indicator.rect.right(),
                        lines.remove(0).spans,
                        Vec::new(),
                    );
                    item.one_line = true;
                    items.push(item);
                } else {
                    let full = lines.len();
                    items.push(Item {
                        source: None,
                        anchor: None,
                        allocation: None,
                        top: indicator.rect.y,
                        bottom: indicator.rect.y + full as f64 * ch,
                        left: indicator.rect.x,
                        source_x: source_snap(indicator.rect.x, indicator.rect.right()),
                        x0: i0,
                        x1: (i0 + lines.first().map_or(1, Line::width))
                            .min(columns)
                            .max(i0 + 1),
                        wrap: None,
                        code: None,
                        lines,
                        node: indicator.node,
                        log: None,
                        media: None,
                        one_line: false,
                        whole: false,
                        shrinks: false,
                        run: false,
                        row: None,
                        caption: None,
                        editor: None,
                        float: None,
                        line: None,
                    });
                    if (full as f64) < (indicator.rect.height / ch).round() {
                        shrunk.push((items.len() - 1, indicator.rect.height, i0, i1));
                    }
                }
            }
            BlockKind::Media(index)
                if adapt.on(Rule::BadgeText)
                    && !crate::adapt::nothing_to_show(&page.media[*index])
                    && !(adapt.on(Rule::TextOverPictures)
                        && crate::adapt::picture_of_text(&page.media[*index], ch))
                    && crate::adapt::icon_of_name(&page.media[*index], marks.graphics) =>
            {
                // An icon's name, where the icon was, on one row: as wide
                // as the name (a word or two), so what is beside it on
                // its row moves along a little.
                let media = &page.media[*index];
                let mut name = media.alt.trim().to_string();
                // The link (or other control) the icon is in: the name is
                // its face now, so a click on it, and its hint, are the
                // link's, as the icon's cells were.
                let link = source.and_then(|s| s.relations.media_controls.get(*index).copied()?);
                let named = |name: String| Span {
                    text: name,
                    style: String::new(),
                    control: link,
                    picture: None,
                };
                // In the page's flow nothing moves along for it (a rail
                // of icons down the page's side, the page's columns
                // beside it): there it keeps to the cells free up to the
                // next box on its rows, cut with `…`. A bar's row moves
                // what follows along.
                if part == Part::Flow {
                    let next = page
                        .blocks
                        .iter()
                        .filter(|b| !b.stack.covered && in_part(b).is_some())
                        .filter(|b| {
                            b.node != block.node
                                && b.rect.x >= media.rect.right() - 1.0
                                && b.rect.y < media.rect.bottom()
                                && b.rect.bottom() > media.rect.y
                        })
                        .map(|b| b.rect.x)
                        .fold(f64::INFINITY, f64::min);
                    let icon = ((media.rect.width / cw).round() as usize).max(3);
                    if next.is_finite() {
                        let free = (((next - media.rect.x) / cw).floor() as usize)
                            .saturating_sub(1)
                            .max(icon);
                        if cell_len(&name) > free {
                            name = crate::clean::truncate(&name, free);
                        }
                    }
                }
                // In a bar the name is a one-row text as wide as it is,
                // and what follows on the bar's row moves along.
                if part != Part::Flow {
                    let mut rect = media.rect;
                    rect.height = ch;
                    rect.width = rect.width.max(cell_len(&name) as f64 * cw);
                    let mut item = text_item(
                        media.node,
                        rect,
                        rect.x,
                        rect.right(),
                        vec![named(name)],
                        Vec::new(),
                    );
                    item.one_line = true;
                    items.push(item);
                } else {
                    // In the flow it keeps the icon's own box, rows and
                    // columns, so the page around it is laid out as with the
                    // icon drawn; the name runs on over the free cells at its
                    // right.
                    icon_names.insert(media.node);
                    let (m0, m1) = snap(media.rect.x, media.rect.right());
                    let rows = ((media.rect.height / ch).round() as usize).clamp(1, 2);
                    let mut lines = vec![Line::default(); rows];
                    lines[0].spans.push(named(name));
                    items.push(Item {
                        source: None,
                        anchor: None,
                        allocation: None,
                        top: media.rect.y,
                        bottom: media.rect.y + rows as f64 * ch,
                        left: media.rect.x,
                        source_x: source_snap(media.rect.x, media.rect.right()),
                        x0: m0,
                        x1: m1,
                        wrap: None,
                        code: None,
                        lines,
                        node: media.node,
                        log: None,
                        media: None,
                        one_line: true,
                        whole: false,
                        shrinks: false,
                        run: false,
                        row: None,
                        caption: None,
                        editor: None,
                        float: None,
                        line: None,
                    });
                }
            }
            BlockKind::Media(index)
                if crate::adapt::nothing_to_show(&page.media[*index])
                    || (adapt.on(Rule::TextOverPictures)
                        && crate::adapt::picture_of_text(&page.media[*index], ch)) =>
            {
                // Its words, where it was, one row tall.
                let media = &page.media[*index];
                let mut rect = media.rect;
                rect.height = ch;
                // A picture of words is those words, wrapped like them, and
                // so is a small one's name (a logo's, an icon's): it is the
                // picture. A large picture that never came is described as
                // its box would have been: one row, dim, cut with `…` to the
                // box's columns, not a paragraph of prose.
                let gone = crate::adapt::nothing_to_show(media)
                    && (media.rect.height / ch).round() as usize >= NAMED_PICTURE_ROWS;
                let (n0, n1) = snap(media.rect.x, media.rect.right());
                let text = if gone {
                    crate::clean::truncate(media.alt.trim(), (n1 - n0).max(1))
                } else {
                    media.alt.clone()
                };
                let mut item = text_item(
                    media.node,
                    rect,
                    media.rect.x,
                    media.rect.right(),
                    vec![Span::new(
                        text,
                        if gone {
                            "italic dim"
                        } else if crate::adapt::nothing_to_show(media) {
                            "italic"
                        } else {
                            "bold"
                        },
                    )],
                    Vec::new(),
                );
                item.one_line = gone;
                items.push(item);
                let (t0, t1) = snap(media.rect.x, media.rect.right());
                shrunk.push((items.len() - 1, media.rect.height, t0, t1));
            }
            BlockKind::Media(index) => {
                let media = &page.media[*index];
                let (m0, m1) = snap(media.rect.x, media.rect.right());
                let full = ((media.rect.height / ch).round() as usize).clamp(1, MAX_MEDIA_ROWS);
                let (rows, w) =
                    crate::adapt::picture_cells(media.rect, m1 - m0, ch, adapt, MAX_MEDIA_ROWS);
                let wide = m1;
                let m1 = m0 + w;
                // Captioned, the box keeps its whole width, so a capped
                // (narrowed) picture's caption wraps to the page's width
                // for it, not the picture's.
                let captioned = adapt.on(Rule::Captions)
                    && media.kind == MediaKind::Image
                    && !media.captioned
                    && !media.alt.is_empty()
                    && rows >= CAPTIONED_ROWS;
                let lines = picture_lines(media, rows, w, captioned, None);
                let x1 = if captioned { wide.max(m1) } else { m1 };
                let caption =
                    captioned.then(|| vec![Span::new(format!("Image: {}", media.alt), "italic")]);
                items.push(Item {
                    source: None,
                    anchor: None,
                    allocation: None,
                    top: media.rect.y,
                    bottom: media.rect.y + rows as f64 * ch,
                    left: media.rect.x,
                    source_x: source_snap(media.rect.x, media.rect.right()),
                    x0: m0,
                    x1,
                    wrap: None,
                    code: None,
                    lines,
                    node: media.node,
                    log: None,
                    media: Some((*index, rows, w)),
                    one_line: false,
                    whole: false,
                    shrinks: false,
                    run: false,
                    row: None,
                    caption,
                    editor: None,
                    float: None,
                    line: None,
                });
                if rows < full {
                    let (o0, o1) = snap(media.rect.x, media.rect.right());
                    shrunk.push((items.len() - 1, media.rect.height, o0, o1));
                }
            }
            BlockKind::Control(index) if multi_line(&page.controls[*index], ch) => {
                // A text box of several lines (a textarea, a code editor)
                // shows them, one a row, as Chrome draws them; not a face
                // cut to one row.
                let control = &page.controls[*index];
                let (c0, c1) = snap(control.rect.x, control.rect.right());
                let mut first = Vec::new();
                if let Some(label) = marks.hints.get(index) {
                    first.push(Span {
                        text: format!("[{label}]"),
                        style: HINT_STYLE.into(),
                        control: Some(*index),
                        picture: None,
                    });
                }
                let lines = editor_lines(control, *index, &first, c1 - c0, &[]);
                items.push(Item {
                    source: None,
                    anchor: None,
                    allocation: None,
                    // Its first line is under its border and padding (a
                    // few pixels, a quarter row taken): on the row of what
                    // Chrome put beside it (the editor's line numbers).
                    top: control.rect.y + ch / 4.0,
                    bottom: control.rect.bottom(),
                    left: control.rect.x,
                    source_x: source_snap(control.rect.x, control.rect.right()),
                    x0: c0,
                    // As wide as its longest line: a button over its top
                    // right (an editor's Reset) is beside its lines.
                    x1: (c0 + lines.iter().map(Line::width).max().unwrap_or(1)).clamp(c0 + 1, c1),
                    wrap: None,
                    code: None,
                    lines,
                    node: control.node,
                    log: None,
                    media: None,
                    one_line: false,
                    whole: false,
                    shrinks: false,
                    run: false,
                    row: None,
                    caption: None,
                    editor: Some((*index, first, Vec::new())),
                    float: None,
                    line: None,
                });
            }
            BlockKind::Control(index) => {
                let control = &page.controls[*index];
                let mut first = Vec::new();
                if let Some(label) = marks.hints.get(index) {
                    first.push(Span {
                        text: format!("[{label}]"),
                        style: HINT_STYLE.into(),
                        control: Some(*index),
                        picture: None,
                    });
                }
                // Its face: on the ground the page paints it (a red
                // Subscribe), else reversed.
                // A disabled one keeps a face, dimmed, as the theme's
                // disabled button does: it is still there, and says so.
                let ground = page
                    .grounds
                    .get(&control.node)
                    .filter(|_| adapt.on(Rule::PageColors))
                    .map(|rgb| {
                        let weight = if control.disabled { "dim" } else { "bold" };
                        crate::adapt::on_ground(weight, *rgb)
                    });
                let style = match &ground {
                    Some(style) => style.as_str(),
                    None if control.disabled => "dim reverse",
                    None => "reverse",
                };
                // Adaptive action names wrap; compact faces retain their density.
                // Source-positioned bars/foreground retain compact spatial faces.
                let action_adapt = if part == Part::Flow {
                    adapt
                } else {
                    adapt.with(Rule::WrapActionLabels, false)
                };
                let wrap_action = action_adapt.on(Rule::WrapActionLabels)
                    && matches!(
                        control.role,
                        Role::Button | Role::Tab | Role::MenuItem | Role::Link
                    );
                let (c0, c1) = snap(control.rect.x, control.rect.right());
                let room = (c1 - c0).max(3);
                let mut text = face_in(control, action_adapt, c1 - c0);
                if cell_len(&text) > room {
                    text = compact_face(&text);
                }
                let face_text = text.clone();
                let span = Span {
                    text,
                    style: style.into(),
                    control: Some(*index),
                    picture: None,
                };
                // Wrapping or not, a control keeps its place in its row:
                // one whose face needs more cells pushes those after it
                // right (source order), and a run past the edge shortens
                // its faces with `…`.
                one_row.push(items.len());
                let mut item = text_item(
                    control.node,
                    control.rect,
                    control.rect.x,
                    control.rect.right(),
                    vec![span],
                    first,
                );
                item.one_line = !wrap_action;
                // A bracketed face of at most half a row is never split
                // (`[Action` over `menu]`); a longer one is text that
                // wraps, whole (wrap-action-labels).
                let hint: usize = item
                    .wrap
                    .iter()
                    .flat_map(|(_, first)| first)
                    .map(|s| cell_len(&s.text))
                    .sum();
                item.whole = wrap_action
                    && matches!(control.role, Role::Button | Role::Tab | Role::MenuItem)
                    && hint + cell_len(&face_text) <= columns / 2;
                item.shrinks = item.whole && 2 * (c1 - c0) >= cell_len(&face_text);
                // A button's box taller than its face (a 40 px round menu
                // button beside a title's line): see `tall_faces`.
                if part == Part::Flow
                    && control.rect.height > 1.5 * ch
                    && control.rect.height <= 3.0 * ch
                {
                    tall_faces.push(items.len());
                }
                items.push(item);
            }
            BlockKind::Code => {
                // Code keeps its lines: its box goes to the right edge of
                // the box that holds it (a code view's line is as wide as
                // its words in Chrome's font, narrower than in cells).
                let right =
                    if block.frame.y < block.rect.bottom() && block.rect.y < block.frame.bottom() {
                        right.max(block.frame.right())
                    } else {
                        right
                    };
                let (x0, x1) = snap(left, right);
                let code = code_spans(&block.runs, page, marks);
                let lines = code_rows(&code, x1 - x0, &[], &[]);
                items.push(Item {
                    source: None,
                    anchor: None,
                    allocation: None,
                    top: block.rect.y,
                    bottom: block.rect.bottom(),
                    left,
                    source_x: source_snap(left, right),
                    x0,
                    x1,
                    wrap: None,
                    code: source.map(|_| code),
                    lines,
                    node: block.node,
                    log: None,
                    media: None,
                    one_line: false,
                    whole: false,
                    shrinks: false,
                    run: false,
                    row: None,
                    caption: None,
                    editor: None,
                    float: None,
                    line: None,
                });
            }
            kind => {
                let made = items.len();
                let base = match kind {
                    BlockKind::Heading(1) => "bold underline",
                    BlockKind::Heading(_) => "bold",
                    _ if block.quote > 0 => "italic",
                    _ => "",
                };
                let mut first = Vec::new();
                if let BlockKind::ListItem { marker, .. } = kind
                    && !marker.is_empty()
                {
                    first.push(Span::new(format!("{marker} "), "bright_black"));
                }
                // Text in a bar the page paints stands on the bar's
                // ground, in ink that reads on it.
                let ground = page
                    .grounds
                    .get(&block.node)
                    .filter(|_| adapt.on(Rule::PageColors))
                    .copied();
                let grounded = |mut content: Vec<Span>| {
                    if let Some(rgb) = ground {
                        for span in &mut content {
                            if span.picture.is_none() && !span.style.contains(" on ") {
                                span.style = crate::adapt::on_ground(&span.style, rgb);
                            }
                        }
                    }
                    content
                };
                if let Some(source) = source {
                    for group in source::text_groups(source, block_index, marks) {
                        let (rect, l, r) = match group.rect {
                            Some(rect) => (rect, rect.x, rect.right()),
                            None => (block.rect, left, right),
                        };
                        if rect.bottom() < 0.0 || rect.right() < 0.0 {
                            continue;
                        }
                        let content = grounded(spans(&group.runs, base, page, marks));
                        if content.iter().all(|s| s.text.is_empty()) {
                            continue;
                        }
                        let mut item = text_item(block.node, rect, l, r, content, first.clone());
                        item.source = group.owner;
                        item.anchor = Some(rect.y);
                        items.push(item);
                    }
                } else {
                    items.push(text_item(
                        block.node,
                        block.rect,
                        left,
                        right,
                        grounded(spans(&block.runs, base, page, marks)),
                        first,
                    ));
                }
                for item in &mut items[made..] {
                    let Some((spans, first)) = &item.wrap else {
                        continue;
                    };
                    let need: usize = first.iter().chain(spans).map(|s| cell_len(&s.text)).sum();
                    item.run =
                        item.bottom - item.top <= 1.5 * ch && need <= (columns / 4).min(RUN_CELLS);
                }
                if matches!(kind, BlockKind::Paragraph | BlockKind::Heading(_)) {
                    let heading = matches!(kind, BlockKind::Heading(_));
                    texts.extend((made..items.len()).map(|n| (n, heading, block.stack.layer)));
                }
            }
        }
        for item in &mut items[first_item..] {
            if let Some(source) = source {
                item.source = item.source.or_else(|| source.owner(block_index));
                item.anchor.get_or_insert(item.top);
                if let Some((media, _, _)) = item.media
                    && page.media[media].kind == MediaKind::Image
                    && let Some(control) = source.relations.media_controls[media]
                {
                    for span in item.lines.iter_mut().flat_map(|l| &mut l.spans) {
                        span.control = Some(control);
                    }
                }
            }
            item.top += dy;
            item.bottom += dy;
        }
        if part != Part::Flow
            && let Some(layer) = block.stack.layer.filter(|&l| {
                page.layers
                    .get(l)
                    .is_some_and(|l| matches!(l.place, Place::Pinned | Place::Docked))
            })
        {
            bar_items.extend((first_item..items.len()).map(|n| (n, layer, dy)));
        }
        // A short text (one line, at most a third of the picture's width)
        // over a picture is drawn in its cells, not under it.
        if let Some(m) = over
            && items.len() == first_item + 1
            && block.rect.height <= 1.5 * ch
            && block.rect.width <= page.media[m].rect.width / 3.0
            && items[first_item].wrap.is_some()
        {
            let item = items.pop().expect("one item");
            one_row.retain(|&n| n != first_item);
            texts.retain(|&(n, _, _)| n != first_item);
            overlaid.push((m, item));
        }
    }
    gutter_rows(&mut items, page, ch);
    code_gutters(&mut items, ch);
    if adapt.on(Rule::FoldLabels) {
        fold_labels(&mut items, &texts, (cw, ch));
    }
    if !adapt.is_none() {
        close_tall_lines(&mut items, &texts, (cw, ch));
    }
    let mut stacked_grids = Vec::new();
    // The boxes of each float: what Chrome laid out inside it.
    if part == Part::Flow && adapt.on(Rule::Floats) {
        for item in &mut items {
            item.float = page.floats.iter().position(|f| {
                item.left >= f.rect.x - 1.0
                    && item.left < f.rect.right()
                    && item.top >= f.rect.y - 1.0
                    && item.top < f.rect.bottom()
            });
        }
    }
    // A grid snaps first, on Chrome's own places.
    if let Some(source) = source {
        if part == Part::Flow {
            stacked_grids = source::allocate(source, &mut items, columns, (cw, ch), marks);
            for item in &mut items {
                let Some((index, _, _)) = item.media.filter(|_| item.allocation.is_some()) else {
                    continue;
                };
                let media = &page.media[index];
                let original = (media.rect.width / cw).round().max(1.0) as usize;
                let width = original.min(item.x1 - item.x0).max(1);
                let mut rect = media.rect;
                rect.height *= width as f64 / original as f64;
                let (rows, width) =
                    crate::adapt::picture_cells(rect, width, ch, adapt, MAX_MEDIA_ROWS);
                item.media = Some((index, rows, width));
                item.lines = picture_lines(
                    media,
                    rows,
                    width,
                    item.caption.is_some(),
                    source.relations.media_controls[index]
                        .filter(|_| media.kind == MediaKind::Image),
                );
                item.bottom = item.top + rows as f64 * ch;
            }
        }
    } else if adapt.on(Rule::SnapGrids) {
        for grid in &page.grids {
            // Named source panes need room for controls and log labels; their
            // state remains independently keyed by the original browser nodes.
            let inside = |outer: &crate::engine::Rect, inner: &crate::engine::Rect| {
                inner.x >= outer.x
                    && inner.y >= outer.y
                    && inner.right() <= outer.right() + 0.5
                    && inner.bottom() <= outer.bottom() + 0.5
            };
            let paired = grid.items.len() == 2
                && grid.items.iter().any(|r| {
                    page.media
                        .iter()
                        .any(|m| m.kind == MediaKind::Video && inside(r, &m.rect))
                })
                && grid
                    .items
                    .iter()
                    .any(|r| page.logs.iter().any(|l| inside(r, &l.rect)));
            let (minimum, fits) = if paired {
                (32, 32)
            } else {
                (
                    crate::adapt::MIN_GRID_CELLS,
                    crate::adapt::FITTED_GRID_CELLS,
                )
            };
            snap_grid(
                grid,
                &mut items,
                columns,
                (cw, ch),
                &snap,
                (minimum, fits),
                |item| {
                    (
                        &mut item.top,
                        &mut item.bottom,
                        &mut item.x0,
                        &mut item.x1,
                        item.left,
                        item.source_x,
                    )
                },
            );
        }
    }
    // The items of one row of a grid start level: the first box of each
    // (a card's picture, or its headline) is placed under the lowest of
    // what is above the row's columns, as a table row's cells are. Packed
    // upwards column by column, a row of cards under columns of unequal
    // length would start each card on a row of its own. Not a grid whose
    // items were given new places (they flow), and not inside a float.
    let mut lines_of: Vec<Vec<(usize, usize)>> = Vec::new();
    if part == Part::Flow && adapt.on(Rule::CollapseGaps) {
        for grid in &page.grids {
            let mut rows: Vec<Vec<usize>> = Vec::new();
            for (n, rect) in grid.items.iter().enumerate() {
                match rows.last_mut() {
                    Some(row) if (grid.items[row[0]].y - rect.y).abs() < ch / 2.0 => row.push(n),
                    _ => rows.push(vec![n]),
                }
            }
            for row in rows.into_iter().filter(|row| row.len() > 1) {
                let ranges: Vec<(usize, usize)> = row
                    .iter()
                    .map(|&n| snap(grid.items[n].x, grid.items[n].right()))
                    .collect();
                let mut members = Vec::new();
                for (i, item) in items.iter().enumerate() {
                    if item.float.is_some()
                        || item.row.is_some()
                        || item.allocation.is_some()
                        || item.line.is_some()
                    {
                        continue;
                    }
                    let first = row.iter().any(|&n| {
                        let r = &grid.items[n];
                        item.top >= r.y - 1.0
                            && item.top < r.y + ch
                            && item.left >= r.x - 1.0
                            && item.left < r.right()
                    });
                    if first {
                        members.push(i);
                    }
                }
                if members.len() > 1 {
                    lines_of.push(ranges);
                    for i in members {
                        items[i].line = Some(lines_of.len() - 1);
                    }
                }
            }
        }
    }
    let stacking = source
        .filter(|_| part == Part::Flow && adapt.on(Rule::CollapseGaps))
        .map(source::Stacking::new);
    // What shrank moves what is under it up by the rows it saved; top to
    // bottom, so the moves add up.
    shrunk.sort_by(|a, b| items[a.0].top.total_cmp(&items[b.0].top));
    for (at, before, x0, x1) in shrunk {
        let top = items[at].top;
        let rows = |px: f64| (px / ch).round();
        let saved = (rows(before) - rows(items[at].bottom - top)).max(0.0) * ch;
        if saved <= 0.0 {
            continue;
        }
        let from = top + before - 0.5;
        // Every box under it moves up, across the page: the rows under a
        // picture are the page's rows, and a card whose text is in the
        // picture's columns and whose thumbnail is not must stay one card
        // (a news front's lead picture over a row of cards). A box in
        // another column that the move would bring over what is above it
        // there keeps its place after it when the rows are filled.
        // By rows, as they are drawn: boxes Chrome put a pixel apart
        // around its bottom edge are on one row, and move together.
        // And never past what comes before it in its own columns: a box
        // that stays (it is beside the picture, above its old bottom) is
        // read before a box that moves, as on the page. The box that
        // moves stops under it, by whole rows, and what follows that box
        // stops under it in turn.
        let _ = (x0, x1);
        let under = rows(from + 0.5);
        let mut floor = vec![f64::NEG_INFINITY; columns + 1];
        for (n, item) in items.iter().enumerate() {
            if n != at && rows(item.top) < under && item.bottom > under * ch - saved {
                for slot in &mut floor[item.x0.min(columns)..item.x1.min(columns)] {
                    *slot = slot.max(item.bottom);
                }
            }
        }
        let mut moving: Vec<usize> = (0..items.len())
            .filter(|&n| n != at && rows(items[n].top) >= under)
            .collect();
        moving.sort_by(|&a, &b| items[a].top.total_cmp(&items[b].top));
        // Nor past the lowest box of a block Chrome stacked above its own
        // (an answer's vote column, beside the last answer's comments, is
        // under them): the boxes that stay count first, then each that
        // moves, where it moved to.
        let mut blocks = stacking.as_ref().zip(source).map(|(stacking, source)| {
            let mut ends = HashMap::new();
            for (n, item) in items.iter().enumerate() {
                if n != at && rows(item.top) < under {
                    let anchor = item.anchor.unwrap_or(item.top);
                    stacking.extend(source, item.source, anchor, item.bottom, &mut ends);
                }
            }
            (stacking, source, ends)
        });
        for n in moving {
            let block = blocks
                .as_ref()
                .map_or(f64::NEG_INFINITY, |(stacking, source, ends)| {
                    stacking.lowest_above(source, items[n].source, ends)
                });
            let item = &mut items[n];
            let (c0, c1) = (item.x0.min(columns), item.x1.min(columns));
            let above = floor[c0..c1].iter().copied().fold(block, f64::max);
            let room = ((item.top - above) / ch).floor().max(0.0) * ch;
            let by = saved.min(room);
            item.top -= by;
            item.bottom -= by;
            if by < saved {
                for slot in &mut floor[c0..c1] {
                    *slot = slot.max(item.bottom);
                }
            }
            if let Some((stacking, source, ends)) = &mut blocks {
                let item = &items[n];
                let anchor = item.anchor.unwrap_or(item.top);
                stacking.extend(source, item.source, anchor, item.bottom, ends);
            }
        }
    }
    // What is beside a collapsed sidebar moves into its columns.
    for (top, bottom, f0, f1) in freed {
        let width = f1 - f0;
        for item in items.iter_mut() {
            if item.x0 >= f1 && item.top < bottom - 0.5 && item.bottom > top + 0.5 {
                item.x0 -= width;
                item.x1 -= width;
            }
        }
    }
    // A bar's one-line items (a menu button, a logo's text or picture, a
    // search box, sign-in), each centred in the bar's height and as tall as it is,
    // round to different rows by their tops. Those that cross the bar's
    // middle go on the row of the highest of them, so the bar keeps to
    // one row as Chrome draws it.
    let mut bars: Vec<usize> = bar_items.iter().map(|&(_, l, _)| l).collect();
    bars.sort_unstable();
    bars.dedup();
    for layer in bars {
        let bar = &page.layers[layer];
        if bar.rect.height > MAX_BAR_ROWS as f64 * ch {
            continue;
        }
        let band: Vec<usize> = bar_items
            .iter()
            .filter(|&&(n, l, dy)| {
                let item = &items[n];
                let middle = bar.rect.y + bar.rect.height / 2.0 + dy;
                // (A picture one row tall, an icon or a logo, is one of
                // them: on a row of its own under the bar's text, it
                // stood apart from the bar.)
                l == layer
                    && item.media.is_none_or(|(_, rows, _)| rows == 1)
                    && item.log.is_none()
                    && (item.one_line
                        || item.media.is_some()
                        || item.wrap.is_some() && item.bottom - item.top <= 1.5 * ch)
                    && item.top <= middle
                    && middle <= item.bottom
            })
            .map(|&(n, _, _)| n)
            .collect();
        let Some(row) = band
            .iter()
            .map(|&n| (items[n].top / ch).round())
            .reduce(f64::min)
        else {
            continue;
        };
        let one = adapt.on(Rule::OneRowBars) && bar.rect.height <= 3.0 * ch;
        for n in band {
            let item = &mut items[n];
            let height = item.bottom - item.top;
            item.top = row * ch;
            item.bottom = item.top + height;
            // Its text on the bar's one row, pushing what follows right,
            // cut at the edge rather than wrapped onto rows of its own.
            if one && item.wrap.is_some() && !item.one_line {
                item.one_line = true;
                item.bottom = item.top + ch;
                one_row.push(n);
            }
        }
    }
    // Short boxes Chrome centred on one line beside a taller one (a
    // card's badges at the right of its title, a flex row's items
    // centred) share its middle, but their tops round to different rows:
    // the badges went a row under the title, where packing could lift
    // them over the rows above. One whose middle is the middle of a taller
    // line's box to its left takes that box's row.
    let one_line = |it: &Item| {
        it.wrap.is_some()
            && it.row.is_none()
            && it.media.is_none()
            && it.log.is_none()
            && it.bottom - it.top <= 1.5 * ch
    };
    for n in 0..items.len() {
        if !one_line(&items[n]) {
            continue;
        }
        let (top, height) = (items[n].top, items[n].bottom - items[n].top);
        let middle = top + height / 2.0;
        let level = items
            .iter()
            .enumerate()
            .filter(|&(m, it)| {
                m != n
                    && one_line(it)
                    && it.x1 <= items[n].x0
                    && it.float == items[n].float
                    && it.bottom - it.top > height
                    && ((it.top + it.bottom) / 2.0 - middle).abs() <= ch / 4.0
                    && (it.top / ch).round() != (top / ch).round()
            })
            .max_by(|(_, a), (_, b)| a.x1.cmp(&b.x1))
            .map(|(_, it)| it.top);
        if let Some(level) = level {
            items[n].top = level;
            items[n].bottom = level + height;
        }
    }
    // A face in a box taller than a row (a 40 px round menu button whose
    // box starts above the title beside it) is level with the line of
    // text Chrome put within its box's height, the one nearest its
    // middle: on that text's row, not on the row its box's top rounds to
    // (a row above the title, where packing lifted it into the card
    // above).
    for &n in &tall_faces {
        let (top, height) = (items[n].top, items[n].bottom - items[n].top);
        let middle = top + height / 2.0;
        let level = items
            .iter()
            .enumerate()
            .filter(|&(m, it)| {
                m != n
                    && it.wrap.is_some()
                    && it.row.is_none()
                    && !tall_faces.contains(&m)
                    && it.top > top - ch / 2.0
                    && it.top <= top + height - ch
            })
            .map(|(_, it)| it.top)
            .min_by(|a, b| {
                (a + ch / 2.0 - middle)
                    .abs()
                    .total_cmp(&(b + ch / 2.0 - middle).abs())
            });
        if let Some(level) = level {
            items[n].top = level;
            items[n].bottom = level + ch;
        }
    }
    // A small picture (an avatar, an icon: three rows or fewer, and no
    // wider than three rows are tall) sits on
    // the row of the line of text Chrome centred beside it, the one
    // nearest its middle: that row is one of its rows. Their tops can
    // round to two rows (a 24 px avatar at 168 px, its name's line at
    // 174 px), the picture alone on the row above its name. The lower of
    // the two comes up: the text to a one-row picture's row, or the
    // picture to the text's row. (A taller picture's rows are those of
    // the lines beside it, which can wrap to more rows than Chrome's: a
    // line under it stays under it.)
    for n in 0..items.len() {
        let Some((index, rows, _)) = items[n].media else {
            continue;
        };
        // (Not a card's wide, short picture: small both ways.)
        let rect = page.media[index].rect;
        let small = SMALL_PICTURE_ROWS as f64 * ch;
        if rows > SMALL_PICTURE_ROWS
            || rect.width > small
            || rect.height > small
            || items[n].row.is_some()
        {
            continue;
        }
        // (Its box where it is now: what shrank above it moved it up.)
        let (top, bottom) = (items[n].top, items[n].top + rect.height);
        let middle = (top + bottom) / 2.0;
        let (x0, x1, float) = (items[n].x0, items[n].x1, items[n].float);
        let level = items
            .iter()
            .enumerate()
            .filter(|(_, it)| {
                let line = (it.bottom - it.top).min(ch);
                it.wrap.is_some()
                    && it.media.is_none()
                    && it.row.is_none()
                    && it.float == float
                    && (it.x0 >= x1 && it.x0 <= x1 + LINE_GAP_CELLS
                        || it.x1 <= x0 && x0 <= it.x1 + LINE_GAP_CELLS)
                    && (top..=bottom).contains(&(it.top + line / 2.0))
            })
            .min_by(|(_, a), (_, b)| (a.top - middle).abs().total_cmp(&(b.top - middle).abs()))
            .map(|(m, _)| m);
        let Some(m) = level else {
            continue;
        };
        let (text, first) = ((items[m].top / ch).round(), (top / ch).round());
        let last = first + rows as f64 - 1.0;
        let (moved, to) = if text < first {
            (n, text * ch)
        } else if text == last && rows == 2 && first < last {
            // A two-row picture with the line Chrome centred beside it
            // rounded to its second row: the picture starts on the
            // line's row, as one whose line rounded to its first does.
            // (Its first row alone, above the line, read as a picture
            // over nothing: a chapter's thumbnail a row under its text
            // once the rows were packed.)
            (n, text * ch)
        } else if text > last && rows == 1 {
            (m, last * ch)
        } else {
            continue;
        };
        // A text that comes up takes the small pictures on its row beside
        // it (a badge after a name) with it.
        let mut going = vec![moved];
        if moved == m {
            let (t0, t1) = (items[m].x0, items[m].x1);
            going.extend((0..items.len()).filter(|&k| {
                let it = &items[k];
                k != n
                    && it.media.is_some_and(|(_, rows, _)| rows == 1)
                    && (it.top / ch).round() == text
                    && (it.x0 >= t1 && it.x0 <= t1 + LINE_GAP_CELLS
                        || it.x1 <= t0 && t0 <= it.x1 + LINE_GAP_CELLS)
            }));
        }
        for k in going {
            let height = items[k].bottom - items[k].top;
            items[k].top = to;
            items[k].bottom = to + height;
        }
    }
    // A control whose face needs more cells than its box pushes the
    // controls after it on its row to the right.
    let mut rows_of: HashMap<i64, Vec<usize>> = HashMap::new();
    for &n in &one_row {
        rows_of
            .entry((items[n].top / ch).round() as i64)
            .or_default()
            .push(n);
    }
    let need_of = |item: &Item| {
        item.wrap.as_ref().map_or(0, |(spans, first)| {
            first
                .iter()
                .chain(spans.iter())
                .map(|s| cell_len(&s.text))
                .sum::<usize>()
        })
    };
    for (_, mut row) in rows_of {
        row.sort_by_key(|&n| items[n].x0);
        let mut push = 0;
        // Where each goes, past the screen's edge if it must.
        let mut at: Vec<(usize, usize)> = Vec::with_capacity(row.len());
        for &n in &row {
            let item = &items[n];
            let (x0, x1) = (item.x0 + push, item.x1 + push);
            let grown = x1.max(x0 + need_of(item));
            push += grown - x1;
            at.push((x0, grown));
        }
        // Past the right edge, the end of the run moves left first, into
        // the free cells between its boxes (a cell kept between boxes that
        // had one), as far as the edge needs and no further: the boxes at
        // the run's start (a bar's menu button and search field) keep
        // their places. Not when that runs into a box beside the run.
        if at.last().is_some_and(|&(_, x1)| x1 > columns) {
            let (top, bottom) = (items[row[0]].top, items[row[0]].bottom);
            let mut moved = at.clone();
            let mut limit = columns;
            for k in (0..moved.len()).rev() {
                let (x0, x1) = moved[k];
                if x1 <= limit {
                    break;
                }
                let Some(start) = x0.checked_sub(x1 - limit) else {
                    limit = usize::MAX;
                    break;
                };
                moved[k] = (start, limit);
                let gap = k > 0 && items[row[k]].x0 > items[row[k - 1]].x1;
                limit = match start.checked_sub(usize::from(gap)) {
                    Some(l) => l,
                    None if k == 0 => 0,
                    None => {
                        limit = usize::MAX;
                        break;
                    }
                };
            }
            let clear = limit != usize::MAX
                && moved.iter().zip(&at).all(|(&(m0, _), &(a0, _))| {
                    m0 == a0
                        || !items.iter().enumerate().any(|(o, it)| {
                            !row.contains(&o)
                                && it.top < bottom - 0.5
                                && top < it.bottom - 0.5
                                && it.x0 < a0
                                && m0 < it.x1
                        })
                });
            if clear {
                at = moved;
            }
        }
        // A run past the right edge (a top bar's icon buttons with long
        // names) moves left into cells nothing beside it claims, its gaps
        // a cell at most; still too wide, its faces shorten with `…`
        // rather than being cut by the screen.
        if at.last().is_some_and(|&(_, x1)| x1 > columns) {
            let (top, bottom, first) = (items[row[0]].top, items[row[0]].bottom, at[0].0);
            let floor = items
                .iter()
                .enumerate()
                .filter(|(m, it)| {
                    !row.contains(m)
                        && it.top < bottom - 0.5
                        && top < it.bottom - 0.5
                        && it.x1 <= first
                })
                .map(|(_, it)| it.x1 + 1)
                .max()
                .unwrap_or(0)
                .min(first);
            let gaps: Vec<usize> = (0..at.len())
                .map(|k| match k {
                    0 => 0,
                    _ => at[k].0.saturating_sub(at[k - 1].1).min(1),
                })
                .collect();
            let mut widths: Vec<usize> = at.iter().map(|(a, b)| b - a).collect();
            let total = |w: &[usize]| w.iter().sum::<usize>() + gaps.iter().sum::<usize>();
            let room = columns.saturating_sub(floor);
            // A run of whole faces too long for its row (icon buttons
            // named in words, a few cells each in Chrome) goes on over
            // the rows under it, from its first column, each face whole,
            // as a line's words do: shortened to fit one row, every one
            // would read alike (`[Follow us on…]` six times).
            if total(&widths) > room
                && row.len() > 1
                && row.iter().all(|&n| items[n].whole && !items[n].shrinks)
                && widths.iter().all(|&w| w <= columns)
            {
                let widest = widths.iter().copied().max().unwrap_or(0);
                let start = first.max(floor).min(columns - widest);
                let row_top = (top / ch).round() * ch;
                let (mut x, mut line) = (start, 0usize);
                for (k, &n) in row.iter().enumerate() {
                    if k > 0 {
                        x += 1;
                    }
                    if x + widths[k] > columns && x > start {
                        line += 1;
                        x = start;
                    }
                    let item = &mut items[n];
                    let height = item.bottom - item.top;
                    item.x0 = x;
                    item.x1 = x + widths[k];
                    item.top = row_top + line as f64 * ch;
                    item.bottom = item.top + height;
                    if line > 0 {
                        item.left = f64::NEG_INFINITY;
                    }
                    x = item.x1;
                }
                continue;
            }
            if total(&widths) > room {
                // The widest give way first, none under a few cells.
                let mut cap = widths.iter().copied().max().unwrap_or(0);
                while cap > MIN_FACE
                    && total(&widths.iter().map(|&w| w.min(cap)).collect::<Vec<_>>()) > room
                {
                    cap -= 1;
                }
                for w in &mut widths {
                    *w = (*w).min(cap);
                }
            }
            let mut x = columns.saturating_sub(total(&widths)).max(floor).min(first);
            let start = x;
            for (k, &n) in row.iter().enumerate() {
                x += gaps[k];
                let item = &mut items[n];
                item.x0 = x.min(columns - 1);
                item.x1 = (x + widths[k]).clamp(item.x0 + 1, columns);
                x = item.x1;
            }
            // A text box the run now overlaps from the left (a title
            // running to a menu button at the right edge) ends a cell
            // before it and wraps there, rather than pushing the run onto
            // a row of its own; never narrower than its longest word.
            for (m, item) in items.iter_mut().enumerate() {
                if row.contains(&m)
                    || item.one_line
                    || item.top >= bottom - 0.5
                    || top >= item.bottom - 0.5
                {
                    continue;
                }
                let Some((spans, first)) = &item.wrap else {
                    continue;
                };
                let end = start.saturating_sub(1);
                if item.x0 < start && start < item.x1 && end >= item.x0 + min_content(first, spans)
                {
                    item.x1 = end;
                }
            }
        } else {
            for (&n, &(x0, x1)) in row.iter().zip(&at) {
                items[n].x0 = x0;
                items[n].x1 = x1;
            }
        }
    }
    // Two boxes side by side that touch in cells, the left one's text
    // filling its box ("16" views and "13y ago"), get a cell between them,
    // or their words run together.
    let touching: Vec<usize> = (0..items.len())
        .filter(|&b| {
            let right = &items[b];
            right.wrap.is_some()
                && right.row.is_none()
                && right.x1 > right.x0 + 1
                && items.iter().any(|left| {
                    left.wrap.is_some()
                        && left.row.is_none()
                        && left.x1 == right.x0
                        && left.bottom - left.top <= 1.5 * ch
                        && (left.top / ch).round() == (right.top / ch).round()
                        && need_of(left) >= left.x1 - left.x0
                })
        })
        .collect();
    for b in touching {
        items[b].x0 += 1;
    }
    // A one-row indicator drawn wider than its box (a rating's stars and
    // number in a box Chrome sized for its picture) moves what follows it
    // on its row right, a cell past its end, so the two do not run
    // together ("4.512,408") or cut it ("4…"); in a grid's cell too.
    for &n in &indicator_items {
        let (top, bottom, x0) = (items[n].top, items[n].bottom, items[n].x0);
        let end = x0 + need_of(&items[n]);
        if end > columns {
            continue;
        }
        for (m, item) in items.iter_mut().enumerate() {
            if m == n
                || item.wrap.is_none()
                || item.x0 <= x0
                || item.x0 > end
                || item.bottom - item.top > 1.5 * ch
                || item.top >= bottom - 0.5
                || top >= item.bottom - 0.5
            {
                continue;
            }
            let shift = end + 1 - item.x0;
            if item.x1 + shift <= columns {
                item.x0 += shift;
                item.x1 += shift;
            } else {
                item.x0 = (end + 1).min(item.x1.saturating_sub(1));
            }
        }
        items[n].x1 = items[n].x1.max(end);
    }
    // A control's face wider than its box (an icon button named in words,
    // `[Toggle sidebar]` in four cells) runs over what follows it on its
    // row in Chrome (a breadcrumb trail): the one-line boxes after it on
    // that row move right, as a run, a cell past it, when the row has room
    // and nothing else is there; else they stay (and go under it).
    let on_a_line = |n: usize, item: &Item| {
        // A button's box is taller than its face's line.
        let tall = if one_row.contains(&n) { 2.0 } else { 1.5 };
        // (A picture one row tall moves along too: an icon after a
        // search button's face.)
        item.row.is_none()
            && item.media.is_none_or(|(_, rows, _)| rows == 1)
            && item.log.is_none()
            && item.bottom - item.top <= tall * ch
            && (item.one_line || item.wrap.is_some() || item.media.is_some())
    };
    let drawn_len = |item: &Item| {
        item.lines
            .iter()
            .map(|l| l.spans.iter().map(|s| cell_len(&s.text)).sum::<usize>())
            .max()
            .unwrap_or(0)
            .max(need_of(item))
            .max(item.x1 - item.x0)
    };
    // A short text Chrome fit on one line in a box narrower than its
    // cells (a time, `3 hrs ago`, in six cells before its section's
    // name) is such a face too: it would wrap a word onto a row of its
    // own (#880). It moves what follows it a cell past its end, so its
    // words do not run into the next.
    let short_text = |n: usize, item: &Item| {
        !one_row.contains(&n)
            && item.wrap.is_some()
            && on_a_line(n, item)
            && need_of(item) > item.x1 - item.x0
            // (Short: a line of more than half the screen that Chrome
            // clipped to its box is a paragraph, and wraps in its box.)
            && need_of(item) <= columns / 2
    };
    let mut faces: Vec<usize> = (0..items.len())
        .filter(|&n| (one_row.contains(&n) && on_a_line(n, &items[n])) || short_text(n, &items[n]))
        .collect();
    faces.sort_by_key(|&n| items[n].x0);
    for face in faces {
        let (x0, middle) = (items[face].x0, (items[face].top + items[face].bottom) / 2.0);
        let text = !one_row.contains(&face);
        let reach = x0 + drawn_len(&items[face]);
        // What Chrome put on the face's line after it, in order: after a
        // text's box, not under it (a moved box can come level with it).
        let after = if text { items[face].x1 } else { x0 };
        // A text's line holds only boxes Chrome put on it: one's height
        // lies within the other's, as boxes on one line do. A box beside
        // it in another column only overlaps it (page.html's two flex
        // sections, whose paragraphs start a few pixels apart): the text
        // wraps in its own box's columns there, as before.
        let on_its_line = |it: &Item| {
            let face = &items[face];
            let within = |a: &Item, b: &Item| a.top >= b.top - 1.0 && a.bottom <= b.bottom + 1.0;
            !text || within(it, face) || within(face, it)
        };
        let mut row: Vec<usize> = (0..items.len())
            .filter(|&m| {
                let it = &items[m];
                m != face
                    && on_a_line(m, it)
                    && it.x0 >= after
                    && ((it.top + it.bottom) / 2.0 - middle).abs() < ch / 2.0
                    && on_its_line(it)
            })
            .collect();
        // In Chrome's order along the line: a run moved before (icon
        // buttons whose faces pushed them left, over the trail) has its
        // place back.
        row.sort_by(|&a, &b| {
            items[a]
                .left
                .total_cmp(&items[b].left)
                .then(items[a].x0.cmp(&items[b].x0))
        });
        // A text needs a cell between it and the next; a face has its
        // brackets.
        // A text past the right edge with nothing after it moves left too,
        // rather than wrap (a top bar's links flush with its edge).
        let collides = !row
            .iter()
            .all(|&m| items[m].x0 >= reach + usize::from(text));
        if !collides && !(text && reach > columns) {
            continue;
        }
        // The boxes flow along the row as a line's words do: each a cell
        // past the one before, and onto the next row, from the face's
        // column, when the screen is too narrow for the rest (#880: MDN's
        // trail and its theme and language buttons at 80 columns).
        // Too long for the row from where the face is, the run moves left
        // first, packed a cell apart, into cells nothing on its row
        // claims (a header's links Chrome put flush with the right
        // edge); only with no such room does it go onto more rows.
        // A box after the face whose words are longer than half the
        // screen is text that wraps, not a face that needs its cells on
        // this row (a button whose label is a list Chrome clips to its
        // box): it counts for its box, and goes under the face if it must.
        // Counted in full, it moved the whole run to the left edge, out
        // of its column, where packing then lifted it over the rows above.
        let packed = reach
            + row
                .iter()
                .map(|&m| {
                    let (it, drawn) = (&items[m], drawn_len(&items[m]));
                    1 + if drawn > columns / 2 {
                        it.x1 - it.x0
                    } else {
                        drawn
                    }
                })
                .sum::<usize>();
        // Whether two boxes share a terminal row: boxes whose pixels
        // overlap can round to rows apart (a search icon's tall box beside
        // a line of links).
        let rows_at = |it: &Item| {
            let first = (it.top / ch).round() as i64;
            (first, ((it.bottom / ch).round() as i64).max(first + 1))
        };
        let share = |a: &Item, b: &Item| {
            let ((a0, a1), (b0, b1)) = (rows_at(a), rows_at(b));
            a0 < b1 && b0 < a1
        };
        let floor = items
            .iter()
            .enumerate()
            .filter(|&(o, it)| {
                o != face && !row.contains(&o) && share(it, &items[face]) && it.x1 <= x0
            })
            .map(|(_, it)| it.x1 + 1)
            .max()
            .unwrap_or(0);
        // Nor left of the box it is in: the left edge of what is right
        // above it, over its first column (a card's description over its
        // row of counts). A row grown past the edge goes onto more rows
        // under its card, not out into the columns of the sidebar beside
        // it. (A bar at the top of the page has nothing above it.)
        let floor = {
            let (top, face) = (items[face].top, &items[face]);
            items
                .iter()
                .enumerate()
                .filter(|&(o, it)| {
                    !row.contains(&o)
                        && it.bottom <= top + 0.5
                        && top - it.bottom < CONTAINER_ROWS * ch
                        && it.x0 <= x0
                        && x0 <= it.x0 + CONTAINER_INSET
                        && x0 < it.x1
                        && it.wrap.is_some()
                        && !std::ptr::eq(it, face)
                })
                .map(|(_, it)| it.x0)
                .min()
                .map_or(floor, |left| floor.max(left))
        };
        let shift = match packed.checked_sub(columns) {
            Some(over) if over > 0 && x0 >= floor + over => over,
            _ => 0,
        };
        // Still too long for its row, with no cells to move into: the
        // faces that show their labels on the page ([`Item::shrinks`])
        // give way, the widest first, none under [`MIN_WHOLE_FACE`]
        // cells, before any box goes onto a row of its own (a label, a
        // chapter's button and a `More` button: one row, the chapter cut
        // with `…`).
        let mut cut: HashMap<usize, usize> = HashMap::new();
        if shift == 0 && packed > columns {
            let mut lens: Vec<(usize, usize)> = row
                .iter()
                .filter(|&&m| items[m].shrinks)
                .map(|&m| (m, drawn_len(&items[m])))
                .collect();
            let mut over = packed - columns;
            while over > 0 {
                let Some(widest) = lens
                    .iter_mut()
                    .filter(|(_, len)| *len > MIN_WHOLE_FACE)
                    .max_by_key(|(_, len)| *len)
                else {
                    break;
                };
                widest.1 -= 1;
                over -= 1;
            }
            if over == 0 {
                cut = lens.into_iter().collect();
            }
        }
        // A run of controls alone has its faces shortened to fit already;
        // a line with text in it flows.
        let flows = text || row.iter().any(|m| !one_row.contains(m));
        let start = x0 - shift;
        let mut end = reach - shift;
        let mut line = 0usize;
        // (item, first column, end column, its line).
        let mut moved: Vec<(usize, usize, usize, usize)> = Vec::new();
        if shift > 0 {
            moved.push((face, start, items[face].x1 - shift, 0));
        }
        for &m in &row {
            let it = &items[m];
            let (mut a, mut width, mut drawn) = (it.x0, it.x1 - it.x0, drawn_len(it));
            // A paragraph the face runs into (a comment beside a vote
            // button whose name is wider than its box) keeps its columns
            // and goes under the face's row: flowed on from the face's
            // column, it left its own column for the one beside it.
            // (Only one on the face's line in Chrome: one a grid's new places
            // brought level with it, a comment under its answer beside the
            // vote column stacked over it, stays where it is.)
            if drawn > columns / 2 && !cut.contains_key(&m) {
                let anchor = |it: &Item| it.anchor.unwrap_or(it.top);
                let level = (anchor(it) - anchor(&items[face])).abs() < ch;
                if level && (shift > 0 || a <= end || line > 0) {
                    moved.push((m, a, a + width, line.max(1)));
                }
                continue;
            }
            if let Some(&len) = cut.get(&m) {
                (width, drawn) = (len, len);
            }
            let overflows = a > end + 1 && a + drawn > columns;
            if shift > 0
                || a <= end
                || line > 0
                || !moved.is_empty() && overflows
                || cut.contains_key(&m)
            {
                a = end + 1;
                if flows && a + drawn > columns && a > start + 1 {
                    line += 1;
                    a = start;
                }
                moved.push((m, a, a + width, line));
            }
            end = if line > 0 && a == start {
                a + drawn
            } else {
                end.max(a + drawn)
            };
        }
        let fits = moved.iter().all(|&(_, _, b, _)| b <= columns);
        // Only a box the move runs into on the face's row counts: one
        // over the box where it was already (a picture whose rows
        // Chrome's columns share) is where it was. On the rows after, what
        // is there goes under them.
        let clear = moved
            .iter()
            .filter(|&&(_, _, _, l)| l == 0)
            .all(|&(m, a, b, _)| {
                let mut placed = &items[m];
                let (was0, was1) = (placed.x0, placed.x1);
                if m != face {
                    placed = &items[face];
                }
                !items.iter().enumerate().any(|(o, it)| {
                    o != face
                        && !row.contains(&o)
                        && share(it, placed)
                        && it.x0 < b
                        && a < it.x1
                        && !(it.x0 < was1 && was0 < it.x1)
                })
            });
        if fits && clear {
            // On the face's row, as Chrome has them on its line; the rest
            // on the rows under it, first on theirs: they continue it.
            let row_top = (items[face].top / ch).round() * ch;
            // A text the run follows keeps the cells its words take: a
            // whole face after it does not grow back over them.
            if text && shift == 0 && !moved.is_empty() {
                items[face].x1 = items[face].x1.max(reach);
            }
            for (m, a, b, line) in moved {
                let item = &mut items[m];
                item.x0 = a;
                item.x1 = b;
                let height = item.bottom - item.top;
                item.top = row_top + line as f64 * ch;
                item.bottom = item.top + height;
                if line > 0 {
                    item.left = f64::NEG_INFINITY;
                }
            }
        }
    }
    let collapse = adapt.on(Rule::CollapseGaps);
    // A sticky sidebar (a sticky box in the flow, narrower than half the
    // page: a table of contents, an ad that stays in view) sits beside
    // whatever the page scrolls past it, so it holds no gap open: rows
    // blank in every column but its own collapse too (#786). Its extent
    // is its box and its blocks' (one that scrolls within itself shows
    // more than its box); a picture inside it is part of it.
    let mut sidebars: Vec<(usize, crate::engine::Rect)> = page
        .layers
        .iter()
        .enumerate()
        .filter(|(_, l)| !l.fixed && l.place == Place::Flow && l.rect.width < page.width / 2.0)
        .map(|(k, l)| (k, l.rect))
        .collect();
    // Each block in one: the sidebar's index in `sidebars`.
    let mut beside: HashMap<crate::engine::NodeId, usize> = HashMap::new();
    for block in &page.blocks {
        let Some((k, (_, extent))) = block
            .stack
            .layer
            .and_then(|l| sidebars.iter_mut().enumerate().find(|(_, (k, _))| *k == l))
        else {
            continue;
        };
        beside.insert(block.node, k);
        let (top, bottom) = (
            extent.y.min(block.rect.y),
            extent.bottom().max(block.rect.bottom()),
        );
        extent.y = top;
        extent.height = bottom - top;
    }
    // Terminal glyphs are not Chrome's: a box whose text needs more cells
    // than it has grows to the right, into cells no box beside it (on the
    // rows it spans) claims, before its text wraps.
    // (A picture beside a text keeps the rows Chrome gave it, for this:
    // capped to fewer, it would leave the text free to grow under where it
    // was, across the next column.)
    let chrome_bottom = |i: &Item| match i.media {
        Some((index, _, _)) => i.bottom.max(i.top + page.media[index].rect.height),
        None => i.bottom,
    };
    let snapshot: Vec<(f64, f64, usize)> = items
        .iter()
        .map(|i| (i.top, chrome_bottom(i), i.x0))
        .collect();
    for (n, item) in items.iter_mut().enumerate() {
        let Some((spans, first)) = &item.wrap else {
            continue;
        };
        let needed = item.x0
            + first
                .iter()
                .chain(spans.iter())
                .map(|s| cell_len(&s.text))
                .sum::<usize>();
        if needed > item.x1 {
            let limit = snapshot
                .iter()
                .enumerate()
                .filter(|(m, (top, bottom, x0))| {
                    *m != n
                        && *top < item.bottom - 0.5
                        && item.top < *bottom - 0.5
                        && *x0 >= item.x1
                })
                .map(|(_, (_, _, x0))| x0.saturating_sub(1))
                .min()
                .unwrap_or(columns);
            let limit = item.allocation.map_or(limit, |(_, end)| end.min(limit));
            // Not out of a sticky sidebar: what is beside it is whatever
            // the page scrolls past, which the next row of the main column
            // can be (#786: an ad's text across MDN's code pushed it down
            // by a screen).
            let limit = match beside.get(&item.node).filter(|_| collapse) {
                Some(&k) => limit.min(snap(sidebars[k].1.x, sidebars[k].1.right()).1),
                None => limit,
            };
            item.x1 = needed.min(limit).max(item.x1);
        }
    }
    // Still narrower than its longest word (a right-aligned "10." in a
    // narrow column, a box at the page's right edge), a box grows to the
    // left too, into cells no box beside it on its rows claims, so a word
    // is never broken over rows when there is room for it.
    let mut placed: Vec<(f64, f64, usize, usize)> = items
        .iter()
        .map(|i| (i.top, i.bottom, i.x0, i.x1))
        .collect();
    for n in 0..items.len() {
        let Some((spans, first)) = &items[n].wrap else {
            continue;
        };
        // (A short run takes its whole text's cells at its right only: it
        // does not start left of its box.)
        let want = if items[n].whole {
            min_cells(&items[n], first, spans)
        } else {
            min_content(first, spans)
        }
        .min(columns);
        let (top, bottom, x0, x1) = placed[n];
        if x1 - x0 >= want {
            continue;
        }
        let limit = placed
            .iter()
            .enumerate()
            .filter(|(m, (t, b, _, end))| {
                *m != n && *t < bottom - 0.5 && top < *b - 0.5 && *end <= x0
            })
            .map(|(_, (_, _, _, end))| end + 1)
            .max()
            .unwrap_or(0);
        let limit = items[n]
            .allocation
            .map_or(limit, |(start, _)| start.max(limit));
        let start = x1.saturating_sub(want).max(limit).min(x0);
        items[n].x0 = start;
        placed[n].2 = start;
    }
    // A word is never broken over rows while the screen has the cells for
    // it. A box still narrower than its longest word, with boxes on both
    // sides (a sidebar's `Subscriptions` in nine cells, a channel's name
    // beside its picture), takes the cells from what is at its right on
    // its rows: a text there starts later, when it keeps room for its own
    // longest word, and a picture gives up a few cells of its width. When
    // one of them cannot give, the box stops before it, and a one-word
    // label is shortened with `…` rather than broken (`Subscripti…`, not
    // `Subscriptio` over `ns`). At the screen's right edge the box moves
    // left instead. Only a word wider than the screen is broken.
    if adapt.on(Rule::WholeWords) {
        for n in 0..items.len() {
            let Some((spans, first)) = &items[n].wrap else {
                continue;
            };
            if items[n].one_line {
                continue;
            }
            let want = min_cells(&items[n], first, spans).min(columns);
            let (top, bottom, mut x0, x1) = placed[n];
            if x1 - x0 >= want {
                continue;
            }
            let label = items[n].whole
                || spans
                    .iter()
                    .flat_map(|s| s.text.split_whitespace())
                    .take(2)
                    .count()
                    == 1;
            let mut end = x0 + want;
            if end > columns {
                // (A short run that is no label moves left only into
                // cells nothing on its rows claims.)
                let free = if items[n].run && !label {
                    placed
                        .iter()
                        .enumerate()
                        .filter(|&(m, &(t, b, _, m1))| {
                            m != n && t < bottom - 0.5 && top < b - 0.5 && m1 <= x0
                        })
                        .map(|(_, &(_, _, _, m1))| m1 + 1)
                        .max()
                        .unwrap_or(0)
                } else {
                    0
                };
                // Without room for the whole run there, it wants its
                // longest word only, as any text.
                let want = if columns - free.min(columns) < want {
                    min_content(first, spans).min(columns)
                } else {
                    want
                };
                x0 = columns - want;
                end = columns;
                // A whole face moved left takes its cells from the text
                // that ran up to it on its rows (a title before a menu
                // button), which wraps a cell before it; a text that
                // cannot give them (its longest word needs them) keeps
                // them, and the face is cut.
                if items[n].whole {
                    for m in 0..items.len() {
                        let (t, b, m0, m1) = placed[m];
                        if m == n || t >= bottom - 0.5 || top >= b - 0.5 || m1 <= x0 || m0 >= x0 {
                            continue;
                        }
                        let gives = match &items[m].wrap {
                            Some((spans, first)) => {
                                !items[m].one_line
                                    && !items[m].whole
                                    && x0 > m0 + min_content(first, spans)
                            }
                            None => false,
                        };
                        if gives {
                            items[m].x1 = x0 - 1;
                            placed[m].3 = x0 - 1;
                        } else {
                            x0 = x0.max((m1 + 1).min(placed[n].2));
                        }
                    }
                }
            }
            // What starts in the cells it takes, on its rows, and what
            // each can give: its new first column.
            // A short run that is not a label takes only free cells: a
            // text beside it (a column of its own) keeps its width, and a
            // picture its cells; a short text after it with free cells
            // past it moves along.
            let run_only = items[n].run && !label;
            let mut moves: Vec<(usize, usize)> = Vec::new();
            // Texts that move along whole, a run's next word (`Save`
            // after `View history`): their box keeps its width.
            let mut along: Vec<usize> = Vec::new();
            for m in 0..items.len() {
                let (t, b, m0, m1) = placed[m];
                if m == n || t >= bottom - 0.5 || top >= b - 0.5 || m0 < x1 || m0 > end {
                    continue;
                }
                let start = end + 1;
                // The cells free after it on its rows.
                let room = placed
                    .iter()
                    .enumerate()
                    .filter(|&(o, &(ot, ob, o0, _))| {
                        o != m && o != n && ot < b - 0.5 && t < ob - 0.5 && o0 >= m1
                    })
                    .map(|(_, &(_, _, o0, _))| o0.saturating_sub(1))
                    .min()
                    .unwrap_or(columns);
                let gives = match (&items[m].wrap, items[m].media) {
                    (Some((spans, first)), _) if !items[m].one_line => {
                        let shrinks = !run_only && m1 >= start + min_content(first, spans);
                        if !shrinks && items[m].run && m1 + (start - m0) <= room {
                            along.push(m);
                        }
                        shrinks || along.contains(&m)
                    }
                    // A picture gives a few cells of its width; a small
                    // one (an icon, a badge) moves along whole.
                    (None, Some((_, _, cols))) if !run_only => {
                        let taken = start - m0;
                        cols.min(m1 - m0) >= (3 * taken).max(8) + taken
                            || (m1 - m0 <= 4 && m1 + taken <= columns)
                    }
                    _ => false,
                };
                if gives {
                    moves.push((m, start));
                } else {
                    end = end.min(m0.saturating_sub(1)).max(x1);
                }
            }
            for (m, start) in moves {
                if start <= end + 1 && placed[m].2 <= end {
                    let start = end + 1;
                    let taken = start - placed[m].2;
                    if along.contains(&m)
                        || items[m].media.is_some() && placed[m].3 - placed[m].2 <= 4
                    {
                        items[m].x1 += taken;
                        placed[m].3 += taken;
                    } else if let Some((_, _, cols)) = &mut items[m].media {
                        *cols = cols.saturating_sub(taken);
                        for line in &mut items[m].lines {
                            narrow_placeholder(line, taken);
                        }
                    }
                    items[m].x0 = start;
                    placed[m].2 = start;
                }
            }
            items[n].x0 = x0;
            items[n].x1 = end;
            placed[n] = (top, bottom, x0, end);
            if end - x0 < want && label {
                items[n].one_line = true;
            }
        }
    }
    for item in items.iter_mut() {
        if let Some(code) = &item.code {
            item.lines = code_rows(code, item.x1 - item.x0, &[], &[]);
        }
        if let Some((index, first, gutter)) = &item.editor {
            item.lines = editor_lines(
                &page.controls[*index],
                *index,
                first,
                item.x1 - item.x0,
                gutter,
            );
        }
        if let Some(node) = item.log {
            let log = page
                .logs
                .iter()
                .find(|log| log.node == node)
                .expect("source log");
            item.lines = log_lines(log, item.x1 - item.x0, item.lines.len(), page, marks);
        }
        if let Some(caption) = &item.caption {
            item.lines
                .extend(wrap(caption, (item.x1 - item.x0).max(1), &[], &[]));
        }
        let Some((spans, first)) = &item.wrap else {
            continue;
        };
        item.lines = wrap(spans, item.x1 - item.x0, first, &[]);
        if (item.one_line || item.whole) && item.lines.len() > 1 {
            // A face keeps its closing bracket: `[Sign…]`.
            let width = item.x1 - item.x0;
            let hint: usize = first.iter().map(|s| cell_len(&s.text)).sum();
            item.lines = vec![match spans.as_slice() {
                [face] if face.control.is_some() && width >= hint + 3 => {
                    let mut line = Line {
                        spans: first.clone(),
                    };
                    line.spans.push(Span {
                        text: cut_face(&face.text, width - hint),
                        ..face.clone()
                    });
                    line
                }
                _ => cut_line(first, spans, width),
            }];
        }
    }
    if let Some(source) = source
        && part == Part::Flow
    {
        source::stack_grids(
            source,
            &mut items,
            &stacked_grids,
            columns,
            (cw, ch),
            stacking.as_ref(),
        );
        source::stack_figures(source, &mut items, columns, (cw, ch), marks);
        if let Some(stacking) = &stacking {
            source::keep_flow_order(source, stacking, &mut items);
        }
    }
    code_pitch(&mut items, ch);
    // Boxes Chrome started at one height, side by side, are a row (a row
    // of cards, a lead's headline and its picture, a sidebar's first
    // entry and the paragraph beside it): they start level, under the
    // lowest of what is above all their columns. Packed upwards one by
    // one, the box whose own columns happen to be free further up would
    // leave the row.
    // (Before the tops of one line's boxes are evened out, below: a time
    // four pixels under another column's is not in its row.)
    if part == Part::Flow && adapt.on(Rule::CollapseGaps) {
        let mut order: Vec<usize> = (0..items.len())
            .filter(|&i| {
                let item = &items[i];
                item.row.is_none()
                    && item.float.is_none()
                    && item.line.is_none()
                    && item.x1 > item.x0
            })
            .collect();
        order.sort_by(|&a, &b| items[a].top.total_cmp(&items[b].top));
        let mut at = 0;
        while at < order.len() {
            let top = items[order[at]].top;
            let mut end = at + 1;
            while end < order.len() && items[order[end]].top - top < LEVEL_PIXELS {
                end += 1;
            }
            // (Side by side, a gutter apart at most: boxes level with
            // one another across the page, with other things between
            // them, are level by chance. And not what follows another box
            // on its line, a time's section: that one goes with the box
            // it follows.)
            let one_row = |k: usize| items[k].bottom - items[k].top <= 1.5 * ch;
            let mut window: Vec<usize> = order[at..end]
                .iter()
                .copied()
                .filter(|&i| {
                    !(one_row(i)
                        && order.iter().any(|&k| {
                            k != i
                                && one_row(k)
                                && (items[k].top - items[i].top).abs() < ch / 3.0
                                && items[k].x1 <= items[i].x0
                                && items[i].x0 <= items[k].x1 + LINE_GAP_CELLS
                        }))
                })
                .collect();
            window.sort_by_key(|&i| items[i].x0);
            let mut group: Vec<usize> = Vec::new();
            let mut groups: Vec<Vec<usize>> = Vec::new();
            for i in window {
                match group.last() {
                    Some(&g) if items[i].x0 < items[g].x1 => continue,
                    // (A whole face level with a text is in its row
                    // however far the text's words end from it: a menu
                    // button at the right edge of a card with a short
                    // title. Alone, it packed upwards onto a row of its
                    // own above the title.)
                    Some(&g)
                        if items[i].x0 > items[g].x1 + LEVEL_GUTTER_CELLS
                            && !(items[i].whole && items[g].wrap.is_some()) =>
                    {
                        groups.push(std::mem::take(&mut group));
                    }
                    _ => {}
                }
                group.push(i);
            }
            groups.push(group);
            for group in groups.into_iter().filter(|g| g.len() > 1) {
                lines_of.push(group.iter().map(|&g| (items[g].x0, items[g].x1)).collect());
                for &g in &group {
                    items[g].line = Some(lines_of.len() - 1);
                }
            }
            at = end;
        }
    }
    // Reading order: top, then left. A table's rows keep their order, even
    // where rounding puts a row and the one under it (Hacker News's subtext
    // and the next story) on the same terminal row: each table row sorts at
    // the terminal row of its highest cell, never above the row before it,
    // and then by its index. One key per item, so the order is total.
    let terminal_row = |top: f64| (top / ch).round() as i64;
    // Boxes Chrome put on one line have tops a pixel or two apart (a
    // rating's stars and the count after them, 332.6 and 333.4): rounded
    // one by one they can land on two rows, the count above its stars.
    // One-row boxes whose tops are within a third of a row share the top
    // of the highest of them, so they round together.
    // Each group of boxes on one line too: its boxes' columns.
    {
        let mut order: Vec<usize> = (0..items.len())
            .filter(|&i| items[i].row.is_none() && items[i].bottom - items[i].top <= 1.5 * ch)
            .collect();
        order.sort_by(|&a, &b| items[a].top.total_cmp(&items[b].top));
        let mut anchor = f64::NEG_INFINITY;
        let mut line: Vec<usize> = Vec::new();
        let mut close = |line: &mut Vec<usize>, items: &mut [Item]| {
            // Those of a line that stand close together (a label and its
            // value, a few cells apart) start on one row too, whatever is
            // above each: a group of the line.
            line.sort_by_key(|&i| items[i].x0);
            let mut group: Vec<usize> = Vec::new();
            let mut end = 0;
            for &i in line.iter() {
                if !group.is_empty() && items[i].x0 > end + LINE_GAP_CELLS {
                    if group.len() > 1 {
                        lines_of.push(group.iter().map(|&g| (items[g].x0, items[g].x1)).collect());
                        for &g in &group {
                            items[g].line = Some(lines_of.len() - 1);
                        }
                    }
                    group.clear();
                }
                end = end.max(items[i].x1);
                group.push(i);
            }
            if group.len() > 1 {
                lines_of.push(group.iter().map(|&g| (items[g].x0, items[g].x1)).collect());
                for &g in &group {
                    items[g].line = Some(lines_of.len() - 1);
                }
            }
            line.clear();
        };
        for i in order {
            if items[i].top - anchor < ch / 3.0 {
                let shift = items[i].top - anchor;
                items[i].top -= shift;
                items[i].bottom -= shift;
            } else {
                close(&mut line, &mut items);
                anchor = items[i].top;
            }
            // (In a float: a box of its own, where Chrome's rows are
            // re-counted. Elsewhere the rows stay level with Chrome's.)
            if items[i].lines.len() == 1 && items[i].float.is_some() {
                line.push(i);
            }
        }
        close(&mut line, &mut items);
    }
    let mut table_rows_at: HashMap<crate::engine::NodeId, Vec<(usize, i64)>> = HashMap::new();
    for item in &items {
        if let Some((table, index)) = item.row {
            let rows = table_rows_at.entry(table).or_default();
            let r = terminal_row(item.top);
            match rows.iter_mut().find(|(i, _)| *i == index) {
                Some((_, at)) => *at = (*at).min(r),
                None => rows.push((index, r)),
            }
        }
    }
    let mut row_at: HashMap<(crate::engine::NodeId, usize), i64> = HashMap::new();
    for (table, mut rows) in table_rows_at {
        rows.sort_by_key(|(index, _)| *index);
        let mut floor = i64::MIN;
        for (index, r) in rows {
            floor = floor.max(r);
            row_at.insert((table, index), floor);
        }
    }
    let own = |item: &Item| match item.row {
        Some(row) => (row_at[&row], row.1, item.left),
        None => (terminal_row(item.top), 0, item.left),
    };
    // A float is placed whole, at the row it starts on, before what runs
    // beside it: its boxes sort together at its top (half a row early, so
    // a paragraph Chrome starts level with it, a few pixels higher, is
    // still after it), in their own order. Then the rows it takes are
    // known when the text beside it is placed.
    // (Where its boxes were moved, stacked with the flow around them by
    // `figure-flow`, at the highest of them: it keeps its place among
    // what that stack put above and under it.)
    let mut float_tops: HashMap<usize, f64> = HashMap::new();
    for item in &items {
        if let Some(f) = item.float {
            let top = float_tops.entry(f).or_insert(f64::INFINITY);
            *top = top.min(item.top);
        }
    }
    for (&f, top) in &mut float_tops {
        if (*top - page.floats[f].rect.y).abs() <= ch {
            *top = page.floats[f].rect.y;
        }
    }
    let key = |item: &Item| {
        let (row, index, left) = own(item);
        match item.float {
            Some(f) => (terminal_row(float_tops[&f] - ch / 2.0), 0, row, index, left),
            None => (row, 1, row, index, left),
        }
    };
    items.sort_by(|a, b| {
        let (ma, ga, ra, ia, la) = key(a);
        let (mb, gb, rb, ib, lb) = key(b);
        ma.cmp(&mb)
            .then(ga.cmp(&gb))
            .then(ra.cmp(&rb))
            .then(ia.cmp(&ib))
            .then(la.total_cmp(&lb))
    });
    let mut logs = Vec::new();
    type Placed = (
        f64,
        f64,
        f64,
        usize,
        usize,
        Vec<Line>,
        crate::engine::NodeId,
        Option<(usize, usize, usize)>,
        Option<(crate::engine::NodeId, usize)>,
        // Its text, when it can be wrapped again beside a float, and the
        // float it is in.
        Option<(Vec<Span>, Vec<Span>)>,
        Option<usize>,
        // The group of boxes on one line it is in.
        Option<usize>,
    );
    // Each table row's cells' columns, so its first cell placed starts the
    // row below every cell's column, and the rest start there too.
    let mut table_rows: HashMap<(crate::engine::NodeId, usize), Vec<(usize, usize)>> =
        HashMap::new();
    for item in &items {
        if let Some(row) = item.row {
            table_rows.entry(row).or_default().push((item.x0, item.x1));
        }
    }
    let mut row_tops: HashMap<(crate::engine::NodeId, usize), usize> = HashMap::new();
    // The terminal rows each table row's cells took: first and end.
    let mut row_rows: HashMap<(crate::engine::NodeId, usize), (usize, usize)> = HashMap::new();
    let mut line_tops: HashMap<usize, usize> = HashMap::new();
    // The last box placed of each of Chrome's rows: its row and its end.
    let mut line_last: HashMap<i64, (usize, usize)> = HashMap::new();
    // Chrome's extent of each box placed: its top and bottom, in pixels,
    // and its columns.
    let mut extents: Vec<(f64, f64, usize, usize)> = Vec::new();
    // And the row after its last, as placed.
    let mut placed_above: Vec<(f64, f64, usize, usize, usize)> = Vec::new();
    // The highest row a box of each of Chrome's rows got.
    let mut level_tops: HashMap<i64, usize> = HashMap::new();
    // No box ends past the screen (one moved along by a widened word
    // might).
    for item in &mut items {
        item.x1 = item.x1.min(columns);
        item.x0 = item.x0.min(item.x1.saturating_sub(1));
    }
    // The nodes of boxes taken out of the flow (a code block's toolbar).
    let positioned: std::collections::HashSet<crate::engine::NodeId> = items
        .iter()
        .filter(|it| {
            matches!((source, it.source), (Some(source), Some(n)) if source::positioned(source, n))
        })
        .map(|it| it.node)
        .collect();
    let mut boxes: std::collections::VecDeque<Placed> = items
        .into_iter()
        .map(|i| {
            if let Some(log) = i.log {
                logs.push((log, i.lines.len()));
            }
            // A face cut to one row, a table's cell and a float's own text
            // keep their lines.
            let again = i
                .wrap
                .filter(|_| !i.one_line && i.row.is_none() && i.float.is_none());
            (
                i.top,
                i.anchor.unwrap_or(i.top),
                i.bottom,
                i.x0,
                i.x1,
                i.lines,
                i.node,
                i.media,
                i.row,
                again,
                i.float,
                i.line,
            )
        })
        .collect();
    // Each float placed so far: its rows (first, end) and its columns.
    type Extent = ((usize, usize), (usize, usize));
    let mut float_at: Vec<Option<Extent>> = vec![None; page.floats.len()];
    let mut placed_logs = Vec::new();
    let slot_start = slots.len();
    let mut occupied: Vec<(NodeId, Region)> = Vec::new();
    let mut regions = Vec::new();
    let mut inline: Vec<(Region, String)> = Vec::new();
    // Each row's first box: its node, which of its lines, and that line's
    // place on the page.
    let mut owner: Vec<Option<(crate::engine::NodeId, usize, f64)>> = Vec::new();
    let mut skyline = vec![0usize; columns];
    // Under each column's last box: where Chrome ended it, in pixels.
    let mut under = vec![f64::NEG_INFINITY; columns];
    // Whether the box each column's skyline ends with is a picture's.
    let mut pictured = vec![false; columns];
    // Whether it is a list item's text, and the list items' nodes.
    let mut item_above = vec![false; columns];
    let listed: std::collections::HashSet<crate::engine::NodeId> = page
        .blocks
        .iter()
        .filter(|b| matches!(b.kind, BlockKind::ListItem { .. }))
        .map(|b| b.node)
        .collect();
    // The tables of code (a diff's or a code view's lines, a row each):
    // most of their text is code, whatever else each row has (its line
    // numbers).
    let code_tables: std::collections::HashSet<crate::engine::NodeId> = page
        .blocks
        .iter()
        .filter_map(|b| match &b.kind {
            BlockKind::Table(table) => Some((b.node, table)),
            _ => None,
        })
        .filter(|(_, table)| {
            let (mut code, mut all) = (0, 0);
            for run in table.rows.iter().flatten().flat_map(|cell| &cell.runs) {
                let cells = cell_len(run.text.trim());
                all += cells;
                if run.code {
                    code += cells;
                }
            }
            code * 2 > all
        })
        .map(|(node, _)| node)
        .collect();
    // The list items of an evenly spaced list: under the item before
    // them at its left edge, as tall a line, and as far from it as their
    // neighbour is from its own (a contents list, a sidebar's links). A
    // card's lines, each a list item's too, are of several sizes, set
    // unevenly apart.
    let even_items: std::collections::HashSet<crate::engine::NodeId> = {
        let items: Vec<&Block> = page
            .blocks
            .iter()
            .filter(|b| matches!(b.kind, BlockKind::ListItem { .. }) && in_part(b).is_some())
            .collect();
        // Each item's gap from the item before it, when it is its like.
        let gaps: Vec<Option<f64>> = (0..items.len())
            .map(|i| {
                let (above, item) = (items.get(i.checked_sub(1)?)?, items[i]);
                let line = above.rect.height.min(item.rect.height);
                let gap = item.rect.y - above.rect.bottom();
                ((item.rect.x - above.rect.x).abs() <= 1.0
                    && gap > 0.0
                    && gap < SET_APART * ch
                    && [above.rect.height, item.rect.height]
                        .iter()
                        .all(|h| (h - line).abs() <= 1.0 || *h >= 1.8 * line))
                .then_some(gap)
            })
            .collect();
        let same =
            |a: Option<f64>, b: Option<f64>| a.zip(b).is_some_and(|(a, b)| (a - b).abs() <= 1.0);
        (0..items.len())
            .filter(|&i| {
                same(gaps[i], i.checked_sub(1).and_then(|k| gaps[k]))
                    || same(gaps[i], gaps.get(i + 1).copied().flatten())
            })
            .map(|i| items[i].node)
            .collect()
    };
    // Each cell holds its grapheme (a character and any zero-width marks
    // after it); an empty string is the second cell of a wide character.
    let mut grid: Vec<Vec<Option<(String, usize)>>> = Vec::new();
    let mut styles: Vec<(String, Option<usize>)> = Vec::new();
    // Rows taken out so far by collapsed gaps: every box after one moves
    // up by them, so what is beside it keeps its place.
    let mut lifted = 0usize;
    let in_sidebar = |node: crate::engine::NodeId, media: Option<(usize, usize, usize)>| {
        beside.contains_key(&node)
            || media
                .and_then(|(index, _, _)| page.media.get(index))
                .is_some_and(|m| {
                    sidebars.iter().any(|(_, r)| {
                        m.rect.x >= r.x - 1.0
                            && m.rect.right() <= r.right() + 1.0
                            && m.rect.y >= r.y - 1.0
                            && m.rect.bottom() <= r.bottom() + 1.0
                    })
                })
    };
    // The rows the boxes outside sticky sidebars take.
    let mut flow_rows = 0usize;
    while let Some(next) = boxes.pop_front() {
        let (
            top,
            anchor,
            bottom,
            mut x0,
            mut x1,
            mut lines,
            node,
            media,
            table_row,
            again,
            float,
            line,
        ) = next;
        let sidebar = collapse && !sidebars.is_empty() && in_sidebar(node, media);
        // A page can place a block millions of pixels down: blank rows
        // past a few screens tell the reader nothing, so the gap is capped
        // and the grid grows with the content, not the coordinates.
        let mut y0 = ((top / ch).round().max(0.0) as usize)
            .saturating_sub(lifted)
            .min(grid.len() + MAX_GAP_ROWS);
        // Rows blank in every column (no box drew on them: the place of
        // an empty slot, a hidden menu, a spacer) collapse to one, none at
        // the top of the page.
        let below = if sidebars.is_empty() {
            grid.len()
        } else {
            flow_rows
        };
        let keep = below + usize::from(below > 0);
        // (A float's boxes take their rows beside the page's: they lift
        // nothing.)
        if collapse && !sidebar && float.is_none() && y0 > keep {
            lifted += y0 - keep;
            y0 = keep;
        }
        // Text runs beside a float by the terminal's rows, not Chrome's:
        // a paragraph that starts while the float's rows last is wrapped
        // to the columns beside it, and the lines it has past the float's
        // last row are wrapped again to the whole width, under it. Chrome
        // decides the same by its own line heights, which are not ours: a
        // paragraph it put under the float can start beside it here, and
        // left at its whole width would push the float's rows apart or
        // leave a section's heading without its body.
        if let Some((spans, first)) = &again {
            let level = |from: usize, to: usize, skyline: &[usize]| {
                skyline[from..to].iter().copied().max().unwrap_or(0).max(y0)
            };
            for (f, at) in float_at.iter().enumerate() {
                let Some(((_, end), (f0, f1))) = *at else {
                    continue;
                };
                let right = page.floats[f].right;
                let touches = if right {
                    x1 + 1 >= f0 && x0 < f0
                } else {
                    x0 <= f1 + 1 && x1 > f1
                };
                // Beside it, and the columns it has under it.
                let (b0, b1) = if right {
                    (x0, f0.saturating_sub(1))
                } else {
                    ((f1 + 1).min(columns), x1)
                };
                if !touches || b1 <= b0 {
                    continue;
                }
                let (w0, w1) = if right {
                    (x0, x1.max(f1).min(columns))
                } else {
                    (x0.min(f0), x1)
                };
                let start = level(b0, b1, &skyline);
                if start >= end {
                    // Under this float: the whole width, if Chrome's lines
                    // beside it had narrowed its box. Another float may
                    // still be beside it.
                    if (w0, w1) != (x0, x1) {
                        (x0, x1) = (w0, w1);
                        lines = wrap(spans, x1 - x0, first, &[]);
                    }
                    continue;
                }
                if b1 - b0 < crate::adapt::MIN_BESIDE_FLOAT {
                    break;
                }
                let beside = wrap(spans, b1 - b0, first, &[]);
                let room = end - start;
                (x0, x1) = (b0, b1);
                // (One line more than the float has rows stays with them.)
                if beside.len() <= room + 1 {
                    lines = beside;
                } else {
                    let rest = wrap(&rejoined(&beside[room..]), w1 - w0, &[], &[]);
                    boxes.push_front((
                        top,
                        anchor + room as f64 * ch,
                        bottom,
                        w0,
                        w1,
                        rest,
                        node,
                        None,
                        None,
                        None,
                        None,
                        None,
                    ));
                    lines = beside[..room].to_vec();
                }
                break;
            }
        }
        // A box with nothing to show takes no row: a button with no name
        // and no picture (a pager's hidden arrows) would hold a blank row
        // under what is above it.
        if collapse
            && media.is_none()
            && float.is_none()
            && table_row.is_none()
            && !logs.iter().any(|(log, _)| *log == node)
            && lines.iter().all(|l| {
                l.spans
                    .iter()
                    .all(|s| s.text.trim().is_empty() && s.picture.is_none())
            })
        {
            continue;
        }
        // A button's label is wrapped in full, so its action can be read,
        // up to three rows more than Chrome gave its box: Chrome clips a
        // long label to its box (a list of chapters on one line, ended
        // with an ellipsis), and all of it would push the page down by a
        // dozen rows.
        if collapse && media.is_none() {
            let of_button = |c: Option<usize>| {
                c.and_then(|c| page.controls.get(c))
                    .is_some_and(|control| control.role == Role::Button)
            };
            let button = lines.iter().any(|l| !l.spans.is_empty())
                && lines.iter().all(|l| {
                    l.spans
                        .iter()
                        .all(|s| s.text.trim().is_empty() || of_button(s.control))
                });
            // Saturating: a box taller than a `usize` of rows (absurd
            // geometry from a page) casts to `usize::MAX`.
            let room =
                (((bottom - top) / ch).round().max(1.0) as usize).saturating_add(LABEL_EXTRA_ROWS);
            if button && lines.len() > room {
                lines.truncate(room);
                if let Some(span) = lines.last_mut().and_then(|l| l.spans.last_mut()) {
                    let width = cell_len(&span.text);
                    let cut = crate::clean::truncate(&span.text, width.saturating_sub(2).max(1));
                    span.text = format!("{}…]", cut.trim_end_matches(['…', ']']));
                }
            }
        }
        // The row a box starts on, under the boxes above it in `ranges`
        // of columns. Chrome's own row, or the first free one. And the
        // space between two boxes is the page's, not the rounding's: a
        // box Chrome set apart from the one above it (a paragraph's
        // margin, most of a row or more) keeps a blank row when the rows
        // above it grew and it is pushed down. Inside a float, a box
        // Chrome put right under another (an infobox's rows, a row and a
        // half apart) starts on the next row, with no blank row where
        // Chrome's pixels round to one: a float is a box of its own, with
        // no row beside it to stay level with.
        let settle =
            |ranges: &[(usize, usize)], skyline: &[usize], under: &[f64], in_table: bool| {
                let (mut sky, mut edge) = (0usize, f64::NEG_INFINITY);
                for &(a, b) in ranges {
                    for c in a..b {
                        if skyline[c] > sky {
                            (sky, edge) = (skyline[c], under[c]);
                        } else if skyline[c] == sky {
                            edge = edge.max(under[c]);
                        }
                    }
                }
                // Whether it is a list item under another of its list.
                let after_item = listed.contains(&node)
                    && ranges
                        .iter()
                        .all(|&(a, b)| (a..b).all(|c| skyline[c] < sky || item_above[c]));
                // Whether it is a line of code under the line before it:
                // a row of a table of code, under the row before it.
                let after_line = in_table
                    && table_row.is_some_and(|(table, r)| {
                        r > 0
                            && code_tables.contains(&table)
                            && row_rows
                                .get(&(table, r - 1))
                                .is_some_and(|rows| rows.1 == sky)
                    });
                if sky == 0 || !collapse || !edge.is_finite() {
                    return sky.max(y0);
                }
                // Blocks pack upwards. Chrome's pixels are not rows: a card
                // whose headline is at its top and whose summary is at its
                // bottom, beside a tall picture, has eight blank rows in it
                // when its pixels are carried over, and a column whose
                // neighbour ended sooner starts fifteen rows down. Under the
                // box above it, a box starts on the next row, or one blank row
                // on when Chrome set it apart (a margin, most of a row or
                // more); two, when it also starts a band of its own, with
                // nothing beside it reaching lower (a new section). Never
                // more.
                let gap = top - edge;
                let band = skyline.iter().copied().max().unwrap_or(0) <= sky;
                if gap >= 2.5 * ch && band {
                    y0.clamp(sky + 1, sky + 2)
                } else if gap >= SET_APART * ch {
                    sky + 1
                } else if gap > -2.0
                    && (float.is_some()
                        || (after_item && (gap < 0.5 * ch || even_items.contains(&node)))
                        || after_line)
                {
                    // (So does a list item Chrome put on the line under
                    // the item above it: items 24 px apart, a row and a
                    // third, whose tops rounded a row apart every third
                    // item; or further apart, but less than a blank row,
                    // in a list set evenly: items 32 px apart had a blank
                    // row at three places in four. And a line of code in a table under the line
                    // before it, however tall the page makes its rows: a
                    // diff's lines 24 px apart had a blank row after every
                    // third.)
                    sky
                } else if in_table && y0 < sky && gap >= PUSHED_GAP * ch {
                    // A table's row pushed down by a row above it that took
                    // more than Chrome's pixels (a cell's paragraphs set
                    // apart, a text that wrapped longer): the room Chrome left
                    // over it, less than a row but a margin all the same,
                    // would be lost with the rounding that showed it. It
                    // keeps its blank row. (Only a table's rows: they start
                    // level whatever is above; cards side by side would part.)
                    sky + 1
                } else {
                    // (Or, where the rows above it took more than Chrome's
                    // pixels and it now starts over the box above it, right
                    // under that box.)
                    y0.clamp(sky, sky + 1)
                }
            };
        // What follows a box on its line (a time and the section after
        // it, a rank and its headline: Chrome's row, a few cells on) starts
        // on the row that box got, not on one counted again from what is
        // above its own columns: the two would part.
        // Whether the box is the next thing in its column: Chrome put it
        // right under the one above it in its columns, or further down
        // (at a card's bottom) while a taller box beside them ran past
        // that one's end to its own top (the card's picture).
        let follows = {
            let (mut sky, mut edge) = (0usize, f64::NEG_INFINITY);
            for c in x0..x1 {
                if skyline[c] > sky {
                    (sky, edge) = (skyline[c], under[c]);
                } else if skyline[c] == sky {
                    edge = edge.max(under[c]);
                }
            }
            sky > 0
                && top - edge > -2.0
                && (top - edge < 2.5 * ch
                    || extents.iter().any(|&(t, b, c0, c1)| {
                        (c1 <= x0 || c0 >= x1) && t <= edge && b > edge && b > top - 2.5 * ch
                    }))
        };
        let chrome_row = (top / ch).round() as i64;
        let mate = line_last
            .get(&chrome_row)
            .filter(|(_, end)| float.is_none() && x0 >= *end && x0 <= end + LINE_GAP_CELLS)
            .map(|&(row, _)| row);
        let mut y = match mate {
            Some(row) => {
                let sky = skyline[x0..x1].iter().copied().max().unwrap_or(0);
                if collapse {
                    sky.max(row)
                } else {
                    sky.max(y0).max(row)
                }
            }
            None => settle(&[(x0, x1)], &skyline, &under, table_row.is_some()),
        };
        // A box follows the box Chrome put right above its text, though
        // its own box is wider than its text and something taller stands
        // in the rest of it: a card's last line (a time, a byline) spans
        // the card under a picture taller than the card's text, and it
        // belongs under that text, not a picture's height further down.
        let used = lines
            .iter()
            .map(|l| l.spans.iter().map(|s| cell_len(&s.text)).sum::<usize>())
            .max()
            .unwrap_or(0)
            .max(1);
        if collapse && float.is_none() && mate.is_none() && media.is_none() && x0 + used < x1 {
            let (mut sky, mut edge) = (0usize, f64::NEG_INFINITY);
            for c in x0..x0 + used {
                if skyline[c] > sky {
                    (sky, edge) = (skyline[c], under[c]);
                } else if skyline[c] == sky {
                    edge = edge.max(under[c]);
                }
            }
            let gap = top - edge;
            if sky > 0 && gap > -2.0 && gap < 2.5 * ch {
                y = y.min(if gap >= SET_APART * ch {
                    sky + 1
                } else {
                    y0.clamp(sky, sky + 1)
                });
            }
        }
        // A table row's cells start together: a cell that wrapped onto two
        // rows pushes the next row's cells down, all of them, not only the
        // ones in its column.
        if let Some(key) = table_row {
            let row_y = *row_tops
                .entry(key)
                .or_insert_with(|| settle(&table_rows[&key], &skyline, &under, true));
            y = y.max(row_y);
        } else if let Some(line) = line {
            // So do the boxes of one line that stand together.
            let row_y = line_tops
                .entry(line)
                .or_insert_with(|| settle(&lines_of[line], &skyline, &under, false));
            // (The first of them placed may be lower still: the rest
            // follow it.)
            y = y.max(*row_y);
            *row_y = y;
        }
        // A box taken out of the flow is not lifted over the box Chrome
        // put right above it that ends at its left (a paragraph, then a
        // code block's toolbar at the block's top right): packed up its
        // free columns, the toolbar stood rows above its code, beside the
        // heading.
        if collapse && float.is_none() && table_row.is_none() && positioned.contains(&node) {
            let floor = placed_above
                .iter()
                .filter(|&&(b_top, b_bottom, b0, b1, _)| {
                    b_bottom <= top + 1.0
                        && top - b_bottom < SET_APART * ch * 2.0
                        && b_top < top
                        && b0 < x0
                        && b1 <= x0 + 2
                        && b1 + LINE_GAP_CELLS >= x0
                })
                .map(|&(_, _, _, _, end)| end)
                .max();
            if let Some(floor) = floor {
                y = y.max(floor);
            }
        }
        // Packing never lifts a box over its row: where Chrome put two
        // boxes on one row (a sidebar's first entry and the paragraph
        // beside it), the second starts no higher than the first did,
        // though its own columns are free further up. (A box that follows
        // the one above it in its column stays with that one.)
        if collapse && float.is_none() {
            if y < y0
                && !follows
                && let Some(&level) = level_tops.get(&chrome_row)
            {
                y = y.max(level.min(y0));
            }
            level_tops
                .entry(chrome_row)
                .and_modify(|row| *row = (*row).min(y))
                .or_insert(y);
        }
        // Stacked pictures keep one blank row between them: Chrome sets
        // them a few pixels apart, or touching, which rounds to no row,
        // and as cells two pictures with nothing between them are one
        // block.
        if collapse
            && float.is_none()
            // (Not a badge on a line, nor a strip of small avatars, whose
            // pitch is two rows already.)
            && media.is_some_and(|(_, rows, _)| rows >= NAMED_PICTURE_ROWS)
            && (x0..x1).any(|c| pictured[c] && skyline[c] == y)
        {
            y += 1;
        }
        // (A table row's cells stay together where its first cell was
        // moved down since: level with a box beside the table.)
        if let Some(key) = table_row {
            let top = row_tops.entry(key).or_insert(y);
            y = y.max(*top);
            *top = y;
        }
        let rectangle = Region {
            row: y,
            column: x0,
            cols: x1 - x0,
            rows: lines.len(),
            media: usize::MAX,
        };
        occupied.push((node, rectangle));
        if !sidebar {
            flow_rows = flow_rows.max(y + lines.len());
        }
        if let Some(at) = logs.iter().position(|(log, _)| *log == node) {
            slots.push(LogSlot {
                node,
                region: rectangle,
                part,
            });
            let (log, rows) = logs.remove(at);
            placed_logs.push((log, y, rows));
        }
        if let Some((index, rows, cols)) = media {
            regions.push(Region {
                row: y,
                column: x0,
                cols: cols.min(x1 - x0),
                rows,
                media: index,
            });
        }
        for (k, line) in lines.iter().enumerate() {
            let row = y + k;
            while grid.len() <= row {
                grid.push(vec![None; columns]);
                owner.push(None);
            }
            owner[row].get_or_insert((node, k, anchor + k as f64 * ch));
            let mut x = x0;
            // (An icon's name is written once every box has its cells.)
            if icon_names.contains(&node) {
                if let Some(span) = line.spans.first() {
                    icon_rows.push((row, x0, x1, line.plain(), span.control));
                }
                continue;
            }
            for span in &line.spans {
                let start = x;
                let style = styles
                    .iter()
                    .position(|(s, c)| *s == span.style && *c == span.control)
                    .unwrap_or_else(|| {
                        styles.push((span.style.clone(), span.control));
                        styles.len() - 1
                    });
                for c in span.text.chars() {
                    let w = cell_len(&c.to_string());
                    if w == 0 {
                        // A combining mark joins the grapheme before it, in
                        // that grapheme's cell; with none before it in the
                        // box, it is dropped.
                        let base = (x0..x)
                            .rev()
                            .find(|&at| grid[row][at].as_ref().is_some_and(|(g, _)| !g.is_empty()));
                        if let Some(Some((g, _))) = base.map(|at| &mut grid[row][at]) {
                            g.push(c);
                        }
                        continue;
                    }
                    // Never past the box: what is beside it keeps its cells.
                    if x + w > x1 {
                        break;
                    }
                    grid[row][x] = Some((c.to_string(), style));
                    for extra in 1..w {
                        grid[row][x + extra] = Some((String::new(), style));
                    }
                    x += w;
                }
                if let Some(src) = &span.picture
                    && x > start
                {
                    inline.push((
                        Region {
                            row,
                            column: start,
                            cols: x - start,
                            rows: 1,
                            media: usize::MAX,
                        },
                        src.clone(),
                    ));
                }
            }
        }
        // (Never lowered: a box that followed its text up beside a taller
        // neighbour leaves that neighbour's rows as they are.)
        if float.is_none() && !lines.is_empty() {
            extents.push((top, bottom, x0, x1));
            placed_above.push((top, bottom, x0, x1, y + lines.len()));
        }
        for c in x0..x1 {
            if y + lines.len() >= skyline[c] {
                skyline[c] = y + lines.len();
                if !lines.is_empty() {
                    under[c] = bottom;
                    item_above[c] = media.is_none() && listed.contains(&node);
                    // (Its last row is the picture's, not a caption's.)
                    pictured[c] = media.is_some_and(|(_, rows, _)| {
                        rows >= NAMED_PICTURE_ROWS && rows == lines.len()
                    });
                }
            }
        }
        if !lines.is_empty() && table_row.is_none() {
            line_last.insert(chrome_row, (y, x1));
        }
        if let Some(key) = table_row {
            let rows = row_rows.entry(key).or_insert((y, y + lines.len()));
            *rows = (rows.0.min(y), rows.1.max(y + lines.len()));
        }
        if let Some(f) = float {
            let (c0, c1) = snap(page.floats[f].rect.x, page.floats[f].rect.right());
            let at = float_at[f].get_or_insert(((y, y), (c0.min(x0), c1.max(x1))));
            at.0 = (at.0.0.min(y), at.0.1.max(y + lines.len()));
            at.1 = (at.1.0.min(x0), at.1.1.max(x1));
        }
    }
    // An icon's name, from its icon's first cell on over the cells no
    // box has; a cell later, where a word ends at the icon's edge and
    // the name still has a free cell after it.
    for (row, x0, x1, name, control) in icon_rows {
        let free = |at: usize, grid: &[Vec<Option<(String, usize)>>]| {
            at < columns && grid[row][at].is_none()
        };
        let cells = cell_len(&name);
        let glued = x0 > 0
            && grid[row][x0 - 1]
                .as_ref()
                .is_some_and(|(g, _)| !g.trim().is_empty());
        let mut x = if glued && (x0 + 1..=x0 + 1 + cells).all(|at| free(at, &grid)) {
            x0 + 1
        } else {
            x0
        };
        let style = styles
            .iter()
            .position(|(s, c)| s.is_empty() && *c == control)
            .unwrap_or_else(|| {
                styles.push((String::new(), control));
                styles.len() - 1
            });
        // The cell the name's last grapheme went in.
        let mut last: Option<usize> = None;
        for c in name.chars() {
            let w = cell_len(&c.to_string());
            if w == 0 {
                // A zero-width character (a combining accent, a
                // variation selector, a joiner) is part of the grapheme
                // before it, in that grapheme's cell; with none written
                // yet, it is dropped.
                if let Some(Some((g, _))) = last.map(|at| &mut grid[row][at]) {
                    g.push(c);
                }
                continue;
            }
            if x + w > columns || (x + w > x1 && !(x..x + w).all(|at| free(at, &grid))) {
                break;
            }
            grid[row][x] = Some((c.to_string(), style));
            for extra in 1..w {
                grid[row][x + extra] = Some((String::new(), style));
            }
            last = Some(x);
            x += w;
        }
    }
    // A tinted table row's ground fills its cells' boxes, the blank cells
    // between and after its text included, as the page paints it, not
    // only under its text.
    for (key, fills) in &row_fills {
        let Some(&(first, end)) = row_rows.get(key) else {
            continue;
        };
        for (left, right, style) in fills {
            let (c0, c1) = snap(*left, *right);
            let at = styles
                .iter()
                .position(|(s, c)| s == style && c.is_none())
                .unwrap_or_else(|| {
                    styles.push((style.clone(), None));
                    styles.len() - 1
                });
            for row in grid.iter_mut().take(end).skip(first) {
                if row.len() < c1.min(columns) {
                    row.resize(c1.min(columns), None);
                }
                for cell in row.iter_mut().take(c1.min(columns)).skip(c0) {
                    if cell.is_none() {
                        *cell = Some((" ".to_string(), at));
                    }
                }
            }
        }
    }
    // Texts over a picture, in its cells where they are in its box; at
    // its right edge when they would run past it.
    let mut overlays = Vec::new();
    for (m, item) in overlaid {
        let (Some(region), Some((spans, first))) =
            (regions.iter().find(|r| r.media == m), item.wrap.as_ref())
        else {
            continue;
        };
        let media = &page.media[m];
        // A picture of Chrome's pixels shows the text already (a
        // duration over a thumbnail): drawn again in its cells, it stood
        // over its own picture a few pixels off.
        if marks.pictures && media.captured && media.picture.is_some() {
            continue;
        }
        let line = cut_line(first, spans, region.cols);
        let width = line.width();
        let row = region.row
            + (((item.top - media.rect.y) / ch).round().max(0.0) as usize)
                .min(region.rows.saturating_sub(1));
        let column = region.column
            + (((item.left - media.rect.x) / cw).round().max(0.0) as usize)
                .min(region.cols.saturating_sub(width));
        let Some(cells) = grid.get_mut(row) else {
            continue;
        };
        let mut x = column;
        for span in &line.spans {
            let style = styles
                .iter()
                .position(|(s, c)| *s == span.style && *c == span.control)
                .unwrap_or_else(|| {
                    styles.push((span.style.clone(), span.control));
                    styles.len() - 1
                });
            for c in span.text.chars() {
                let w = cell_len(&c.to_string());
                if w == 0 || x + w > (region.column + region.cols).min(columns) {
                    continue;
                }
                cells[x] = Some((c.to_string(), style));
                for extra in 1..w {
                    cells[x + extra] = Some((String::new(), style));
                }
                x += w;
            }
        }
        occupied.push((
            i64::MIN,
            Region {
                row,
                column,
                cols: line.width(),
                rows: 1,
                media: usize::MAX,
            },
        ));
        overlays.push((row, column, line));
    }
    // Only exclusive rectangles can be patched; adjacent video/text is
    // safe, but overlapping contributors retain the full composition path.
    let safe: Vec<_> = slots
        .drain(slot_start..)
        .filter(|slot| {
            occupied
                .iter()
                .filter(|(_, r)| rectangles_overlap(*r, slot.region))
                .count()
                == 1
        })
        .collect();
    slots.extend(safe);
    // Keys: a row with no box keeps to the row above it; a key met twice
    // (a table's caption and its cells share the table's node) is told
    // apart by how often it came.
    let (mut keys, mut y) = (
        Vec::with_capacity(owner.len()),
        Vec::with_capacity(owner.len()),
    );
    let mut seen: HashMap<u64, u64> = HashMap::new();
    let mut last = (0i64, 0usize, 0.0f64);
    let mut gap = 0usize;
    for row in &owner {
        let (node, k, at) = match row {
            Some(found) => {
                last = *found;
                gap = 0;
                *found
            }
            None => {
                gap += 1;
                (last.0, last.1, last.2 + gap as f64 * ch)
            }
        };
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hash::hash(&(node, k, gap), &mut hash);
        let key = std::hash::Hasher::finish(&hash);
        let count = seen.entry(key).or_default();
        keys.push(key ^ count.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        *count += 1;
        y.push(at);
    }
    let lines = grid
        .into_iter()
        .map(|row| {
            let mut line = Line::default();
            for cell in row {
                let (c, style) = match cell {
                    Some((g, _)) if g.is_empty() => continue,
                    Some((g, s)) => (g, Some(s)),
                    None => (" ".to_string(), None),
                };
                let (style, control) = style.map(|s| styles[s].clone()).unwrap_or_default();
                match line.spans.last_mut() {
                    Some(last) if last.style == style && last.control == control => {
                        last.text.push_str(&c)
                    }
                    _ => line.spans.push(Span {
                        text: c,
                        style,
                        control,
                        picture: None,
                    }),
                }
            }
            if let Some(last) = line.spans.last_mut()
                && last.style.is_empty()
            {
                let trimmed = last.text.trim_end().len();
                last.text.truncate(trimmed);
            }
            line.spans.retain(|s| !s.text.is_empty());
            line
        })
        .collect();
    let rows = keys
        .iter()
        .enumerate()
        .map(|(row, key)| (*key, row))
        .collect();
    Projection {
        lines,
        keys,
        y,
        rows,
        logs: placed_logs,
        regions,
        inline,
        overlays,
        ..Projection::default()
    }
}

/// [Snap a grid](Rule::SnapGrids): its items get equal cell widths that
/// tile its width, and when a column would be narrower than
/// [`MIN_GRID_CELLS`](crate::adapt::MIN_GRID_CELLS), fewer columns, its
/// items flowing into more rows. Every box inside an item moves with it;
/// what is under the grid moves by the rows it grew or saved. `parts`
/// gives a box's top, bottom, first and end columns, and left edge.
/// A short label alone on its row, right above a title at its left edge,
/// goes in front of the title's text: `Sponsored · Tidewell 1.7 L …`
/// ([`Rule::FoldLabels`]). The label's item is emptied (it takes no row);
/// the title starts where the label was.
fn fold_labels(items: &mut [Item], texts: &[(usize, bool, Option<usize>)], cell: (f64, f64)) {
    let (cw, ch) = cell;
    let plain = |item: &Item| -> Option<String> {
        let (spans, first) = item.wrap.as_ref()?;
        if !first.is_empty()
            || spans
                .iter()
                .any(|s| s.control.is_some() || s.picture.is_some())
        {
            return None;
        }
        let text: String = spans.iter().map(|s| s.text.as_str()).collect();
        let text = text.trim().to_string();
        (!text.is_empty()
            && cell_len(&text) <= crate::adapt::MAX_LABEL_CELLS
            && text.split_whitespace().count() <= 2
            && item.bottom - item.top <= 1.5 * ch)
            .then_some(text)
    };
    let titled = |item: &Item, heading: bool| {
        item.wrap.as_ref().is_some_and(|(spans, first)| {
            first.is_empty()
                && (heading
                    || spans
                        .iter()
                        .find(|s| !s.text.trim().is_empty())
                        .is_some_and(|s| s.control.is_some()))
        })
    };
    for (k, &(label, heading, layer)) in texts.iter().enumerate() {
        if heading || items[label].media.is_some() {
            continue;
        }
        let Some(text) = plain(&items[label]) else {
            continue;
        };
        let Some(&(title, _, _)) = texts[k + 1..].first().filter(|&&(n, h, l)| {
            let (a, b) = (&items[label], &items[n]);
            l == layer
                && titled(b, h)
                && (b.left - a.left).abs() <= cw
                && b.top >= a.bottom - 0.5
                && b.top - a.bottom <= 0.6 * ch
        }) else {
            continue;
        };
        let style = items[label]
            .wrap
            .as_ref()
            .and_then(|(spans, _)| spans.iter().find(|s| !s.text.trim().is_empty()))
            .map_or(String::new(), |s| s.style.clone());
        let top = items[label].top;
        items[label].wrap = None;
        items[label].lines = Vec::new();
        items[label].bottom = items[label].top;
        let item = &mut items[title];
        if let Some((spans, _)) = &mut item.wrap {
            spans.insert(0, Span::new(" · ".to_string(), "bright_black"));
            spans.insert(
                0,
                Span::new(text, format!("{style} dim").trim().to_string()),
            );
        }
        item.top = top;
    }
}

/// A code view's lines, each a box of its own beside its number (a file
/// view's numbers in a column of their own): each number and its line
/// are one row of code, so they stay level whatever pushes the line down
/// (a toolbar over the code's columns but not the numbers'), and the
/// lines, each a little taller in Chrome than a row, stack with no row
/// between them.
fn code_gutters(items: &mut [Item], ch: f64) {
    let one_row = |item: &Item| {
        item.code.is_some() && item.lines.len() == 1 && item.bottom - item.top <= 1.5 * ch
    };
    // A line's number set apart from the code (not in the code's font):
    // a one-row text of a few digits.
    let number = |item: &Item| {
        item.bottom - item.top <= 1.5 * ch
            && item.wrap.as_ref().is_some_and(|(spans, first)| {
                let text: String = spans.iter().map(|s| s.text.as_str()).collect();
                first.is_empty()
                    && spans
                        .iter()
                        .all(|s| s.control.is_none() && s.picture.is_none())
                    && (1..=6).contains(&text.trim().len())
                    && text.trim().chars().all(|c| c.is_ascii_digit())
            })
    };
    let mut order: Vec<usize> = (0..items.len())
        .filter(|&i| one_row(&items[i]) || number(&items[i]))
        .collect();
    order.sort_by(|&a, &b| {
        items[a]
            .top
            .total_cmp(&items[b].top)
            .then(items[a].x0.cmp(&items[b].x0))
    });
    for (k, &a) in order.iter().enumerate() {
        let Some(&b) = order[k + 1..].iter().find(|&&b| {
            one_row(&items[b])
                && (items[b].top - items[a].top).abs() < LEVEL_PIXELS
                && items[b].x0 >= items[a].x1
                && items[b].x0 <= items[a].x1 + LINE_GAP_CELLS
        }) else {
            continue;
        };
        if items[a].code.is_none() {
            // The number, as code is: its spans kept as they are.
            let spans = items[a]
                .wrap
                .take()
                .map(|(spans, _)| spans)
                .unwrap_or_default();
            items[a].code = Some(spans);
        }
        if items[a]
            .code
            .as_ref()
            .is_none_or(|c| c.iter().all(|s| s.text.trim().is_empty()))
        {
            continue;
        }
        // A small control between them (a fold's chevron in the gutter)
        // goes in the row too, where it is.
        let (a0, b0, top) = (items[a].x0, items[b].x0, items[a].top);
        let between = (0..items.len()).find(|&c| {
            items[c].code.is_none()
                && items[c].media.is_none()
                && items[c].x0 >= a0
                && items[c].x1 <= b0 + 1
                && (items[c].top - top).abs() < ch / 2.0
                && items[c].wrap.as_ref().is_some_and(|(spans, first)| {
                    first.is_empty()
                        && spans.iter().all(|s| s.control.is_some())
                        && spans.iter().map(|s| cell_len(&s.text)).sum::<usize>() <= 4
                })
        });
        let mut joined = items[a].code.take().unwrap_or_default();
        let mut at = items[a].x0 + joined.iter().map(|s| cell_len(&s.text)).sum::<usize>();
        if let Some(c) = between {
            joined.push(Span::new(
                " ".repeat(items[c].x0.saturating_sub(at).max(1)),
                "",
            ));
            let mut face = items[c]
                .wrap
                .take()
                .map(|(spans, _)| spans)
                .unwrap_or_default();
            // (Its glyph alone: the gutter has no room for brackets.)
            for span in &mut face {
                let bare = span.text.trim_matches(['[', ']', ' ']).to_string();
                if !bare.is_empty() {
                    span.text = bare;
                }
            }
            at = items[c].x0.max(at + 1) + face.iter().map(|s| cell_len(&s.text)).sum::<usize>();
            joined.extend(face);
            items[c].lines = Vec::new();
            items[c].bottom = items[c].top;
        }
        joined.push(Span::new(" ".repeat(b0.saturating_sub(at).max(1)), ""));
        joined.extend(items[b].code.take().unwrap_or_default());
        items[b].code = Some(joined);
        items[b].x0 = items[a].x0;
        items[b].left = items[a].left;
        items[b].source_x.0 = items[a].source_x.0;
        items[a].lines = Vec::new();
        items[a].bottom = items[a].top;
    }
}

/// A run of code lines one under another, each a little more than a row
/// apart in Chrome (20 pixels to a row's 18), is a row apart: they drifted
/// a row apart every ten lines.
fn code_pitch(items: &mut [Item], ch: f64) {
    let one_row = |item: &Item| {
        item.code.is_some() && item.lines.len() == 1 && item.bottom - item.top <= 1.5 * ch
    };
    let mut runs: Vec<usize> = (0..items.len())
        .filter(|&i| one_row(&items[i]) && !items[i].lines.is_empty())
        .collect();
    runs.sort_by(|&a, &b| items[a].top.total_cmp(&items[b].top));
    // The line above each, by the column its line ends at (a number of
    // two digits starts a cell further left than one of one).
    let mut above: HashMap<usize, usize> = HashMap::new();
    // (Each pair as far apart as Chrome has them, before any moved.)
    let tops: Vec<f64> = items.iter().map(|item| item.top).collect();
    for b in runs {
        let Some(a) = above.insert(items[b].x1, b) else {
            continue;
        };
        let pitch = tops[b] - tops[a];
        if items[a].x0.abs_diff(items[b].x0) <= 2 && pitch > 0.5 * ch && pitch < 1.5 * ch {
            let height = items[b].bottom - items[b].top;
            items[b].top = items[a].top + ch;
            items[b].bottom = items[b].top + height;
            if items[b].anchor.is_some() {
                items[b].anchor = Some(items[b].top);
            }
        }
    }
}

/// A line of text set larger than a cell (a figure, `287.4`, two rows
/// tall on the page) is one row of terminal text: the line right under
/// it at its left edge (its unit, `Mbps`) moves up to it, as close as the
/// page has them, and the rows saved stay under that line. Only that
/// line moves; nothing else on the page does.
fn close_tall_lines(items: &mut [Item], texts: &[(usize, bool, Option<usize>)], cell: (f64, f64)) {
    let (cw, ch) = cell;
    let rows = |px: f64| (px / ch).round();
    // Its text fits its columns: one line when wrapped.
    let one_line = |item: &Item| {
        item.wrap.as_ref().is_some_and(|(spans, first)| {
            let cells: usize = spans.iter().chain(first).map(|s| cell_len(&s.text)).sum();
            cells <= item.x1.saturating_sub(item.x0) && !spans.iter().any(|s| s.text.contains('\n'))
        })
    };
    for (k, &(tall, _, layer)) in texts.iter().enumerate() {
        let item = &items[tall];
        let saved = rows(item.bottom - item.top) - 1.0;
        if saved < 1.0 || item.media.is_some() || !one_line(item) {
            continue;
        }
        let (left, top, bottom) = (item.left, item.top, item.bottom);
        let Some(&(under, _, _)) = texts[k + 1..].first().filter(|&&(n, _, l)| {
            let b = &items[n];
            l == layer
                && (b.left - left).abs() <= cw
                && b.top >= bottom - 0.5
                && b.top - bottom <= 0.6 * ch
        }) else {
            continue;
        };
        items[tall].bottom = top + ch;
        items[under].top -= saved * ch;
        items[under].bottom -= saved * ch;
    }
}

/// Where a one-row indicator's line starts, in CSS pixels: its box's left
/// edge, or, when it is drawn with its label in front (the page's own
/// label, before it on its line, is not text any more), as far left as
/// the label needs, though never left of the page's text. So the bar
/// stays near where the page has it and the label is not indented by
/// the label it replaced.
fn labelled_start(page: &Page, indicator: &crate::model::Indicator, cw: f64) -> f64 {
    let x = indicator.rect.x;
    // (A rating is its stars: it draws no label.)
    if indicator.label.is_empty()
        || indicator.label_in_text
        || indicator.after_text
        || indicator.kind == crate::model::IndicatorKind::Rating
    {
        return x;
    }
    let page_left = page
        .blocks
        .iter()
        .filter(|block| !block.rect.is_empty())
        .map(|block| block.rect.x)
        .fold(f64::INFINITY, f64::min);
    let floor = if page_left.is_finite() {
        page_left.min(x)
    } else {
        x
    };
    (x - (cell_len(&indicator.label) + 1) as f64 * cw).max(floor)
}

fn snap_grid<T>(
    grid: &crate::model::Grid,
    items: &mut [T],
    columns: usize,
    cell: (f64, f64),
    snap: &dyn Fn(f64, f64) -> (usize, usize),
    // The least cells a card has when the grid flows, and the cells a
    // card has when the grid is left as Chrome fitted it.
    (minimum, fits): (usize, usize),
    parts: impl Fn(
        &mut T,
    ) -> (
        &mut f64,
        &mut f64,
        &mut usize,
        &mut usize,
        f64,
        (usize, usize),
    ),
) {
    let (cw, ch) = cell;
    let (g0, g1) = snap(grid.rect.x, grid.rect.right());
    let width = g1.saturating_sub(g0);
    // Chrome's rows of items: by their tops.
    let mut chrome_rows: Vec<Vec<usize>> = Vec::new();
    for (n, item) in grid.items.iter().enumerate() {
        match chrome_rows.last_mut() {
            Some(row) if (grid.items[row[0]].y - item.y).abs() < ch / 2.0 => row.push(n),
            _ => chrome_rows.push(vec![n]),
        }
    }
    let count = chrome_rows.iter().map(Vec::len).max().unwrap_or(0);
    // A row of short one-line pieces (a result's `23M` and `11y ago`,
    // chips) is not cards: snapped to card columns, each would take a row.
    let pieces = grid
        .items
        .iter()
        .all(|r| r.height <= 1.5 * ch && r.width / cw < minimum as f64 / 2.0);
    if count < 2 || width < 2 || columns == 0 || pieces {
        return;
    }
    // A grid Chrome fitted stays as Chrome arranged it: the rule is for
    // cards too narrow to read in cells, never a second opinion on a
    // layout that works. Items of unequal widths are a designed
    // arrangement (a lead story's headline, picture and side column over
    // a twelve-column grid), not cards: equal widths would move the
    // picture under the headline and the side column down the page. And
    // alike cards that each have `fits` cells need nothing.
    let side_by_side: Vec<&crate::engine::Rect> = chrome_rows
        .iter()
        .filter(|row| row.len() > 1)
        .flat_map(|row| row.iter().map(|&n| &grid.items[n]))
        .collect();
    let narrowest = side_by_side
        .iter()
        .map(|r| r.width)
        .fold(f64::MAX, f64::min);
    let widest = side_by_side.iter().map(|r| r.width).fold(0.0, f64::max);
    let alike = widest - narrowest <= (2.0 * cw).max(0.1 * widest);
    // (One that runs past the screen's edge is not fitted: it flows.)
    let in_room = grid.rect.right() <= columns as f64 * cw + 1.0;
    if in_room && (!alike || narrowest / cw >= fits as f64) {
        return;
    }
    let fit = rich_intuituive::layout::adaptive_columns(
        width.min(u16::MAX as usize) as u16,
        minimum as u16,
        1,
        count,
    );
    let cell = (width + 1) / fit - 1;
    let gap = match chrome_rows.as_slice() {
        [a, b, ..] => {
            let bottom = a
                .iter()
                .map(|&n| grid.items[n].bottom())
                .fold(0.0, f64::max);
            (grid.items[b[0]].y - bottom).max(0.0)
        }
        _ => 0.0,
    };
    // Each item's new place: (dy in pixels, first column, end column).
    // The items flow into `fit` columns, but one that spans the grid's
    // width (a demo's header and editor over its buttons and console) is
    // not a card: it keeps a row of its own, as wide as the grid.
    let alone: Vec<bool> = {
        let mut alone = vec![false; grid.items.len()];
        for row in &chrome_rows {
            if let [n] = row.as_slice() {
                alone[*n] = true;
            }
        }
        alone
    };
    let spans = |n: usize| alone[n] && grid.items[n].width >= 0.9 * grid.rect.width;
    let mut places = vec![(0.0, g0, g1); grid.items.len()];
    let mut top = grid.items[0].y;
    // The lowest bottom Chrome gave the items so far: a spanning item, or
    // the run after it, keeps Chrome's gap above it.
    let mut above = top;
    let mut run: Vec<usize> = Vec::new();
    let flow = |run: &mut Vec<usize>, top: &mut f64, places: &mut [(f64, usize, usize)]| {
        for (k, row) in run.chunks(fit).enumerate() {
            if k > 0 {
                *top += gap;
            }
            let height = row
                .iter()
                .map(|&n| grid.items[n].height)
                .fold(0.0, f64::max);
            for (col, &n) in row.iter().enumerate() {
                let x0 = g0 + col * (cell + 1);
                places[n] = (*top - grid.items[n].y, x0, (x0 + cell).min(g1));
            }
            *top += height;
        }
        run.clear();
    };
    for (n, rect) in grid.items.iter().enumerate() {
        if spans(n) {
            flow(&mut run, &mut top, &mut places);
            top += (rect.y - above).max(0.0);
            places[n] = (top - rect.y, g0, g1);
            top += rect.height;
        } else {
            if run.is_empty() {
                top += (rect.y - above).max(0.0);
            }
            run.push(n);
        }
        above = above.max(rect.bottom());
    }
    flow(&mut run, &mut top, &mut places);
    let old_bottom = grid.items.iter().map(|r| r.bottom()).fold(0.0, f64::max);
    let grown = ((top - old_bottom) / ch).round() * ch;
    for item in items.iter_mut() {
        let (item_top, item_bottom, x0, x1, left, source_x) = parts(item);
        let inside = grid.items.iter().position(|r| {
            *item_top >= r.y - 0.5
                && *item_top < r.bottom()
                && left >= r.x - 0.5
                && left < r.right()
        });
        if let Some(n) = inside {
            let (dy, n0, n1) = places[n];
            let o0 = (grid.items[n].x / cw).round().max(0.0) as usize;
            let o1 = (grid.items[n].right() / cw).round().max(0.0) as usize;
            let dy = (dy / ch).round() * ch;
            *item_top += dy;
            *item_bottom += dy;
            // Its place in the item, scaled to the item's new width: an
            // item that narrows keeps what is at its right inside it
            // (Wikipedia's account links, MDN's "Learn more"), rather than
            // each box clamped to the item's last column, one letter wide.
            let (old, new) = (o1.saturating_sub(o0).max(1), n1.saturating_sub(n0).max(1));
            let scale = |x: usize| {
                n0 + (x.saturating_sub(o0).saturating_mul(new))
                    .div_ceil(old)
                    .min(new)
            };
            let scale = |x: usize| {
                if new >= old {
                    n0.saturating_add(x.saturating_sub(o0))
                } else {
                    scale(x)
                }
            };
            let start = scale(source_x.0).min(n1.saturating_sub(1));
            let end = scale(source_x.1).clamp(start + 1, n1.max(start + 1));
            *x0 = start;
            *x1 = end;
        } else if *item_top >= old_bottom - 0.5 && *x0 < g1 && g0 < *x1 && grown != 0.0 {
            *item_top += grown;
            *item_bottom += grown;
        }
    }
}

/// A code sample's lines are consecutive rows, each line's number on its
/// line. A box of several lines (an editor) draws its lines a row apart,
/// whatever their pitch in pixels (22 on a page whose row is 18); the
/// one-row boxes right beside it on its left that Chrome set at one even
/// pitch along it (its line numbers) were placed by their pixels, drifted
/// off their lines, and could be moved under a box in another column.
/// They become part of the lines they were beside: the first before the
/// line it was level with, each after it before the next line, and the
/// box starts where the gutter did.
fn gutter_rows(items: &mut [Item], page: &Page, ch: f64) {
    /// A gutter starts at most this many cells left of its lines.
    const GUTTER_CELLS: usize = 8;
    let text = |item: &Item| -> String {
        match &item.wrap {
            Some((spans, _)) => spans.iter().map(|s| s.text.as_str()).collect(),
            None => item.lines.first().map(Line::plain).unwrap_or_default(),
        }
    };
    for c in 0..items.len() {
        let Some((index, _, _)) = items[c].editor else {
            continue;
        };
        let (top, bottom, x0) = (items[c].top, items[c].bottom, items[c].x0);
        let mut beside: Vec<usize> = (0..items.len())
            .filter(|&g| {
                let item = &items[g];
                g != c
                    // (A text not wrapped yet has no line: its box is a row.)
                    && item.lines.len() <= 1
                    && item.media.is_none()
                    && item.editor.is_none()
                    && item.log.is_none()
                    && item.x1 <= x0
                    // Right beside it, not a column further left.
                    && item.x0 + GUTTER_CELLS >= x0
                    && item.top >= top - ch
                    && item.top < bottom
                    && item.bottom - item.top <= 1.5 * ch
                    && !text(item).trim().is_empty()
            })
            .collect();
        if beside.len() < 2 {
            continue;
        }
        beside.sort_by(|&a, &b| items[a].top.total_cmp(&items[b].top));
        let first = items[beside[0]].top;
        let pitch = (items[beside[beside.len() - 1]].top - first) / (beside.len() - 1) as f64;
        let even = beside
            .windows(2)
            .all(|w| (items[w[1]].top - items[w[0]].top - pitch).abs() <= 1.0);
        let level = ((first - top) / pitch.max(1.0)).round().max(0.0) as usize;
        let rows = page.controls[index]
            .value
            .as_deref()
            .map_or(0, |v| v.split('\n').count());
        if !even
            || pitch <= 0.5 * ch
            || pitch >= 2.5 * ch
            || level.saturating_add(beside.len()) > rows + 1
        {
            continue;
        }
        let start = beside.iter().map(|&g| items[g].x0).min().unwrap_or(x0);
        let mut gutter = vec![" ".repeat(x0 - start); level];
        for &g in &beside {
            let label = format!(
                "{}{}",
                " ".repeat(items[g].x0 - start),
                text(&items[g]).trim()
            );
            let pad = (x0 - start).saturating_sub(cell_len(&label)).max(1);
            gutter.push(format!("{label}{}", " ".repeat(pad)));
            // Its text is in the line now: nothing of it is left to place.
            items[g].wrap = None;
            items[g].lines.clear();
            items[g].one_line = false;
        }
        let cells = gutter.iter().map(|g| cell_len(g)).max().unwrap_or(0);
        for label in &mut gutter {
            let pad = cells - cell_len(label);
            label.push_str(&" ".repeat(pad));
        }
        let left = beside
            .iter()
            .map(|&g| items[g].left)
            .fold(items[c].left, f64::min);
        let item = &mut items[c];
        item.x0 = start;
        item.source_x.0 = item.source_x.0.min(start);
        item.left = left;
        if let Some((index, first, _)) = item.editor.take() {
            item.lines = editor_lines(
                &page.controls[index],
                index,
                &first,
                item.x1 - start,
                &gutter,
            );
            item.editor = Some((index, first, gutter));
        }
    }
}

/// The fewest cells `item` needs: its whole face when that is never
/// split ([`Item::whole`]), else its longest word ([`min_content`]).
fn min_cells(item: &Item, first: &[Span], spans: &[Span]) -> usize {
    if item.whole || item.run {
        first.iter().chain(spans).map(|s| cell_len(&s.text)).sum()
    } else {
        min_content(first, spans)
    }
}

/// A box's min-content width in cells: its longest word, the first one
/// with the first line's prefix (a hint label, a list marker).
fn min_content(first: &[Span], spans: &[Span]) -> usize {
    let text: String = spans.iter().map(|s| s.text.as_str()).collect();
    let prefix: usize = first.iter().map(|s| cell_len(&s.text)).sum();
    let mut words = text.split_whitespace().map(cell_len);
    let lead = prefix + words.next().unwrap_or(0);
    words.fold(lead, usize::max)
}

/// Labels for `count` link hints: home-row letters, all the same length.
pub fn hint_labels(count: usize) -> Vec<String> {
    const KEYS: &[char] = &[
        'a', 's', 'd', 'f', 'g', 'h', 'j', 'k', 'l', 'e', 'w', 'r', 'u', 'i', 'o',
    ];
    let mut length = 1;
    while KEYS.len().pow(length as u32) < count {
        length += 1;
    }
    (0..count)
        .map(|mut n| {
            let mut label = vec![' '; length];
            for slot in label.iter_mut().rev() {
                *slot = KEYS[n % KEYS.len()];
                n /= KEYS.len();
            }
            label.into_iter().collect()
        })
        .collect()
}

/// Where a click lands in a media box `width` by `height` CSS pixels drawn
/// in `cols` by `rows` cells: `at` is the pointer in fractional cells from
/// the drawing's top left (a terminal reporting pixels gives the fraction,
/// one reporting cells the cell's centre; see
/// [`Mouse::precise`](rich_intuituive::interact::Mouse::precise)). In CSS
/// pixels from the box's top left, kept inside it (#819).
pub fn point_in(width: f64, height: f64, cols: usize, rows: usize, at: (f32, f32)) -> (f64, f64) {
    let along = |at: f32, cells: usize, size: f64| {
        if cells == 0 || size <= 0.0 {
            return 0.0;
        }
        (f64::from(at) / cells as f64).clamp(0.0, 1.0) * size
    };
    inside(
        0.0,
        0.0,
        width,
        height,
        along(at.0, cols, width),
        along(at.1, rows, height),
    )
}

/// `left + x`, `top + y` kept inside the box from `left`, `top` to
/// `right`, `bottom` (half a pixel in from its edges, so a click on the
/// last pixel is still the box's).
pub fn inside(left: f64, top: f64, right: f64, bottom: f64, x: f64, y: f64) -> (f64, f64) {
    let keep = |from: f64, to: f64, at: f64| {
        if to - from < 1.0 {
            return (from + to) / 2.0;
        }
        (from + at).clamp(from + 0.5, to - 0.5)
    };
    (keep(left, right, x), keep(top, bottom, y))
}

/// Cell rectangle overlap, including rows shared by adjacent boxes.
pub(crate) fn rectangles_overlap(a: Region, b: Region) -> bool {
    a.row < b.row + b.rows
        && b.row < a.row + a.rows
        && a.column < b.column + b.cols
        && b.column < a.column + a.cols
}

#[cfg(test)]
mod tests {
    use super::*;

    fn log_fixture() -> Page {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/snapshots/stream-with-log.json");
        crate::model::build(
            &crate::testing::snapshot_file(&path).unwrap(),
            &mut crate::model::Revisions::new(),
        )
    }
    #[test]
    fn fixed_log_wraps_only_entries_contributing_visible_rows() {
        let page = log_fixture();
        let mut log = page.logs[0].clone();
        log.entries = (0..100)
            .map(|key| crate::model::Entry {
                key,
                runs: vec![Run::plain("x")],
            })
            .collect();
        let mut marks = Marks::default();
        for state in [
            LogScroll::Follow,
            LogScroll::Paused(50),
            LogScroll::Paused(999),
        ] {
            marks.logs.insert(log.node, state);
            TEST_LOG_ENTRY_WRAPS.with(|n| n.set(0));
            assert_eq!(log_lines(&log, 20, 3, &page, &marks).len(), 3);
            assert_eq!(TEST_LOG_ENTRY_WRAPS.with(|n| n.get()), 3);
        }
        marks.adapt = Adapt::none();
        log.first_shown = Some(80);
        TEST_LOG_ENTRY_WRAPS.with(|n| n.set(0));
        log_lines(&log, 20, 3, &page, &marks);
        assert_eq!(TEST_LOG_ENTRY_WRAPS.with(|n| n.get()), 3);
        TEST_LOG_ENTRY_WRAPS.with(|n| n.set(0));
        assert!(log_lines(&log, 20, 0, &page, &marks).is_empty());
        assert_eq!(TEST_LOG_ENTRY_WRAPS.with(|n| n.get()), 0);
    }
    #[test]
    fn a_log_paused_near_its_start_keeps_its_rows_full() {
        // #892: paused on an early entry, the rows below it are the
        // entries after it, not blank.
        let page = log_fixture();
        let mut log = page.logs[0].clone();
        log.entries = (0..30)
            .map(|key| crate::model::Entry {
                key,
                runs: vec![Run::plain(format!("message {key}"))],
            })
            .collect();
        let mut marks = Marks::default();
        marks.logs.insert(log.node, LogScroll::Paused(1));
        let lines: Vec<String> = log_lines(&log, 20, 4, &page, &marks)
            .iter()
            .map(Line::plain)
            .collect();
        assert_eq!(lines, ["message 0", "message 1", "message 2", "message 3"]);
    }
    #[test]
    fn a_paused_log_holds_its_lines_when_the_page_makes_them_again() {
        // #892: paused on a chat, its list rendered anew (new nodes, new
        // keys) with more lines below and its oldest dropped: the same
        // lines show, and the pause sits on the entry of the same words
        // whose lines before it match, not the first of equal words.
        let page = log_fixture();
        let entries = |keys: std::ops::Range<u64>, words: &[&str]| -> Vec<crate::model::Entry> {
            keys.zip(words)
                .map(|(key, w)| crate::model::Entry {
                    key,
                    runs: vec![Run::plain(*w)],
                })
                .collect()
        };
        let mut before = page.logs[0].clone();
        let said = [
            "ada: gg", "bea: hi", "ada: gg", "cy: wow", "ada: gg", "bea: ok",
        ];
        before.entries = entries(0..6, &said);
        let paused = LogScroll::Paused(4);
        let mut marks = Marks::default();
        marks.logs.insert(before.node, paused);
        let shown = |log: &Log, marks: &Marks| -> Vec<String> {
            log_lines(log, 20, 3, &page, marks)
                .iter()
                .map(Line::plain)
                .collect()
        };
        let held = shown(&before, &marks);
        assert_eq!(held, ["ada: gg", "cy: wow", "ada: gg"]);
        let mut after = before.clone();
        after.entries = entries(
            100..107,
            &[&said[1..], &["dee: new", "eve: newer"]].concat(),
        );
        // As it was: the key is gone, and the log shows from its start.
        assert_ne!(shown(&after, &marks), held);
        let now = hold_log(&before, &after, paused);
        assert_eq!(now, LogScroll::Paused(103));
        marks.logs.insert(after.node, now);
        assert_eq!(shown(&after, &marks), held);
        // Following, or paused on an entry still there, is left as it is.
        assert_eq!(
            hold_log(&before, &after, LogScroll::Follow),
            LogScroll::Follow
        );
        assert_eq!(hold_log(&after, &after, now), now);
        // Words no longer anywhere: nothing to hold on to.
        let mut gone = after.clone();
        gone.entries.truncate(1);
        assert_eq!(hold_log(&before, &gone, paused), paused);
    }
    #[test]
    fn bounded_log_lines_match_full_wrapping_with_inline_styles_and_unicode() {
        let page = log_fixture();
        let mut log = page.logs[0].clone();
        let template = log
            .entries
            .iter()
            .find(|e| e.runs.iter().any(|r| r.picture.is_some()))
            .unwrap()
            .clone();
        log.entries = (0..60)
            .map(|key| {
                let mut e = template.clone();
                e.key = key;
                let mut run = Run::plain(format!(
                    "row {key} 界 e\u{301} 👩\u{200d}💻\nlongwordabcdefghijklmnopqrstuvwxyz "
                ));
                run.bold = true;
                run.control = Some(0);
                e.runs.insert(0, run);
                e
            })
            .collect();
        for width in [1, 8, 40] {
            for rows in [0, 1, 5, 18] {
                for first in [None, Some(10), Some(999)] {
                    for state in [
                        LogScroll::Follow,
                        LogScroll::Paused(30),
                        LogScroll::Paused(999),
                    ] {
                        for adapted in [false, true] {
                            log.first_shown = first;
                            let mut marks = Marks::default();
                            if !adapted {
                                marks.adapt = Adapt::none();
                            }
                            marks.logs.insert(log.node, state);
                            marks.hints.insert(0, "ab".into());
                            assert_eq!(
                                log_lines(&log, width, rows, &page, &marks),
                                all_entry_log_reference(&log, width, rows, &page, &marks),
                                "{width}/{rows}/{first:?}/{state:?}/{adapted}"
                            );
                        }
                    }
                }
            }
        }
    }
    fn all_entry_log_reference(
        log: &Log,
        width: usize,
        rows: usize,
        page: &Page,
        marks: &Marks,
    ) -> Vec<Line> {
        let mut lines = Vec::new();
        // Each entry's first line.
        let mut starts = Vec::with_capacity(log.entries.len());
        for entry in &log.entries {
            starts.push(lines.len());
            lines.extend(wrap(&spans(&entry.runs, "", page, marks), width, &[], &[]));
        }
        let line_of = |key: u64| log.entries.iter().position(|e| e.key == key);
        let (start, end) = if marks.adapt.on(Rule::LiveTail) {
            let end = match marks.logs.get(&log.node).copied().unwrap_or_default() {
                LogScroll::Follow => lines.len(),
                LogScroll::Paused(key) => match line_of(key) {
                    Some(n) => starts.get(n + 1).copied().unwrap_or(lines.len()),
                    None => rows.min(lines.len()),
                },
            };
            let end = if lines.len() >= rows {
                end.max(rows)
            } else {
                end
            };
            (end.saturating_sub(rows), end)
        } else {
            let start = log.first_shown.and_then(line_of).map_or(0, |n| starts[n]);
            (start, (start + rows).min(lines.len()))
        };
        let mut out: Vec<Line> = lines[start..end].to_vec();
        out.resize(rows, Line::default());
        out
    }

    fn s(text: &str) -> Span {
        Span::new(text, "")
    }

    #[test]
    fn words_wrap_and_long_words_break() {
        let lines = wrap(&[s("the quick brown fox")], 10, &[], &[]);
        assert_eq!(
            lines.iter().map(Line::plain).collect::<Vec<_>>(),
            ["the quick", "brown fox"]
        );
        let lines = wrap(&[s("abcdefghijkl")], 5, &[], &[]);
        assert_eq!(
            lines.iter().map(Line::plain).collect::<Vec<_>>(),
            ["abcde", "fghij", "kl"]
        );
        let lines = wrap(&[s("a\nb")], 10, &[s("> ")], &[s("  ")]);
        assert_eq!(
            lines.iter().map(Line::plain).collect::<Vec<_>>(),
            ["> a", "  b"]
        );
    }

    #[test]
    fn a_match_after_wide_characters_is_highlighted_where_it_is() {
        // A code block's gutter (three bytes, one char) before the match:
        // char offsets taken as bytes cut inside it and panicked.
        let lines = [
            Line {
                spans: vec![Span::new("é", "")],
            },
            Line {
                spans: vec![Span::new(" │ ", "dim"), Span::new("const numbers", "")],
            },
        ];
        let marks = Marks {
            find: Some("numbers".into()),
            ..Marks::default()
        };
        let text = to_text(&lines, &marks, 0);
        let span = text.spans().last().unwrap();
        assert_eq!(&text.plain()[span.start..span.end], "numbers");
    }

    #[test]
    fn text_moved_off_the_page_for_screen_readers_is_not_drawn() {
        // Wikipedia's reference back-links sit 100,000 pixels above the
        // page; they were drawn on its first rows.
        use crate::engine::Rect;
        use crate::model::{Block, Page, Run};
        let block = |text: &str, rect: Rect| Block {
            kind: BlockKind::Paragraph,
            runs: vec![Run::plain(text)],
            quote: 0,
            rect,
            frame: rect,
            node: 1,
            region: None,
            stack: Default::default(),
        };
        let page = Page {
            blocks: vec![
                block("Jump up to:", Rect::new(87.0, -99_829.0, 12.0, 203.0)),
                block("The article", Rect::new(8.0, 40.0, 200.0, 18.0)),
            ],
            ..Page::default()
        };
        let lines: Vec<String> = projection(&page, 80, (8.0, 18.0), &Marks::default())
            .iter()
            .map(Line::plain)
            .collect();
        assert!(!lines.iter().any(|l| l.contains("Jump up")), "{lines:#?}");
        assert!(
            lines.iter().any(|l| l.contains("The article")),
            "{lines:#?}"
        );
    }

    #[test]
    fn a_box_of_absurd_height_does_not_overflow() {
        // The nightly fuzzer (run 50754669061): a box whose height is
        // past what a `usize` holds saturated its row count to
        // `usize::MAX`, and the rows a button's label may add to it
        // overflowed.
        use crate::engine::Rect;
        use crate::model::{Block, Page, Run};
        for height in [1e300, f64::MAX, f64::INFINITY] {
            let rect = Rect::new(8.0, 40.0, 200.0, height);
            let page = Page {
                blocks: vec![Block {
                    kind: BlockKind::Paragraph,
                    runs: vec![Run::plain("A tall box")],
                    quote: 0,
                    rect,
                    frame: rect,
                    node: 1,
                    region: None,
                    stack: Default::default(),
                }],
                ..Page::default()
            };
            let lines = projection(&page, 80, (8.0, 18.0), &Marks::default());
            assert!(
                lines.iter().any(|l| l.plain().contains("A tall box")),
                "{height}"
            );
        }
    }

    #[test]
    fn find_matches_without_case() {
        assert_eq!(matches("Glow and GLOW", "glow"), [(0, 4), (9, 4)]);
        assert!(matches("abc", "").is_empty());
    }

    #[test]
    fn hint_labels_are_unique_and_even() {
        let labels = hint_labels(40);
        assert_eq!(labels.len(), 40);
        assert!(labels.iter().all(|l| l.len() == 2));
        let unique: std::collections::HashSet<_> = labels.iter().collect();
        assert_eq!(unique.len(), 40);
        assert_eq!(hint_labels(3), ["a", "s", "d"]);
    }

    #[test]
    fn a_click_lands_where_the_pointer_was_in_the_box() {
        // A 300 by 150 canvas drawn in 30 by 8 cells.
        assert_eq!(point_in(300.0, 150.0, 30, 8, (15.0, 4.0)), (150.0, 75.0));
        // A cell's centre: column 2, row 0.
        assert_eq!(point_in(300.0, 150.0, 30, 8, (2.5, 0.5)), (25.0, 9.375));
        // Outside the drawing: kept half a pixel inside the box.
        assert_eq!(point_in(300.0, 150.0, 30, 8, (31.0, -1.0)), (299.5, 0.5));
        // An empty drawing or box: its middle, or its corner.
        assert_eq!(point_in(300.0, 150.0, 0, 0, (3.0, 3.0)), (0.5, 0.5));
        assert_eq!(point_in(0.0, 0.0, 30, 8, (3.0, 3.0)), (0.0, 0.0));
        assert_eq!(inside(10.0, 20.0, 110.0, 70.0, 50.0, 25.0), (60.0, 45.0));
    }
}
