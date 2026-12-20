//! Markdown that streams in: [`markdown`], a node over a signal holding
//! the document, and [`MarkdownStream`], a handle any thread appends to.
//!
//! The document is kept as blocks, each a node of its own: the runs of
//! lines between blank lines, outside fenced code (a line that starts with
//! whitespace after a blank line stays with the block above, so a list
//! item's second paragraph is not cut off from its list). Each block is
//! rs-rich's [`Markdown`](rich::markdown::Markdown) port, rendered on its
//! own at the node's width and kept until its source or the width changes.
//! When the document grows, it is split again only from the last block,
//! which is the only one whose source can have changed: the blocks above
//! it neither render nor draw again. A fence still open draws as code, as
//! CommonMark reads it, so the text does not jump when it closes.
//!
//! A list whose items are separated by blank lines (a loose list) is one
//! block, so it draws as one list. A reference-style link (`[text][ref]`)
//! whose definition (`[ref]: url`) is in another block is resolved: every
//! block that may use one renders with the document's definitions.

use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use rich::{Console, Segment, Style};
use rich_interact::{Button as MouseButton, KeyCode, MouseKind};

use crate::app::Ctx;
use crate::node::{Axis, Node};
use crate::reactive::{Proxy, Runtime, Signal, signal};
use crate::screen::Rect;
use crate::widget::{Canvas, DrawCx, EventCx, MeasureCx, Used, Widget, WidgetEvent};

type OnLink = Box<dyn FnMut(&str, &mut Ctx)>;

/// Told each block's first row (from the node's top) as it is laid out.
type OnRows = Box<dyn FnMut(&[u16])>;

/// What each block's source passes through before it renders.
type SourceFilter = Box<dyn Fn(&str) -> String>;

/// A block's rendered lines.
type Lines = Rc<Vec<Vec<Segment>>>;

/// What every block of a [`markdown`] node shares: its options.
#[derive(Default)]
struct Shared {
    code_theme: RefCell<Option<String>>,
    /// The document's link reference definitions (`[ref]: url`), one a
    /// line, which every block that may use one renders with.
    definitions: RefCell<String>,
    on_link: RefCell<Option<OnLink>>,
    on_rows: RefCell<Option<OnRows>>,
    filter: RefCell<Option<SourceFilter>>,
}

/// Markdown `doc` holds (CommonMark, as rs-rich's
/// [`Markdown`](rich::markdown::Markdown) reads it), drawn at the node's
/// width and as tall as it needs: headings, paragraphs, lists, quotes,
/// tables and fenced code, highlighted. Kept as blocks, so a document that
/// grows at its end (an answer streaming in, through a
/// [`MarkdownStream`]) renders and draws again only its last block. A
/// block with links takes the focus: Tab and Shift+Tab go through its
/// links (then on), the focused link is drawn reversed, and Enter or a
/// click on one calls [`on_link`](Node::on_link) with its URL.
///
/// ```
/// use intuituive::prelude::*;
/// use intuituive::markdown;
///
/// let app = App::new(|| {
///     let doc = signal("# Plan\n\nFirst **this**, then".to_string());
///     markdown(doc).on_key("a", move |_| doc.update(|d| d.push_str(" that.")))
/// });
/// let mut driver = app.driver(30, 6);
/// driver.press("a");
/// let screen = driver.screen().plain().join("\n");
/// assert!(screen.contains("Plan"));
/// assert!(screen.contains("First this, then that."));
/// ```
pub fn markdown(doc: Signal<String>) -> Node {
    Node::from_widget(
        Box::new(MarkdownView {
            doc,
            shared: Rc::new(Shared::default()),
            seen: String::new(),
            blocks: Vec::new(),
            sources: Vec::new(),
            children: Vec::new(),
        }),
        "markdown",
    )
    .auto()
}

/// A [`markdown`] node's options. On any other node they do nothing.
impl Node {
    /// On a [`markdown`] node: call `on_link` with a link's URL when Enter
    /// or a click picks it.
    pub fn on_link(self, on_link: impl FnMut(&str, &mut Ctx) + 'static) -> Node {
        self.widget_mut(|view: &mut MarkdownView| {
            *view.shared.on_link.borrow_mut() = Some(Box::new(on_link));
        });
        self
    }

    /// On a [`markdown`] node: call `on_rows` with each block's first row,
    /// counted from the node's top, each time it is laid out (the
    /// [`markdown_viewer`](crate::markdown_viewer) finds its headings so).
    pub(crate) fn on_block_rows(self, on_rows: impl FnMut(&[u16]) + 'static) -> Node {
        self.widget_mut(|view: &mut MarkdownView| {
            *view.shared.on_rows.borrow_mut() = Some(Box::new(on_rows));
        });
        self
    }

    /// On a [`markdown`] node: pass each block's source through `filter`
    /// before it renders (with the document's reference definitions when
    /// the block may use one), so a block renders as `filter` rewrites it:
    /// a policy on links, say. Called again only when a block's source
    /// changes, so only the last block of a growing document is filtered
    /// again.
    ///
    /// ```
    /// use intuituive::prelude::*;
    /// use intuituive::markdown;
    ///
    /// let app = App::new(|| {
    ///     let doc = signal("Say *hello*.".to_string());
    ///     markdown(doc).source_filter(|source| source.replace("hello", "goodbye"))
    /// });
    /// let mut driver = app.driver(30, 3);
    /// driver.settle();
    /// assert!(driver.screen().plain()[0].contains("Say goodbye."));
    /// ```
    pub fn source_filter(self, filter: impl Fn(&str) -> String + 'static) -> Node {
        self.widget_mut(|view: &mut MarkdownView| {
            *view.shared.filter.borrow_mut() = Some(Box::new(filter));
        });
        self
    }

    /// On a [`markdown`] node: highlight fenced code with `theme` (the
    /// console's code highlighter's names: syntect's, and `ansi_dark` and
    /// `ansi_light`).
    pub fn code_theme(self, theme: &str) -> Node {
        self.widget_mut(|view: &mut MarkdownView| {
            *view.shared.code_theme.borrow_mut() = Some(theme.to_string());
        });
        self
    }
}

/// The widget behind [`markdown`].
struct MarkdownView {
    doc: Signal<String>,
    shared: Rc<Shared>,
    /// The document as last split, and its blocks' byte ranges.
    seen: String,
    blocks: Vec<Range<usize>>,
    /// Each block's source, read by its node, and the nodes.
    sources: Vec<Signal<String>>,
    children: Vec<Node>,
}

/// Whether a line opens or closes a fence: its character and length.
fn fence(line: &str) -> Option<(char, usize)> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let c = rest.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = rest.chars().take_while(|x| *x == c).count();
    (n >= 3).then_some((c, n))
}

/// A list item's marker, if `line` opens one: the bullet (`-`, `*`, `+`),
/// or the delimiter after an ordered item's number (`.`, `)`). Items of one
/// list have the same marker.
fn list_marker(line: &str) -> Option<char> {
    let indent = line.len() - line.trim_start_matches(' ').len();
    if indent > 3 {
        return None;
    }
    let rest = &line[indent..];
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    let (marker, after) = if digits > 0 && digits <= 9 {
        let c = rest[digits..].chars().next()?;
        (c, &rest[digits + 1..])
    } else {
        let c = rest.chars().next()?;
        (c, &rest[1..])
    };
    let kind = if digits > 0 {
        ['.', ')'].contains(&marker)
    } else {
        ['-', '*', '+'].contains(&marker)
    };
    // A marker is followed by a space or ends the line; `---` and `* * *`
    // are breaks, not items.
    let spaced = after.is_empty() || after.starts_with([' ', '\t']);
    let rule = digits == 0 && {
        let t: String = rest.chars().filter(|c| !c.is_whitespace()).collect();
        t.len() >= 3 && t.chars().all(|c| c == marker)
    };
    (kind && spaced && !rule).then_some(marker)
}

/// The link reference definitions in `text` (`[ref]: url`, outside
/// fences), one a line.
fn definitions(text: &str) -> String {
    let mut out = String::new();
    let mut open: Option<(char, usize)> = None;
    for line in text.lines() {
        if let Some((c, n)) = open {
            if fence(line).is_some_and(|(fc, fnn)| fc == c && fnn >= n) {
                open = None;
            }
            continue;
        }
        if let Some(f) = fence(line) {
            open = Some(f);
            continue;
        }
        let t = line.trim_start();
        if line.len() - t.len() <= 3
            && t.starts_with('[')
            && !t.starts_with("[^")
            && let Some(close) = t.find("]:")
            && close > 1
            && !t[close + 2..].trim().is_empty()
        {
            out.push_str(t);
            out.push('\n');
        }
    }
    out
}

/// The blocks of `text` from byte `from` (a line's start): the runs of
/// lines between blank lines, outside fences, each without its last line
/// break. A list's next item after a blank line (a loose list) stays in
/// the list's block.
pub(crate) fn split_blocks(text: &str, from: usize) -> Vec<Range<usize>> {
    let mut blocks: Vec<Range<usize>> = Vec::new();
    let mut open: Option<(char, usize)> = None;
    let mut current: Option<Range<usize>> = None;
    // The marker of the list the current block is, if it is one.
    let mut list: Option<char> = None;
    let mut blank = false;
    let mut at = from;
    for line in text[from..].split_inclusive('\n') {
        let start = at;
        at += line.len();
        let content = line.trim_end_matches(['\n', '\r']);
        let end = start + content.len();
        if let Some((c, n)) = open {
            if fence(content).is_some_and(|(fc, fnn)| fc == c && fnn >= n)
                && content.trim_start().trim_start_matches(c).trim().is_empty()
            {
                open = None;
            }
            if let Some(block) = &mut current {
                block.end = end;
            }
            continue;
        }
        if content.trim().is_empty() {
            blank = true;
            continue;
        }
        // After a blank line, a line that starts with whitespace stays with
        // the block above (a list item's next paragraph); any other starts
        // a block.
        let continues = !blank
            || content.starts_with([' ', '\t'])
            || list.is_some() && list_marker(content) == list;
        match &mut current {
            Some(block) if continues => block.end = end,
            _ => {
                if let Some(done) = current.take() {
                    blocks.push(done);
                }
                current = Some(start..end);
                list = list_marker(content);
            }
        }
        blank = false;
        open = fence(content);
    }
    blocks.extend(current);
    blocks
}

impl MarkdownView {
    /// Bring the blocks in line with the document: split it again from
    /// the last block when it only grew there, else whole; set the sources
    /// that changed, and make nodes for new blocks.
    fn reconcile(&mut self) {
        let doc = self.doc;
        doc.with(|text| {
            if *text == self.seen {
                return;
            }
            let last = self.blocks.last().map_or(0, |b| b.start);
            let grew = text.len() >= self.seen.len()
                && text.as_bytes()[..last] == self.seen.as_bytes()[..last];
            let keep = if grew {
                self.blocks.len().saturating_sub(1)
            } else {
                0
            };
            // Only a document that grew keeps a block's offset: the last
            // block's start, which `last` is. Anything else splits whole,
            // from 0 (the old first block may start later, past blank lines).
            let from = if grew { last } else { 0 };
            self.blocks.truncate(keep);
            self.blocks.extend(split_blocks(text, from));
            self.seen.clear();
            self.seen.push_str(text);
            *self.shared.definitions.borrow_mut() = definitions(text);
        });
        let defined = !self.shared.definitions.borrow().is_empty();
        let runtime = Runtime::current();
        let text = &self.seen;
        for (i, range) in self.blocks.iter().enumerate() {
            let source = &text[range.clone()];
            match self.sources.get(i) {
                Some(signal) => {
                    // A block that gains or loses its links (its source
                    // changed, or definitions came in elsewhere) takes the
                    // focus or stops: made again.
                    let links = has_links(source, defined);
                    if links != self.children[i].focusable {
                        let fresh = signal_of(source);
                        let node = runtime.untracked(|| block(fresh, self.shared.clone()));
                        std::mem::replace(&mut self.children[i], node).forget(&runtime);
                        self.sources[i] = fresh;
                    } else if signal.with_untracked(|s| s != source) {
                        let source = source.to_string();
                        runtime.untracked(|| signal.set(source));
                    }
                }
                None => {
                    let fresh = signal_of(source);
                    self.sources.push(fresh);
                    let node = runtime.untracked(|| block(fresh, self.shared.clone()));
                    self.children.push(node);
                }
            }
        }
        for node in self.children.drain(self.blocks.len()..) {
            node.forget(&runtime);
        }
        self.sources.truncate(self.blocks.len());
    }
}

fn signal_of(source: &str) -> Signal<String> {
    Runtime::current().untracked(|| signal(source.to_string()))
}

/// Whether a block's source may hold a link: it then takes the focus. With
/// reference definitions in the document, any bracket may be one.
fn has_links(source: &str, defined: bool) -> bool {
    source.contains("](")
        || source.contains("<http")
        || source.contains("]: ")
        || defined && source.contains(']')
}

/// What a block renders: its source, and the document's reference
/// definitions when it may use one.
fn rendered_source(source: &str, definitions: &str) -> String {
    if definitions.is_empty() || !source.contains(']') {
        return source.to_string();
    }
    format!("{source}\n\n{definitions}")
}

fn block(source: Signal<String>, shared: Rc<Shared>) -> Node {
    let defined = !shared.definitions.borrow().is_empty();
    let links = has_links(&source.get_untracked(), defined);
    let node = Node::from_widget(
        Box::new(Block {
            source,
            shared,
            cache: None,
            links: Vec::new(),
            selected: 0,
        }),
        "markdown block",
    )
    .auto();
    if links { node.focusable() } else { node }
}

impl Widget for MarkdownView {
    fn name(&self) -> &'static str {
        "markdown"
    }

    fn describe(&self) -> Option<String> {
        Some(format!("{} blocks", self.children.len()))
    }

    fn children(&self) -> &[Node] {
        &self.children
    }

    fn measure(&mut self, cx: &MeasureCx, axis: Axis, width: u16, height: u16) -> u16 {
        self.reconcile();
        let sizes = self
            .children
            .iter()
            .map(|child| cx.measure(child, axis, width, height));
        match axis {
            Axis::Vertical => {
                let rows: u32 = sizes.map(u32::from).sum();
                let gaps = self.children.len().saturating_sub(1) as u32;
                (rows + gaps).min(u16::MAX as u32) as u16
            }
            Axis::Horizontal => sizes.max().unwrap_or(0),
        }
    }

    fn layout(&mut self, cx: &MeasureCx, rect: Rect) -> Vec<Rect> {
        self.reconcile();
        let mut y = rect.y as u32;
        let bottom = rect.bottom() as u32;
        let mut starts = Vec::with_capacity(self.children.len());
        let areas = self
            .children
            .iter()
            .map(|child| {
                starts.push((y - rect.y as u32).min(u16::MAX as u32) as u16);
                if y >= bottom {
                    return Rect::default();
                }
                let rows = cx.measure(child, Axis::Vertical, rect.width, 0) as u32;
                let rows = rows.min(bottom - y);
                let area = Rect::new(rect.x, y as u16, rect.width, rows as u16);
                y += rows + 1;
                area
            })
            .collect();
        if let Some(on_rows) = self.shared.on_rows.borrow_mut().as_mut() {
            on_rows(&starts);
        }
        areas
    }

    fn draw(&mut self, _cx: &mut DrawCx, _canvas: &mut Canvas) {}

    fn retained(&self) -> bool {
        true
    }
}

/// A link in a block's rendered lines: its row, columns and URL.
#[derive(Clone, Debug, PartialEq)]
struct Link {
    row: u16,
    columns: Range<u16>,
    url: String,
}

/// One block of a [`markdown`] node.
struct Block {
    source: Signal<String>,
    shared: Rc<Shared>,
    /// The width and source last rendered, and the lines.
    cache: Option<(u16, String, Lines)>,
    links: Vec<Link>,
    /// The focused link.
    selected: usize,
}

impl Block {
    /// The block rendered at `width`, rendering it again only when its
    /// source or the width changed.
    fn lines(&mut self, console: &Console, width: u16) -> Lines {
        let source = self
            .source
            .with(|source| rendered_source(source, &self.shared.definitions.borrow()));
        let fresh = self
            .cache
            .as_ref()
            .is_some_and(|(w, s, _)| *w == width && *s == source);
        if !fresh {
            let filtered = self.shared.filter.borrow().as_ref().map(|f| f(&source));
            let lines = render(
                console,
                filtered.as_deref().unwrap_or(&source),
                width,
                self.shared.code_theme.borrow().as_deref(),
            );
            self.links = links_in(&lines);
            self.selected = self.selected.min(self.links.len().saturating_sub(1));
            self.cache = Some((width, source, Rc::new(lines)));
        }
        self.cache.as_ref().expect("just rendered").2.clone()
    }

    fn pick(&mut self, cx: &mut EventCx, index: usize) -> Used {
        let Some(link) = self.links.get(index) else {
            return Used::No;
        };
        let url = link.url.clone();
        let mut on_link = self.shared.on_link.borrow_mut().take();
        if let Some(call) = on_link.as_mut() {
            call(&url, cx.app());
        }
        let mut slot = self.shared.on_link.borrow_mut();
        if slot.is_none() {
            *slot = on_link;
        }
        Used::Yes
    }
}

/// `source` rendered by rs-rich's Markdown at `width`, without its blank
/// first and last lines: the view puts one row between blocks, so a
/// block's own blank rows (a heading's line above, a table's blank top
/// edge) would make the gaps uneven.
fn render(console: &Console, source: &str, width: u16, theme: Option<&str>) -> Vec<Vec<Segment>> {
    let mut md = rich::markdown::Markdown::new(source);
    if let Some(theme) = theme {
        md = md.code_theme(theme);
    }
    let options = console.options().update_width(width.max(1) as usize);
    let mut lines = console.render_lines(&md, &options, false);
    let blank = |line: &Vec<Segment>| {
        line.iter().all(|s| {
            s.text.trim().is_empty() && s.style.as_ref().is_none_or(|st| st.bgcolor().is_none())
        })
    };
    while lines.last().is_some_and(blank) {
        lines.pop();
    }
    let lead = lines.iter().take_while(|line| blank(line)).count();
    lines.drain(..lead);
    lines
}

/// The links in rendered `lines`: runs of cells styled with one URL.
fn links_in(lines: &[Vec<Segment>]) -> Vec<Link> {
    let mut links: Vec<Link> = Vec::new();
    for (row, line) in lines.iter().enumerate() {
        let mut x = 0u16;
        for segment in line {
            let cells = rich::cells::cell_len(&segment.text).min(u16::MAX as usize) as u16;
            if let Some(url) = segment.style.as_ref().and_then(Style::link) {
                match links.last_mut() {
                    Some(last)
                        if last.row == row as u16 && last.columns.end == x && last.url == url =>
                    {
                        last.columns.end = x + cells;
                    }
                    _ => links.push(Link {
                        row: row as u16,
                        columns: x..x + cells,
                        url: url.to_string(),
                    }),
                }
            }
            x = x.saturating_add(cells);
        }
    }
    links
}

impl Widget for Block {
    fn name(&self) -> &'static str {
        "markdown block"
    }

    fn access_text(&self) -> Option<String> {
        let lines = self.cache.as_ref().map(|(_, _, lines)| lines.clone())?;
        let text: Vec<String> = lines
            .iter()
            .map(|line| line.iter().map(|s| s.text.as_str()).collect::<String>())
            .map(|line| line.trim_end().to_string())
            .filter(|line| !line.is_empty())
            .collect();
        Some(text.join(" "))
    }

    fn measure(&mut self, cx: &MeasureCx, axis: Axis, width: u16, _height: u16) -> u16 {
        let lines = self.lines(cx.console, width.max(1));
        match axis {
            Axis::Vertical => lines.len().min(u16::MAX as usize) as u16,
            Axis::Horizontal => lines
                .iter()
                .map(|line| Segment::get_line_length(line))
                .max()
                .unwrap_or(0)
                .min(u16::MAX as usize) as u16,
        }
    }

    fn draw(&mut self, cx: &mut DrawCx, canvas: &mut Canvas) {
        let lines = self.lines(cx.console(), canvas.width());
        canvas.lines(&lines);
        if cx.focused()
            && let Some(link) = self.links.get(self.selected)
        {
            let style = cx.style("markdown.link.focus", "reverse");
            let width = link.columns.end - link.columns.start;
            canvas.restyle(link.columns.start, link.row, width, 1, &style);
        }
    }

    fn event(&mut self, cx: &mut EventCx, event: &WidgetEvent) -> Used {
        match event {
            WidgetEvent::Focus(true) => {
                self.selected = 0;
                cx.redraw();
                Used::No
            }
            WidgetEvent::Key(key) if !key.modifiers.ctrl && !key.modifiers.alt => match key.code {
                KeyCode::Enter => self.pick(cx, self.selected),
                KeyCode::Tab if self.selected + 1 < self.links.len() => {
                    self.selected += 1;
                    cx.redraw();
                    Used::Yes
                }
                KeyCode::BackTab if self.selected > 0 => {
                    self.selected -= 1;
                    cx.redraw();
                    Used::Yes
                }
                _ => Used::No,
            },
            WidgetEvent::Mouse(mouse) if mouse.kind == MouseKind::Down(MouseButton::Left) => {
                let hit = self
                    .links
                    .iter()
                    .position(|link| link.row == mouse.row && link.columns.contains(&mouse.column));
                match hit {
                    Some(index) => {
                        self.selected = index;
                        cx.redraw();
                        self.pick(cx, index)
                    }
                    None => Used::No,
                }
            }
            _ => Used::No,
        }
    }

    fn focusable(&self) -> bool {
        true
    }
}

/// A handle that appends to a [`markdown`] node's document from anywhere:
/// a task, a thread reading an agent's reply, a [`Proxy`]. `Clone` and
/// `Send`. Fragments that arrive faster than the app turns its loop are
/// joined, and reach the document together, once a turn: the node then
/// splits again only its last block, and renders and draws only the
/// blocks that changed.
///
/// ```
/// use intuituive::prelude::*;
/// use intuituive::{markdown, MarkdownStream};
///
/// let app = App::new(|| {
///     let doc = signal(String::new());
///     let stream = MarkdownStream::new(doc);
///     // Another thread: an agent's reply arriving.
///     std::thread::spawn(move || {
///         for word in ["Here ", "is ", "**bold** ", "text."] {
///             stream.append(word);
///         }
///         stream.finish();
///     })
///     .join()
///     .unwrap();
///     markdown(doc)
/// });
/// let mut driver = app.driver(30, 2);
/// driver.settle();
/// assert_eq!(driver.screen().plain()[0].trim_end(), "Here is bold text.");
/// ```
#[derive(Clone)]
pub struct MarkdownStream {
    doc: Signal<String>,
    proxy: Proxy,
    /// Text appended and not yet delivered, and whether a delivery is on
    /// its way.
    pending: Arc<Mutex<(String, bool)>>,
}

impl std::fmt::Debug for MarkdownStream {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MarkdownStream").finish_non_exhaustive()
    }
}

impl MarkdownStream {
    /// A stream into `doc`, made on the app's thread.
    pub fn new(doc: Signal<String>) -> MarkdownStream {
        MarkdownStream {
            doc,
            proxy: Runtime::current().proxy(),
            pending: Arc::new(Mutex::new((String::new(), false))),
        }
    }

    /// Append `fragment` to the document, on the app's next turn. Whether
    /// the app is still running.
    pub fn append(&self, fragment: &str) -> bool {
        let mut pending = self.pending.lock().unwrap_or_else(|e| e.into_inner());
        pending.0.push_str(fragment);
        if pending.1 {
            return true;
        }
        pending.1 = true;
        drop(pending);
        let (doc, pending) = (self.doc, self.pending.clone());
        self.proxy.run(move || {
            let text = {
                let mut pending = pending.lock().unwrap_or_else(|e| e.into_inner());
                pending.1 = false;
                std::mem::take(&mut pending.0)
            };
            if !text.is_empty() {
                doc.update(|d| d.push_str(&text));
            }
        })
    }

    /// The stream is done: what is pending is delivered. Dropping every
    /// handle does as much; `finish` says so where it is read.
    pub fn finish(self) {
        drop(self);
    }
}

#[cfg(test)]
mod tests {
    use super::{definitions, list_marker, split_blocks};

    #[test]
    fn list_markers_and_definitions_are_found() {
        assert_eq!(list_marker("- a"), Some('-'));
        assert_eq!(list_marker("12. a"), Some('.'));
        assert_eq!(list_marker("3) a"), Some(')'));
        assert_eq!(list_marker("* * *"), None);
        assert_eq!(list_marker("-a"), None);
        assert_eq!(list_marker("    - code"), None);
        assert_eq!(
            definitions(
                "[a]: https://a.example\n```\n[b]: inside\n```\n[^n]: note\n  [c]: /c \"t\""
            ),
            "[a]: https://a.example\n[c]: /c \"t\"\n"
        );
    }

    fn blocks(text: &str) -> Vec<&str> {
        split_blocks(text, 0)
            .into_iter()
            .map(|r| &text[r])
            .collect()
    }

    #[test]
    fn blank_lines_split_blocks_outside_fences() {
        assert_eq!(
            blocks("# A\n\npara\nmore\n\n\n- x\n- y\n"),
            ["# A", "para\nmore", "- x\n- y"]
        );
        assert_eq!(
            blocks("```rust\nfn a() {}\n\nfn b() {}\n```\nafter\n\nnext"),
            ["```rust\nfn a() {}\n\nfn b() {}\n```\nafter", "next"]
        );
        // An open fence runs to the end.
        assert_eq!(
            blocks("text\n\n~~~\ncode\n\nmore"),
            ["text", "~~~\ncode\n\nmore"]
        );
        // An indented line after a blank line stays with the block above,
        // and so does a loose list's next item.
        assert_eq!(
            blocks("1. item\n\n   more\n\n2. next\n\nafter"),
            ["1. item\n\n   more\n\n2. next", "after"]
        );
        assert_eq!(blocks("- a\n\n- b\n\n* c"), ["- a\n\n- b", "* c"]);
        // A break is not an item.
        assert_eq!(blocks("- a\n\n---"), ["- a", "---"]);
        assert_eq!(blocks(""), Vec::<&str>::new());
        assert_eq!(blocks("\n\n"), Vec::<&str>::new());
    }

    #[test]
    fn splitting_from_a_block_gives_the_same_blocks() {
        let text = "# A\n\npara\n\n```\nx\n\ny\n```\n\nlast";
        let whole = split_blocks(text, 0);
        for (i, block) in whole.iter().enumerate() {
            assert_eq!(split_blocks(text, block.start), whole[i..]);
        }
    }
}
