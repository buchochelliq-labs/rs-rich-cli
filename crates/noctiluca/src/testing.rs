//! A scripted [`Engine`] for tests: pages from saved snapshots, actions
//! recorded, and a hook to change the page when an action runs. No
//! browser.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::sync::{Arc, Mutex};

use rich_embed::{PageState, ScreencastFrame};
use serde_json::Value;

use crate::engine::{
    Engine, EngineEvent, Format, Frame, HistoryStep, MediaOp, Metrics, PageAction, PageSnapshot,
    Playback, Rect, TabId,
};

/// A page in the background: its id, the snapshot it shows, its history
/// and its place in it, and where it is scrolled.
pub type BackgroundPage = (u64, Option<String>, Vec<String>, usize, f64);

/// What a [`FakeEngine`] shows, shared with the test.
#[derive(Default, Debug)]
pub struct FakeState {
    /// Snapshots by name (`"reader"`); a URL opens the one whose name its
    /// last path segment starts with.
    pub pages: HashMap<String, PageSnapshot>,
    /// The name of the snapshot shown now.
    pub current: Option<String>,
    /// The addresses visited, oldest first.
    pub history: Vec<String>,
    /// Where in `history` the page is.
    pub at: usize,
    /// Every action the engine was asked for, in order.
    pub actions: Vec<PageAction>,
    /// Every address opened, in order.
    pub opened: Vec<String>,
    /// Events waiting for the tab to take them.
    pub events: Vec<EngineEvent>,
    /// Media elements' playback, by node; media ops change it.
    pub media: HashMap<i64, Playback>,
    /// The CSS pixels above the viewport: scrolling and the wheel move it,
    /// within the document.
    pub scroll_y: f64,
    /// The pages in the background ([`Engine::tab_open`]): each its id,
    /// the snapshot it shows, its history and place in it, and its scroll
    /// position, kept as they were left.
    pub background: Vec<BackgroundPage>,
    /// The id of the page in front, and the last id given.
    pub front: u64,
    /// The last page id given.
    pub page_ids: u64,
    /// The ids of the pages closed, in order.
    pub closed: Vec<u64>,
    /// How many readings the page that comes in front refuses first, as
    /// a browser does until that page's viewport is applied.
    pub refuse_after_switch: usize,
    /// The readings still to refuse.
    pub refusals: usize,
    /// The readings given, counted as each is.
    pub reads: usize,
    /// The viewport's height in CSS pixels.
    pub viewport_height: f64,
    /// Image nodes whose picture has not loaded (lazy, below the fold).
    pub not_loaded: std::collections::HashSet<i64>,
    /// Image nodes the page loads only once its viewport reaches them
    /// (a script's lazy loading), each with its top in the document's CSS
    /// pixels: a scroll that brings one into the viewport takes it out of
    /// [`not_loaded`](Self::not_loaded).
    pub lazy: HashMap<i64, f64>,
    /// Image nodes whose load ended with no picture (a broken image).
    pub failed: std::collections::HashSet<i64>,
    /// Whether the screencast is on.
    pub screencast: bool,
    /// The screencast's scale, as last asked for (0 until it is).
    pub screencast_scale: f64,
    /// The part of the document the screencast shows, as last asked for
    /// (`None`: the viewport).
    pub screencast_area: Option<Rect>,
    /// Every change of the screencast's area, in order.
    pub screencast_areas: Vec<Option<Rect>>,
    /// How long a snapshot takes, as a large page's does in a browser.
    pub read_cost: std::time::Duration,
    /// Snapshots taken that cost [`read_cost`](Self::read_cost), counted
    /// as each ends: a test waits on it to know a slow reading happened.
    pub slow_reads: usize,
    /// When each of those snapshots began and ended, in order: a test
    /// checks what else happened while one ran.
    pub slow_read_spans: Vec<(std::time::Instant, std::time::Instant)>,
    /// How long fetching a resource takes, as each call to a busy
    /// browser's page does.
    pub resource_cost: std::time::Duration,
    /// Whether the engine lends a [reader](crate::engine::Engine::reader)
    /// for readings off the tab's thread, as Chrome's does (on unless a
    /// test turns it off).
    pub with_reader: bool,
    /// The screencast stopped sending frames, as a cast can on a page that
    /// keeps laying itself out: none come until it is turned off and on.
    pub cast_stalled: bool,
    /// Screencast frames waiting to be taken, oldest first: a test pushes
    /// them.
    pub frames: Vec<ScreencastFrame>,
    /// `canPlayType`'s answers by media type.
    pub codecs: HashMap<String, String>,
    /// Resources the page loaded, by address: an image's original bytes.
    pub resources: HashMap<String, Vec<u8>>,
    /// Direct resource reads, for deterministic still-source lifecycle tests.
    pub resource_reads: Vec<String>,
    /// Per-source scripted bytes or read failures, consumed before resources.
    pub resource_steps: HashMap<String, VecDeque<Option<Vec<u8>>>>,
    /// Where resources not in [`resources`](Self::resources) are read
    /// from: a fixture directory, by the address's path after its last
    /// `/fixtures/` (else its last segment). Saved snapshots name their
    /// fixtures `file:///noctiluca/fixtures/…`.
    pub resource_root: Option<std::path::PathBuf>,
    /// Chrome's recorded frames of videos (`STEM-NN.jpg`, the capture
    /// example's `--frames`, evenly spaced over the video's length): with
    /// them, the page's videos play as Chrome played them, autoplaying
    /// ones from the start, and the screencast shows them in their boxes,
    /// each the frame at the video's clock. `None`: a test pushes its own
    /// frames.
    pub recorded: Option<std::path::PathBuf>,
    /// The recorded frames read so far, by stem.
    recorded_frames: HashMap<String, Vec<image::RgbImage>>,
    /// When each playing video's clock started.
    playing_since: HashMap<i64, std::time::Instant>,
    /// The viewport's width in CSS pixels.
    pub viewport_width: f64,
    /// The colour a capture of Chrome's pixels shows (`None`: blue): a
    /// test changes it, as a canvas's script draws.
    pub paint: Option<[u8; 3]>,
    /// Captures are textured, every other pixel a shade off: a part cut
    /// from one is then not one flat colour (which stands for Chrome's
    /// pixels of a picture it has not painted yet).
    pub textured: bool,
    /// The regions captured of Chrome's pixels, in order.
    pub captures: Vec<Rect>,
    /// The regions captured with the page scrolled for the capture
    /// ([`Engine::capture_shown`]), each with where it was scrolled to;
    /// they are in [`captures`](Self::captures) too.
    pub shown: Vec<(Rect, f64)>,
    /// The `<img>`s whose put-off fetch was asked for, in order.
    pub woken: Vec<i64>,
    /// Scripted capture bytes or failures, consumed before the default paint.
    pub capture_steps: VecDeque<Option<Vec<u8>>>,
    /// Why the browser stopped, as rs-rich-embed's state says it: while it
    /// is set, every call fails as one to a browser that has gone, until a
    /// navigation starts another ([`restarts`](Self::restarts)).
    pub stopped: Option<String>,
    /// The times a stopped browser was started again.
    pub restarts: usize,
    /// Whether the page's renderer crashed: calls fail until a reload.
    pub crashed: bool,
}

impl FakeState {
    /// The bytes of the resource at `url`, if the test has them.
    pub fn resource(&self, url: &str) -> Option<Vec<u8>> {
        if let Some(bytes) = self.resources.get(url) {
            return Some(bytes.clone());
        }
        let root = self.resource_root.as_ref()?;
        let path = url.split(['?', '#']).next().unwrap_or(url);
        let relative = match path.rfind("/fixtures/") {
            Some(at) => &path[at + "/fixtures/".len()..],
            None => path.rsplit('/').next().unwrap_or(path),
        };
        // Never above the root.
        if relative
            .split('/')
            .any(|part| part == ".." || part.is_empty())
        {
            return None;
        }
        std::fs::read(root.join(relative)).ok()
    }
}

impl FakeState {
    /// Whether the page answers: not when the browser stopped or the page
    /// crashed, as rs-rich-embed's errors say.
    fn answers(&self) -> io::Result<()> {
        if self.stopped.is_some() {
            return Err(io::Error::new(
                io::ErrorKind::BrokenPipe,
                "the browser has gone",
            ));
        }
        if self.crashed {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "the page crashed",
            ));
        }
        Ok(())
    }

    /// A navigation to a browser that stopped starts another, as
    /// `ChromeBackend` does.
    fn revive(&mut self) {
        if self.stopped.take().is_some() {
            self.restarts += 1;
        }
    }

    /// The current page's height in CSS pixels.
    pub fn content_height(&self) -> f64 {
        self.current
            .as_ref()
            .and_then(|name| self.pages.get(name))
            .and_then(|s| s.dom["documents"][0]["contentHeight"].as_f64())
            .unwrap_or(0.0)
    }
}

/// A snapshot of a feed page at `url`: a heading, then `posts` paragraphs
/// ("Post 1", "Post 2", …), each 36 CSS pixels below the last, laid out
/// as Chrome would report them, with no accessibility tree. A test grows
/// it to stand for a page whose IntersectionObserver appended more.
pub fn feed_snapshot(url: &str, posts: usize) -> PageSnapshot {
    feed_snapshot_of(url, 1, posts as i64)
}

/// [`feed_snapshot`] with posts `first` to `last`: posts before 1 stand
/// for posts the page inserted above. Each post's nodes keep their
/// `backendNodeId` whatever is around them, as Chrome's do.
pub fn feed_snapshot_of(url: &str, first: i64, last: i64) -> PageSnapshot {
    let posts = (last - first + 1).max(0) as usize;
    use serde_json::json;
    // Strings: 0 url, 1 title, then names and style values.
    let mut strings: Vec<String> = [
        url,
        "Feed",
        "#document",
        "HTML",
        "BODY",
        "H1",
        "P",
        "#text",
        "block",
        "visible",
        "rgb(0, 0, 0)",
        "rgba(0, 0, 0, 0)",
        "400",
        "normal",
        "none",
        "1",
        "700",
        "inline",
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let block = json!([8, 9, 10, 11, 12, 13, 14, 13, 15]);
    let bold = json!([8, 9, 10, 11, 16, 13, 14, 13, 15]);
    let inline = json!([17, 9, 10, 11, 12, 13, 14, 13, 15]);
    let (mut parent, mut kind, mut name, mut value, mut backend) = (
        vec![-1, 0, 1],
        vec![9, 1, 1],
        vec![2, 3, 4],
        vec![-1, -1, -1],
        vec![1, 2, 3],
    );
    let height = 60.0 + 36.0 * posts as f64;
    let mut layout_node = vec![0, 1, 2];
    let mut styles = vec![json!([]), block.clone(), block.clone()];
    let mut bounds = vec![
        json!([0, 0, 800, height]),
        json!([0, 0, 800, height]),
        json!([8, 8, 784, height - 16.0]),
    ];
    let mut text = vec![-1i64, -1, -1];
    let mut push = |tag: i64, id: i64, words: String, y: f64, style: &serde_json::Value| {
        let element = parent.len() as i64;
        parent.push(2);
        kind.push(1);
        name.push(tag);
        value.push(-1);
        backend.push(id);
        let at = strings.len() as i64;
        strings.push(words);
        parent.push(element);
        kind.push(3);
        name.push(7);
        value.push(at);
        backend.push(id + 1);
        layout_node.push(element);
        styles.push(style.clone());
        bounds.push(json!([8, y, 784, 18]));
        text.push(-1);
        layout_node.push(element + 1);
        styles.push(inline.clone());
        bounds.push(json!([8, y, 60, 18]));
        text.push(at);
    };
    push(5, 10, "Feed".into(), 8.0, &bold);
    for (k, post) in (first..=last).enumerate() {
        let id = 100_000 + 2 * post;
        push(
            6,
            id,
            format!("Post {post}"),
            60.0 + 36.0 * k as f64,
            &block,
        );
    }
    let n = parent.len();
    let empty = || json!({"index": [], "value": []});
    let dom = json!({
        "documents": [{
            "documentURL": 0, "title": 1, "baseURL": 0,
            "contentWidth": 800, "contentHeight": height,
            "scrollOffsetX": 0, "scrollOffsetY": 0,
            "nodes": {
                "parentIndex": parent, "nodeType": kind, "nodeName": name,
                "nodeValue": value, "backendNodeId": backend,
                "attributes": vec![json!([]); n],
                "textValue": empty(), "inputValue": empty(),
                "inputChecked": {"index": []}, "optionSelected": {"index": []},
                "currentSourceURL": empty(),
            },
            "layout": {
                "nodeIndex": layout_node, "styles": styles, "bounds": bounds, "text": text,
            },
        }],
        "strings": strings,
    });
    PageSnapshot {
        dom,
        ax: Value::Null,
    }
}

/// A page's snapshot written by hand, in the shape Chrome gives one: for
/// a reduced fixture page whose layout a test states (each box's place
/// in CSS pixels), when no browser can capture it. Elements take their
/// computed styles by name (any of [`SNAPSHOT_STYLES`](crate::cdp::SNAPSHOT_STYLES)),
/// the inherited ones from their parent as CSS does; a text node takes
/// its parent's, as Chrome reports a text's style. Nodes are in document
/// order, each `backendNodeId` its index plus one.
#[derive(Debug)]
pub struct PageBuilder {
    url: String,
    title: String,
    width: f64,
    height: f64,
    parent: Vec<i64>,
    kind: Vec<i64>,
    name: Vec<String>,
    value: Vec<Option<String>>,
    attrs: Vec<Vec<(String, String)>>,
    /// Each node's computed styles (in [`SNAPSHOT_STYLES`](crate::cdp::SNAPSHOT_STYLES)'s order) and
    /// box, when it has a layout box.
    layout: Vec<Option<(Vec<String>, Rect)>>,
    current_source: Vec<(usize, String)>,
    /// Each node's paint order: its parent's unless set ([`paint`](Self::paint)).
    paint: Vec<i64>,
    scroll_y: f64,
    /// Boxes that scroll ([`scroll_box`](Self::scroll_box)): the node, its
    /// scroll rectangle and its client box.
    scrolls: HashMap<usize, (Rect, Rect)>,
}

/// The computed styles CSS inherits, among the snapshot's.
const INHERITED: &[&str] = &[
    "visibility",
    "color",
    "font-weight",
    "font-style",
    "white-space",
];

/// A style's initial value, as Chrome computes it.
fn initial(name: &str) -> &'static str {
    match name {
        "display" => "block",
        "visibility" => "visible",
        "color" => "rgb(0, 0, 0)",
        "background-color" => "rgba(0, 0, 0, 0)",
        "font-weight" => "400",
        "font-style" | "white-space" => "normal",
        "text-decoration-line" | "background-image" => "none",
        "opacity" => "1",
        "overflow-y" | "overflow-x" => "visible",
        "flex-wrap" => "nowrap",
        "clip" => "auto",
        "clip-path" => "none",
        "position" => "static",
        _ => "",
    }
}

impl PageBuilder {
    /// A page at `url`, `width` by `height` CSS pixels: the document, its
    /// `<html>` and its `<body>` (see [`body`](Self::body)), both the
    /// page's size.
    pub fn new(url: &str, title: &str, width: f64, height: f64) -> PageBuilder {
        let mut page = PageBuilder {
            url: url.to_string(),
            title: title.to_string(),
            width,
            height,
            parent: Vec::new(),
            kind: Vec::new(),
            name: Vec::new(),
            value: Vec::new(),
            attrs: Vec::new(),
            layout: Vec::new(),
            current_source: Vec::new(),
            paint: Vec::new(),
            scroll_y: 0.0,
            scrolls: HashMap::new(),
        };
        let all = Rect::new(0.0, 0.0, width, height);
        page.push(-1, 9, "#document", None, &[], Some(all));
        page.element(0, "HTML", &[], &[], Some(all));
        page.element(1, "BODY", &[], &[], Some(all));
        page
    }

    /// The `<body>`'s node.
    pub fn body(&self) -> usize {
        2
    }

    fn push(
        &mut self,
        parent: i64,
        kind: i64,
        name: &str,
        value: Option<&str>,
        styles: &[(&str, &str)],
        rect: Option<Rect>,
    ) -> usize {
        let at = self.parent.len();
        let from = usize::try_from(parent)
            .ok()
            .and_then(|p| self.layout.get(p).cloned().flatten())
            .map(|(s, _)| s);
        let computed = crate::cdp::SNAPSHOT_STYLES
            .iter()
            .enumerate()
            .map(|(k, &style)| {
                if let Some((_, v)) = styles.iter().find(|(n, _)| *n == style) {
                    return v.to_string();
                }
                match &from {
                    Some(from) if kind == 3 || INHERITED.contains(&style) => from[k].clone(),
                    _ => initial(style).to_string(),
                }
            })
            .collect();
        self.parent.push(parent);
        self.kind.push(kind);
        self.name.push(name.to_string());
        self.value.push(value.map(str::to_string));
        self.attrs.push(Vec::new());
        self.layout.push(rect.map(|r| (computed, r)));
        let paint = usize::try_from(parent)
            .ok()
            .and_then(|p| self.paint.get(p).copied())
            .unwrap_or(0);
        self.paint.push(paint);
        at
    }

    /// Chrome scrolled `scroll_y` CSS pixels down, its viewport `height`
    /// tall (the document node's box, as Chrome reports it): fixed and
    /// sticky boxes are then given where they are on screen.
    pub fn view(&mut self, scroll_y: f64, height: f64) {
        self.scroll_y = scroll_y;
        if let Some((_, rect)) = self.layout[0].as_mut() {
            rect.height = height;
        }
    }

    /// Make laid-out node `node` a box scrolled `left` CSS pixels sideways
    /// over content `width` wide, showing `client` of it (its
    /// `scrollRects` and `clientRects`, as Chrome reports them).
    pub fn scroll_box(&mut self, node: usize, left: f64, width: f64, client: f64) {
        let height = self.layout[node].as_ref().map_or(0.0, |(_, r)| r.height);
        self.scrolls.insert(
            node,
            (
                Rect::new(left, 0.0, width, height),
                Rect::new(0.0, 0.0, client, height),
            ),
        );
    }

    /// Set a laid-out node's paint order (Chrome's `paintOrders`: boxes
    /// painted together share one, a positioned box paints after the flow
    /// around it); its children made after take it.
    pub fn paint(&mut self, node: usize, order: i64) {
        self.paint[node] = order;
    }

    /// An element under `parent`: its tag, attributes, the computed
    /// styles that are not their initial or inherited values (`display`
    /// is `block` unless given), and its box; `None` for no layout box
    /// (`display: none`).
    pub fn element(
        &mut self,
        parent: usize,
        tag: &str,
        attrs: &[(&str, &str)],
        styles: &[(&str, &str)],
        rect: Option<Rect>,
    ) -> usize {
        // A box under a parent with none has none either.
        let rect = rect.filter(|_| self.layout[parent].is_some());
        let at = self.push(parent as i64, 1, tag, None, styles, rect);
        self.attrs[at] = attrs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        at
    }

    /// Set one computed style of a laid-out node (the `<body>`'s
    /// background, say); its children made after take what they inherit.
    pub fn set_style(&mut self, node: usize, style: &str, value: &str) {
        let at = crate::cdp::SNAPSHOT_STYLES.iter().position(|s| *s == style);
        if let (Some(at), Some((styles, _))) = (at, self.layout[node].as_mut()) {
            styles[at] = value.to_string();
        }
    }

    /// A text node under `parent`, laid out in `rect` (the union of its
    /// line boxes) unless its parent has no box.
    pub fn text(&mut self, parent: usize, text: &str, rect: Rect) -> usize {
        let rect = self.layout[parent].is_some().then_some(rect);
        self.push(parent as i64, 3, "#text", Some(text), &[], rect)
    }

    /// An `<img>` under `parent`: its `src`, `alt` and box.
    pub fn image(&mut self, parent: usize, src: &str, alt: &str, rect: Rect) -> usize {
        let at = self.element(
            parent,
            "IMG",
            &[("src", src), ("alt", alt)],
            &[("display", "inline")],
            Some(rect),
        );
        self.current_source.push((at, src.to_string()));
        at
    }

    /// The snapshot, as `DOMSnapshot.captureSnapshot` shapes it, with no
    /// accessibility tree.
    pub fn snapshot(&self) -> PageSnapshot {
        use serde_json::json;
        let mut strings: Vec<String> = Vec::new();
        let mut index: HashMap<String, i64> = HashMap::new();
        let mut s = |text: &str| -> i64 {
            if let Some(&i) = index.get(text) {
                return i;
            }
            strings.push(text.to_string());
            index.insert(text.to_string(), strings.len() as i64 - 1);
            strings.len() as i64 - 1
        };
        let url = s(&self.url);
        let title = s(&self.title);
        let names: Vec<i64> = self.name.iter().map(|n| s(n)).collect();
        let values: Vec<i64> = self
            .value
            .iter()
            .map(|v| v.as_deref().map_or(-1, &mut s))
            .collect();
        let attrs: Vec<Vec<i64>> = self
            .attrs
            .iter()
            .map(|list| list.iter().flat_map(|(k, v)| [s(k), s(v)]).collect())
            .collect();
        let (mut node_index, mut styles, mut bounds, mut text, mut paint) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let (mut scroll_rects, mut client_rects) = (Vec::new(), Vec::new());
        for (i, layout) in self.layout.iter().enumerate() {
            let Some((computed, rect)) = layout else {
                continue;
            };
            node_index.push(i as i64);
            paint.push(self.paint[i]);
            styles.push(computed.iter().map(|v| s(v)).collect::<Vec<_>>());
            bounds.push(json!([rect.x, rect.y, rect.width, rect.height]));
            let (scroll, client) = self.scrolls.get(&i).copied().unwrap_or_default();
            scroll_rects.push(json!([scroll.x, scroll.y, scroll.width, scroll.height]));
            client_rects.push(json!([client.x, client.y, client.width, client.height]));
            text.push(if self.kind[i] == 3 { values[i] } else { -1 });
        }
        let source = (
            self.current_source
                .iter()
                .map(|(i, _)| *i as i64)
                .collect::<Vec<_>>(),
            self.current_source
                .iter()
                .map(|(_, u)| s(u))
                .collect::<Vec<_>>(),
        );
        let n = self.parent.len();
        let empty = || json!({"index": [], "value": []});
        let dom = json!({
            "documents": [{
                "documentURL": url, "title": title, "baseURL": url,
                "contentWidth": self.width, "contentHeight": self.height,
                "scrollOffsetX": 0, "scrollOffsetY": self.scroll_y,
                "nodes": {
                    "parentIndex": self.parent, "nodeType": self.kind,
                    "nodeName": names, "nodeValue": values,
                    "backendNodeId": (1..=n as i64).collect::<Vec<_>>(),
                    "attributes": attrs,
                    "textValue": empty(), "inputValue": empty(),
                    "inputChecked": {"index": []}, "optionSelected": {"index": []},
                    "currentSourceURL": {"index": source.0, "value": source.1},
                },
                "layout": {
                    "nodeIndex": node_index, "styles": styles, "bounds": bounds, "text": text,
                    "paintOrders": paint,
                    "scrollRects": scroll_rects, "clientRects": client_rects,
                },
            }],
            "strings": strings,
        });
        PageSnapshot {
            dom,
            ax: Value::Null,
        }
    }
}

/// What a test does when an action runs.
pub type OnAct = Box<dyn FnMut(&PageAction, &mut FakeState) + Send>;

/// A browser that is not one.
pub struct FakeEngine {
    /// What it shows, shared with the test.
    pub state: Arc<Mutex<FakeState>>,
    on_act: Option<OnAct>,
}

impl std::fmt::Debug for FakeEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FakeEngine")
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

/// The current page's snapshot, after [`FakeState::read_cost`].
fn read_snapshot(state: &Mutex<FakeState>) -> io::Result<PageSnapshot> {
    let cost = state.lock().unwrap_or_else(|e| e.into_inner()).read_cost;
    let began = std::time::Instant::now();
    if !cost.is_zero() {
        std::thread::sleep(cost);
    }
    let ended = std::time::Instant::now();
    let mut state = state.lock().unwrap_or_else(|e| e.into_inner());
    if !cost.is_zero() {
        state.slow_reads += 1;
        state.slow_read_spans.push((began, ended));
    }
    state.answers()?;
    if state.refusals > 0 {
        state.refusals -= 1;
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "viewport metrics not applied yet",
        ));
    }
    state.reads += 1;
    state
        .current
        .as_ref()
        .and_then(|name| state.pages.get(name))
        .cloned()
        .ok_or_else(|| io::Error::other("no page"))
}

/// A media element's playback as the fake engine reads it, on either
/// thread.
fn fake_playback(state: &FakeState, node: i64) -> io::Result<Playback> {
    let mut playback = state
        .media
        .get(&node)
        .copied()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no media"))?;
    // A recorded video's clock runs while it plays, looping.
    if let Some(time) = state.clock(node).filter(|_| !playback.paused) {
        playback.time = time;
    }
    Ok(playback)
}

/// The fake engine's reader: snapshots from another thread.
struct FakeReader {
    state: Arc<Mutex<FakeState>>,
}

impl crate::engine::PageReader for FakeReader {
    fn snapshot(&mut self) -> io::Result<PageSnapshot> {
        read_snapshot(&self.state)
    }

    fn playback(&mut self, node: i64) -> io::Result<Playback> {
        fake_playback(&self.state.lock().unwrap_or_else(|e| e.into_inner()), node)
    }
}

/// A saved snapshot (`{"dom": …, "ax": …}`) from a JSON file.
pub fn snapshot_file(path: &std::path::Path) -> io::Result<PageSnapshot> {
    let all: Value = serde_json::from_str(&std::fs::read_to_string(path)?)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(PageSnapshot {
        dom: all["dom"].clone(),
        ax: all["ax"].clone(),
    })
}

impl FakeEngine {
    /// An engine over the snapshots in `dir` (`NAME.json` each), showing
    /// none yet. Resources come from the `fixtures` directory beside it,
    /// when there is one.
    pub fn from_dir(dir: &std::path::Path) -> io::Result<FakeEngine> {
        let mut state = FakeState {
            with_reader: true,
            ..FakeState::default()
        };
        let fixtures = dir.join("..").join("fixtures");
        if fixtures.is_dir() {
            state.resource_root = Some(fixtures);
        }
        for entry in std::fs::read_dir(dir)? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == "json") {
                let name = path
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_string();
                state.pages.insert(name, snapshot_file(&path)?);
            }
        }
        Ok(FakeEngine {
            state: Arc::new(Mutex::new(state)),
            on_act: None,
        })
    }

    /// Play videos from Chrome's recorded frames in `dir` (see
    /// [`FakeState::recorded`]).
    ///
    /// The frames are decoded here, before the engine is handed to a tab.
    /// Decoded at the first screencast frame they held the tab's thread
    /// for 1.5 s in a debug build (forty JPEGs a video), and for more
    /// than five on a loaded machine: no frame came meanwhile, where
    /// Chrome has its frames ready.
    #[must_use]
    pub fn replaying(self, dir: &std::path::Path) -> FakeEngine {
        let mut stems: Vec<String> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                let (stem, number) = name.strip_suffix(".jpg")?.rsplit_once('-')?;
                number
                    .bytes()
                    .all(|b| b.is_ascii_digit())
                    .then(|| stem.to_string())
            })
            .collect();
        stems.sort();
        stems.dedup();
        let decoded: Vec<_> = stems
            .into_iter()
            .map(|stem| {
                let frames = recorded_frames(dir, &stem);
                (stem, frames)
            })
            .collect();
        {
            let mut state = self.lock();
            state.recorded = Some(dir.to_path_buf());
            state.recorded_frames.extend(decoded);
        }
        self
    }

    /// Run `hook` on each action, to change the page as a browser would.
    #[must_use]
    pub fn on_act(
        mut self,
        hook: impl FnMut(&PageAction, &mut FakeState) + Send + 'static,
    ) -> FakeEngine {
        self.on_act = Some(Box::new(hook));
        self
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FakeState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl FakeState {
    /// Go to the page `url` names, as a new history entry.
    pub fn go(&mut self, url: &str) {
        let name = url
            .rsplit('/')
            .next()
            .unwrap_or(url)
            .split(['.', '?', '#'])
            .next()
            .unwrap_or_default()
            .to_string();
        self.history
            .truncate(self.at + usize::from(!self.history.is_empty()));
        self.history.push(name.clone());
        self.at = self.history.len() - 1;
        self.current = Some(name);
        self.events.push(EngineEvent::Navigated(url.to_string()));
        if self.recorded.is_some() {
            self.ready_videos();
        }
    }

    /// The current page's videos, ready to play as the recording did:
    /// five seconds long, muted, the `autoplay` ones playing.
    fn ready_videos(&mut self) {
        let Some(page) = self.current.as_ref().and_then(|n| self.pages.get(n)) else {
            return;
        };
        let model = crate::model::build(page, &mut crate::model::Revisions::new());
        for video in model
            .media
            .iter()
            .filter(|m| m.kind == crate::model::MediaKind::Video)
        {
            self.media.entry(video.node).or_insert(Playback {
                paused: !video.autoplay,
                muted: true,
                volume: 1.0,
                duration: Some(5.0),
                ready: 4,
                ..Playback::default()
            });
            if video.autoplay {
                self.playing_since
                    .insert(video.node, std::time::Instant::now());
            }
        }
    }

    /// A recorded video's length in seconds.
    fn length(&self, node: i64) -> f64 {
        self.media
            .get(&node)
            .and_then(|p| p.duration)
            .unwrap_or(5.0)
            .max(0.1)
    }

    /// A playing recorded video's clock: the seconds since it started
    /// playing (or as far as it had played), looping over its length.
    fn clock(&self, node: i64) -> Option<f64> {
        let since = self.playing_since.get(&node)?;
        Some(since.elapsed().as_secs_f64() % self.length(node))
    }

    /// A frame with each playing video's recorded frame in its box, as
    /// Chrome's screencast paints it. It spans the playing videos (its
    /// scroll at their top), wherever the scripted view is.
    fn recorded_frame(&mut self) -> Option<ScreencastFrame> {
        let dir = self.recorded.clone()?;
        let page = self.current.as_ref().and_then(|n| self.pages.get(n))?;
        let model = crate::model::build(page, &mut crate::model::Revisions::new());
        let playing: Vec<_> = model
            .media
            .iter()
            .filter(|m| m.kind == crate::model::MediaKind::Video)
            .filter(|m| self.media.get(&m.node).is_some_and(|p| !p.paused))
            .cloned()
            .collect();
        let top = playing.iter().map(|m| m.rect.y).fold(f64::MAX, f64::min);
        let bottom = playing.iter().map(|m| m.rect.bottom()).fold(0.0, f64::max);
        if playing.is_empty() || bottom <= top {
            return None;
        }
        let width = self.viewport_width.max(80.0) as u32;
        let height = (bottom - top).ceil().max(1.0) as u32;
        let mut canvas = image::RgbImage::new(width, height);
        for video in &playing {
            let stem = video
                .src
                .rsplit('/')
                .next()
                .and_then(|name| name.split('.').next())
                .unwrap_or_default()
                .to_string();
            // The frame at the clock the status line shows: the frames
            // span the video's length.
            let at = self.clock(video.node).unwrap_or(0.0) / self.length(video.node);
            let frames = self
                .recorded_frames
                .entry(stem.clone())
                .or_insert_with(|| recorded_frames(&dir, &stem));
            if frames.is_empty() {
                continue;
            }
            let frame = &frames[((at * frames.len() as f64) as usize).min(frames.len() - 1)];
            let (w, h) = (video.rect.width.max(1.0), video.rect.height.max(1.0));
            let scaled = image::imageops::resize(
                frame,
                w as u32,
                h as u32,
                image::imageops::FilterType::Triangle,
            );
            image::imageops::overlay(
                &mut canvas,
                &scaled,
                video.rect.x as i64,
                (video.rect.y - top) as i64,
            );
        }
        let scroll_y = top;
        Some(ScreencastFrame::new(
            rich_embed::RgbFrame::new(width, height, canvas.into_raw())?,
            {
                let mut value = rich_embed::FrameMeta::default();
                value.scroll_x = 0.0;
                value.scroll_y = scroll_y;
                value.offset_top = 0.0;
                value.page_scale = 1.0;
                value.device_width = width as f64;
                value.device_height = height as f64;
                value.timestamp = None;
                value
            },
        ))
    }
}

/// The recorded frames of `stem` in `dir`, in order: `STEM-00.jpg` on.
fn recorded_frames(dir: &std::path::Path, stem: &str) -> Vec<image::RgbImage> {
    (0..100)
        .map_while(|k| image::open(dir.join(format!("{stem}-{k:02}.jpg"))).ok())
        .map(|i| i.to_rgb8())
        .collect()
}

/// What a click does when a test says nothing else: a link goes where
/// it points, to the saved page its address's last segment names.
pub fn follow(action: &PageAction, state: &mut FakeState) {
    let PageAction::Click(node) = action else {
        return;
    };
    let Some(page) = state
        .current
        .as_ref()
        .and_then(|name| state.pages.get(name))
    else {
        return;
    };
    let model = crate::model::build(page, &mut crate::model::Revisions::new());
    if let Some(href) = model.control(*node).and_then(|c| c.href.clone()) {
        let target = href.rsplit('/').next().unwrap_or_default().to_string();
        state.go(&target);
    }
}

impl crate::engine::sealed::Sealed for FakeEngine {}
impl Engine for FakeEngine {
    fn resize(&mut self, columns: u16, rows: u16) -> io::Result<()> {
        let mut state = self.lock();
        state.viewport_height = rows as f64 * crate::cdp::CELL.1 as f64;
        state.viewport_width = columns as f64 * crate::cdp::CELL.0 as f64;
        Ok(())
    }

    fn open(&mut self, _tab: TabId, url: &str) -> io::Result<()> {
        let mut state = self.lock();
        state.revive();
        state.crashed = false;
        state.opened.push(url.to_string());
        state.go(url);
        Ok(())
    }

    fn tab_open(&mut self, url: &str) -> io::Result<u64> {
        let mut state = self.lock();
        state.revive();
        let left = (
            state.front,
            state.current.take(),
            std::mem::take(&mut state.history),
            std::mem::take(&mut state.at),
            std::mem::take(&mut state.scroll_y),
        );
        state.background.push(left);
        state.page_ids += 1;
        state.front = state.page_ids;
        state.opened.push(url.to_string());
        state.go(url);
        Ok(state.front)
    }

    fn tab_switch(&mut self, page: u64) -> io::Result<()> {
        let mut state = self.lock();
        if page == state.front {
            return Ok(());
        }
        let Some(at) = state.background.iter().position(|p| p.0 == page) else {
            return Err(io::Error::new(io::ErrorKind::NotFound, "no such page"));
        };
        let (id, current, history, place, scroll) = state.background.remove(at);
        let left = (
            state.front,
            std::mem::replace(&mut state.current, current),
            std::mem::replace(&mut state.history, history),
            std::mem::replace(&mut state.at, place),
            std::mem::replace(&mut state.scroll_y, scroll),
        );
        state.background.push(left);
        state.front = id;
        state.refusals = state.refuse_after_switch;
        Ok(())
    }

    fn tab_close(&mut self, page: u64) -> io::Result<()> {
        let mut state = self.lock();
        state.background.retain(|p| p.0 != page);
        state.closed.push(page);
        Ok(())
    }

    fn tab_front(&self) -> u64 {
        self.lock().front
    }

    fn history(&mut self, _tab: TabId, step: HistoryStep) -> io::Result<()> {
        let mut state = self.lock();
        if state.stopped.is_some() {
            // A new browser reopens the page the old one was at, keeping
            // the history.
            state.revive();
            state.crashed = false;
            let at = state.at;
            state.current = state.history.get(at).cloned();
            state.events.push(EngineEvent::Loaded);
            return Ok(());
        }
        if state.crashed && step == HistoryStep::Reload {
            state.crashed = false;
        }
        match step {
            HistoryStep::Back if state.at > 0 => state.at -= 1,
            HistoryStep::Forward if state.at + 1 < state.history.len() => state.at += 1,
            _ => {}
        }
        let at = state.at;
        state.current = state.history.get(at).cloned();
        state.events.push(EngineEvent::Loaded);
        Ok(())
    }

    fn state(&self, _tab: TabId) -> PageState {
        let state = self.lock();
        let url = state
            .current
            .as_ref()
            .and_then(|name| state.pages.get(name))
            .map(|s| {
                let strings = &s.dom["strings"];
                s.dom["documents"][0]["documentURL"]
                    .as_u64()
                    .and_then(|i| strings[i as usize].as_str())
                    .unwrap_or_default()
                    .to_string()
            })
            .unwrap_or_default();
        {
            let mut value = PageState::default();
            value.url = url;
            value.can_go_back = state.at > 0;
            value.can_go_forward = state.at + 1 < state.history.len();
            value.error = state.stopped.clone();
            value.crashed = state.crashed;
            value
        }
    }

    fn snapshot(&mut self, _tab: TabId) -> io::Result<PageSnapshot> {
        read_snapshot(&self.state)
    }

    fn reader(&mut self, _tab: TabId) -> Option<Box<dyn crate::engine::PageReader>> {
        let state = self.state.clone();
        self.lock()
            .with_reader
            .then(|| Box::new(FakeReader { state }) as Box<dyn crate::engine::PageReader>)
    }

    fn capture(&mut self, _tab: TabId, region: Rect, format: Format) -> io::Result<Frame> {
        // A blue picture of the region's size (or the test's colour), as
        // PNG.
        let (paint, textured) = {
            let mut state = self.lock();
            state.answers()?;
            state.captures.push(region);
            if let Some(bytes) = state.capture_steps.pop_front() {
                return bytes
                    .map(|bytes| Frame { format, bytes })
                    .ok_or_else(|| io::Error::other("scripted capture failure"));
            }
            (state.paint.unwrap_or([30, 90, 220]), state.textured)
        };
        let (w, h) = (region.width.max(1.0) as u32, region.height.max(1.0) as u32);
        let mut image = image::RgbImage::from_pixel(w, h, image::Rgb(paint));
        // A stand-in for a picture, not a blank still: its last pixel is a
        // shade off, so it is not taken for a load that ended empty.
        image.put_pixel(w - 1, h - 1, image::Rgb([paint[0], paint[1], paint[2] ^ 1]));
        if textured {
            // And every other pixel of the page, so a part cut from it
            // is not one flat colour either.
            let (left, top) = (region.x.max(0.0) as u32, region.y.max(0.0) as u32);
            for (x, y, pixel) in image.enumerate_pixels_mut() {
                pixel.0[2] = paint[2] ^ ((left + x + top + y) & 1) as u8;
            }
        }
        let mut bytes = Vec::new();
        image
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .map_err(io::Error::other)?;
        Ok(Frame { format, bytes })
    }

    fn capture_shown(
        &mut self,
        tab: TabId,
        region: Rect,
        to: f64,
        format: Format,
    ) -> io::Result<Frame> {
        self.lock().shown.push((region, to));
        self.capture_model(tab, region, format)
    }

    fn act(&mut self, _tab: TabId, action: &PageAction) -> io::Result<()> {
        self.lock().answers()?;
        let mut hook = self.on_act.take();
        {
            let mut state = self.lock();
            state.actions.push(action.clone());
            // Scrolling moves within the document, as a browser's does.
            let bottom = (state.content_height() - state.viewport_height).max(0.0);
            match action {
                PageAction::ScrollTo(y) => state.scroll_y = y.clamp(0.0, bottom),
                PageAction::Wheel(d) => state.scroll_y = (state.scroll_y + d).clamp(0.0, bottom),
                _ => {}
            }
            if matches!(action, PageAction::ScrollTo(_) | PageAction::Wheel(_)) {
                // A script's lazy loading: what the viewport reaches loads.
                let view = state.scroll_y..state.scroll_y + state.viewport_height;
                let seen: Vec<i64> = state
                    .lazy
                    .iter()
                    .filter(|(_, y)| view.contains(y))
                    .map(|(node, _)| *node)
                    .collect();
                for node in seen {
                    state.lazy.remove(&node);
                    state.not_loaded.remove(&node);
                }
            }
            if let PageAction::Media { node, op } = action {
                // A recorded video's clock stops where it is; a play, or a
                // seek while playing, starts it again from its time.
                let recorded = state.recorded.is_some();
                if recorded {
                    if let Some(time) = state.clock(*node)
                        && let Some(p) = state.media.get_mut(node)
                    {
                        p.time = time;
                    }
                    state.playing_since.remove(node);
                }
                if let Some(p) = state.media.get_mut(node) {
                    match op {
                        MediaOp::Play => p.paused = false,
                        MediaOp::Pause => p.paused = true,
                        MediaOp::Mute(on) => p.muted = *on,
                        MediaOp::Volume(v) => p.volume = *v,
                        MediaOp::Seek(d) => {
                            let end = p.duration.unwrap_or(p.time);
                            p.time = (p.time + d).clamp(0.0, end);
                        }
                    }
                }
                if let Some(p) = state.media.get(node).filter(|p| recorded && !p.paused) {
                    let start = std::time::Instant::now()
                        .checked_sub(std::time::Duration::from_secs_f64(p.time))
                        .unwrap_or_else(std::time::Instant::now);
                    state.playing_since.insert(*node, start);
                }
                state.events.push(EngineEvent::Changed);
            }
            match hook.as_mut() {
                Some(hook) => hook(action, &mut state),
                None => follow(action, &mut state),
            }
        }
        self.on_act = hook;
        Ok(())
    }

    fn playback(&mut self, _tab: TabId, node: i64) -> io::Result<Playback> {
        fake_playback(&self.lock(), node)
    }

    fn image_ready(&mut self, _tab: TabId, node: i64) -> io::Result<bool> {
        Ok(!self.lock().not_loaded.contains(&node))
    }

    fn image_failed(&mut self, _tab: TabId, node: i64) -> io::Result<bool> {
        Ok(self.lock().failed.contains(&node))
    }

    fn wake_image(&mut self, _tab: TabId, node: i64) -> io::Result<()> {
        self.lock().woken.push(node);
        Ok(())
    }

    fn resource(&mut self, _tab: TabId, url: &str) -> io::Result<Vec<u8>> {
        let cost = self.lock().resource_cost;
        std::thread::sleep(cost);
        let mut state = self.lock();
        state.resource_reads.push(url.to_string());
        let bytes = match state
            .resource_steps
            .get_mut(url)
            .and_then(VecDeque::pop_front)
        {
            Some(bytes) => bytes,
            None => state.resource(url),
        };
        bytes.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such resource"))
    }

    fn optional_resources(&mut self) -> Option<crate::engine::ResourceReader> {
        let state = self.state.clone();
        Some(Box::new(move |url| {
            state
                .lock()
                .unwrap()
                .resource(url)
                .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no such resource"))
        }))
    }

    fn metrics(&mut self, _tab: TabId) -> io::Result<Metrics> {
        let state = self.lock();
        state.answers()?;
        Ok(Metrics {
            scroll_y: state.scroll_y,
            content_height: state.content_height(),
            viewport_height: state.viewport_height,
        })
    }

    fn set_screencast(&mut self, _tab: TabId, on: bool) -> io::Result<()> {
        let mut state = self.lock();
        state.screencast = on;
        if !on {
            state.cast_stalled = false;
        }
        Ok(())
    }

    fn set_screencast_scale(&mut self, _tab: TabId, scale: f64) -> io::Result<()> {
        self.lock().screencast_scale = scale;
        Ok(())
    }

    fn set_screencast_area(&mut self, _tab: TabId, area: Option<Rect>) -> io::Result<()> {
        let mut state = self.lock();
        state.screencast_area = area;
        state.screencast_areas.push(area);
        Ok(())
    }

    fn screencast_frame(&mut self, _tab: TabId) -> Option<ScreencastFrame> {
        let mut state = self.lock();
        if state.cast_stalled {
            state.frames.clear();
            return None;
        }
        if state.screencast && state.frames.is_empty() && state.recorded.is_some() {
            return state.recorded_frame();
        }
        if !state.screencast || state.frames.is_empty() {
            return None;
        }
        // The newest, as a browser that paints faster than it is asked.
        let last = state.frames.pop();
        state.frames.clear();
        last
    }

    fn can_play(&mut self, _tab: TabId, types: &[&str]) -> io::Result<Vec<String>> {
        let state = self.lock();
        Ok(types
            .iter()
            .map(|t| state.codecs.get(*t).cloned().unwrap_or_default())
            .collect())
    }

    fn events(&mut self) -> Vec<EngineEvent> {
        std::mem::take(&mut self.lock().events)
    }
}
