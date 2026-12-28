//! [`ChromeBackend`]: the [`Engine`] over rs-rich-embed's `ChromeEngine`,
//! speaking the DevTools protocol through `DevTools::call` and
//! `DevTools::listen`.
//!
//! - The page is read with `DOMSnapshot.captureSnapshot` and
//!   `Accessibility.getFullAXTree`, which the page cannot observe.
//! - One small script runs in an **isolated world** of our own
//!   ([`WORLD`]), never in the page's: a `MutationObserver`, a few event
//!   listeners and a slow sample of the form fields' values, which call a
//!   binding ([`BINDING`]) to say "something changed". The page cannot see
//!   the isolated world's globals or the binding.
//! - Clicks are real mouse events at the middle of the node's content
//!   quad. Text goes in as `Input.insertText`. Choosing a select's option
//!   and setting a range run in an isolated world, on the node itself.

use std::io::{self, ErrorKind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use rich_embed::{
    ChromeEngine, DevTools, DevToolsEvent, PageState, ScreencastFrame, ScreencastScope, WebEngine,
};
use serde_json::{Value, json};

use crate::Error;
use crate::engine::{
    Engine, EngineEvent, Format, Frame, HistoryStep, LiveRead, MediaOp, Metrics, PageAction,
    PageSnapshot, Playback, Rect, TabId,
};

mod source_formatting;

/// How long one DevTools call may take.
const CALL: Duration = Duration::from_secs(30);
/// How long a call of the tab's periodic work may take (a media element's
/// state, Chrome's view, a frame's capture, a live log's entries): a page
/// that hangs or whose renderer crashed holds the tab's frames no longer.
#[doc(hidden)]
pub const PERIODIC: Duration = Duration::from_secs(3);
/// How long each of a reading's calls may take: a large page's snapshot
/// takes hundreds of milliseconds.
#[doc(hidden)]
pub const READING: Duration = Duration::from_secs(10);

/// The isolated world Noctiluca's script runs in.
#[doc(hidden)]
pub const WORLD: &str = "noctiluca";
/// The binding the script calls when something changed.
#[doc(hidden)]
pub const BINDING: &str = "__noctilucaChanged";

/// The computed styles a snapshot asks for, in this order: the
/// [model](crate::model) reads them by position.
#[doc(hidden)]
pub const SNAPSHOT_STYLES: &[&str] = &[
    "display",
    "visibility",
    "color",
    "background-color",
    "font-weight",
    "font-style",
    "text-decoration-line",
    "white-space",
    "opacity",
    "background-image",
    "overflow-y",
    "flex-wrap",
    "clip",
    "clip-path",
    "position",
    "overflow-x",
    "overflow-clip-margin",
    "float",
    "background-position",
    "background-size",
];

/// The `prefers-color-scheme` a page is asked for on a terminal with this
/// background.
pub(crate) fn color_scheme(background: crate::adapt::Background) -> &'static str {
    match background {
        crate::adapt::Background::Dark => "dark",
        crate::adapt::Background::Light => "light",
    }
}

/// The script of the isolated world. It reports only that something
/// changed, at most every 50 ms, and never what: `''` for any change,
/// `'live'` when every change was inside a live log the tab has read
/// (then only those logs are read again, through [`LIVE_READ`]). The
/// field sample catches a value a page script sets with no event (a
/// password's value is left out of it).
///
/// Live logs are `role=log`, `aria-live` boxes, and scroll boxes the page
/// appends element children to. Their entries are kept by node, never by
/// text, with a revision that a change inside an entry moves; a read
/// sends only the entries whose revision the tab has not seen. A field's
/// value inside an entry is never read, and a log with controls (a link,
/// a button, a field) says so: the tab reads it from snapshots instead,
/// which bind its controls.
#[doc(hidden)]
pub const PING_SCRIPT: &str = r#"(function start(tries) {
  const ping = globalThis.__noctilucaChanged;
  if (globalThis.__noctilucaWatching) return;
  // The binding can arrive a moment after the world is made.
  if (typeof ping !== 'function') {
    if (tries < 100) setTimeout(() => start(tries + 1), 20);
    return;
  }
  globalThis.__noctilucaWatching = true;
  let queued = false, liveQueued = false;
  const changed = () => {
    if (queued) return;
    queued = true;
    setTimeout(() => { queued = false; try { ping(''); } catch (e) {} }, 50);
  };
  const liveChanged = () => {
    if (queued || liveQueued) return;
    liveQueued = true;
    setTimeout(() => { liveQueued = false; if (!queued) try { ping('live'); } catch (e) {} }, 50);
  };
  const live = { known: new WeakSet(), appended: new Set(), ids: new WeakMap(),
                 revs: new WeakMap(), sent: new WeakMap(), roots: new WeakMap(),
                 next: 1, count: 0 };
  globalThis.__noctilucaLive = live;
  const style = el => getComputedStyle(el);
  const shows = el => el.checkVisibility
    ? el.checkVisibility({ visibilityProperty: true, opacityProperty: true })
    : el.getClientRects().length > 0;
  const isLog = el => {
    const role = (el.getAttribute('role') || '').toLowerCase().split(/\s+/);
    const said = (el.getAttribute('aria-live') || '').trim();
    return role.includes('log') || said === 'polite' || said === 'assertive' || live.appended.has(el);
  };
  const boxOf = node => {
    let el = node && (node.nodeType === 1 ? node : node.parentElement);
    for (; el && el !== document.body && el !== document.documentElement; el = el.parentElement)
      if (isLog(el)) return el;
    return null;
  };
  const skipped = /^(SCRIPT|STYLE|TEMPLATE|NOSCRIPT|HEAD|TITLE|META|LINK)$/;
  const elements = el => [...el.children].filter(c => !skipped.test(c.tagName) && shows(c));
  const texty = el => [...el.childNodes].some(n => n.nodeType === 3 && n.nodeValue.trim() !== '');
  // The box the entries are in: the log, or the one box it wraps them in,
  // alone or beside a few that hold little (a greeting, a spacer): the one
  // with many children where the others have few (see `holder` in the model).
  live.root = box => {
    let at = box;
    for (let depth = 0; depth < 32; depth++) {
      const mine = elements(at);
      if (texty(at)) break;
      let only = mine.length === 1 ? mine[0] : null;
      if (!only && mine.length > 1) {
        const counts = mine.map(c => elements(c).length);
        const most = Math.max(...counts);
        if (most >= 8 && counts.filter(n => n === most).length === 1 &&
            counts.every(n => n === most || n * 4 <= most) && most >= 3 * mine.length)
          only = mine[counts.indexOf(most)];
      }
      if (!only) break;
      const theirs = elements(only);
      if (!theirs.length || texty(only) || theirs.some(g => style(g).display.startsWith('inline'))) break;
      at = only;
    }
    return at;
  };
  // The entry box, once found, stays while it is in the log: the counts
  // above move as a chat grows and a banner comes and goes beside its
  // list, and stepping back up made the whole list one entry (#891).
  // Found deeper, it moves down; replaced, it is found again.
  live.rootOf = box => {
    const found = live.root(box), kept = live.roots.get(box);
    const root = kept && kept !== found && found.contains(kept) ? kept : found;
    live.roots.set(box, root);
    return root;
  };
  const entryOf = (box, node) => {
    const root = live.rootOf(box);
    let at = node;
    while (at && at.parentNode !== root) at = at.parentNode;
    return at && at.nodeType === 1 ? at : null;
  };
  const idOf = el => {
    let id = live.ids.get(el);
    if (!id) { id = live.next++; live.ids.set(el, id); }
    return id;
  };
  // An entry's runs, at most 2,000 nodes of it: its last, the newest
  // lines of an entry that holds many.
  const runs = entry => {
    const out = [];
    let budget = 2000;
    const walk = n => {
      if (--budget < 0) return;
      if (n.nodeType === 3) {
        const css = style(n.parentElement);
        out.push({ t: n.nodeValue, c: css.color,
                   b: Number(css.fontWeight) >= 600, i: css.fontStyle !== 'normal' });
        return;
      }
      if (n.nodeType !== 1 || skipped.test(n.tagName) || /^(INPUT|TEXTAREA|SELECT)$/.test(n.tagName)) return;
      if (!shows(n)) return;
      if (n.tagName === 'IMG') {
        const r = n.getBoundingClientRect();
        out.push({ img: { src: n.currentSrc || n.getAttribute('src') || '', alt: n.getAttribute('alt'),
                          w: r.width, h: r.height,
                          hidden: !!n.closest('[aria-hidden="true"]') ||
                                  /^(presentation|none)$/.test(n.getAttribute('role') || '') } });
        return;
      }
      if (n.tagName === 'BR') { out.push({ t: '\n' }); return; }
      for (let c = n.lastChild; c; c = c.previousSibling) walk(c);
    };
    walk(entry);
    return out.reverse();
  };
  // A link, a button or a field anywhere in the log: it has controls, which
  // only a snapshot reads with their bindings.
  const CONTROLS = 'a[href],button,input,select,textarea,summary,[role=button],[role=link],' +
                   '[role=menuitem],[role=checkbox],[role=switch],[tabindex]:not([tabindex="-1"])';
  // Every entry's key in order, and the runs of those the tab has not seen.
  live.read = (box, full) => {
    live.known.add(box);
    let sent = live.sent.get(box);
    if (!sent || full) { sent = new Map(); live.sent.set(box, sent); }
    const root = live.rootOf(box);
    const tail = elements(root).slice(-500);
    const top = box.getBoundingClientRect().top;
    const order = [], fresh = [], keep = new Map();
    let first = null;
    for (const el of tail) {
      const id = idOf(el), rev = live.revs.get(el) || 0;
      order.push(id);
      if (sent.get(id) !== rev) fresh.push([id, runs(el)]);
      keep.set(id, rev);
      if (first === null && el.getBoundingClientRect().bottom > top + 1) first = id;
    }
    live.sent.set(box, keep);
    return { order, fresh, first, interactive: !!root.querySelector(CONTROLS) };
  };
  live.boxes = () => [...live.appended].filter(el => el.isConnected);
  // Whether every change is inside a live log the tab has read; entries
  // that changed get a new revision. A scroll box the page appends
  // elements to becomes a log, and the tab learns of it by a full read:
  // not while the parser builds the page (it appends every box's
  // children), and not a shelf that scrolls only sideways (a carousel,
  // whose overflow-y computes to auto beside its overflow-x).
  const sort = records => {
    let all = true;
    for (const r of records) {
      const target = r.target;
      if (r.type === 'childList' && target.nodeType === 1 && r.nextSibling === null &&
          document.readyState !== 'loading' &&
          !live.appended.has(target) && !isLog(target) &&
          target !== document.documentElement && target !== document.body &&
          [...r.addedNodes].some(n => n.nodeType === 1)) {
        const overflow = style(target).overflowY;
        const sideways = target.scrollWidth > target.clientWidth + 1 &&
          target.scrollHeight <= target.clientHeight + 1;
        if ((overflow === 'auto' || overflow === 'scroll') && !sideways) {
          live.appended.add(target);
          live.count++;
          all = false;
          continue;
        }
      }
      const box = boxOf(target);
      if (!box || !live.known.has(box)) { all = false; continue; }
      const entry = entryOf(box, target);
      if (entry) live.revs.set(entry, (live.revs.get(entry) || 0) + 1);
    }
    return all;
  };
  new MutationObserver(records => { if (sort(records)) liveChanged(); else changed(); })
    .observe(document, { subtree: true, childList: true, attributes: true, characterData: true });
  // A picture loading inside a live log the tab has read changes only
  // its entry.
  const event = e => {
    const box = e.type === 'load' && boxOf(e.target);
    if (box && live.known.has(box)) {
      const entry = entryOf(box, e.target);
      if (entry) live.revs.set(entry, (live.revs.get(entry) || 0) + 1);
      liveChanged();
    } else changed();
  };
  for (const type of ['input', 'change', 'load', 'toggle', 'play', 'playing', 'pause', 'ended',
                      'volumechange', 'seeked', 'loadedmetadata'])
    document.addEventListener(type, event, true);
  // The layout can move with no change to the DOM: web fonts arriving, a
  // box resized by a script's styles, content shifted by what loaded
  // above it. Each says so too.
  try {
    if (document.fonts) {
      document.fonts.addEventListener('loadingdone', changed);
      document.fonts.ready.then(changed, () => {});
    }
    if (typeof ResizeObserver === 'function') {
      const sizes = new ResizeObserver(changed);
      sizes.observe(document.documentElement);
      if (document.body) sizes.observe(document.body);
    }
    if (typeof PerformanceObserver === 'function')
      new PerformanceObserver(changed).observe({ type: 'layout-shift', buffered: true });
  } catch (e) {}
  let last = '';
  setInterval(() => {
    const fields = document.querySelectorAll('input,select,textarea');
    let sample = '';
    for (let i = 0; i < fields.length && i < 2000; i++) {
      const f = fields[i];
      if (f.type === 'password') continue;
      sample += (f.checked ? '1' : '0') + (f.selectedIndex ?? '') + ':' + f.value + '\u0000';
    }
    if (sample !== last) { last = sample; changed(); }
  }, 500);
  changed();
})(0)"#;

/// Seek a media element by `d` seconds, within what it can seek: its
/// seekable ranges, else its duration. Paused stays paused.
#[doc(hidden)]
pub const SEEK_SCRIPT: &str = "function(d) { \
  if (typeof d !== 'number' || !isFinite(d)) throw new Error('A seek needs a number of seconds.'); \
  if (this.readyState < 1) throw new Error('The media cannot seek yet.'); \
  const s = this.seekable; let lo = 0, hi = isFinite(this.duration) ? this.duration : this.currentTime; \
  if (s && s.length) { lo = s.start(0); hi = s.end(s.length - 1); } \
  this.currentTime = Math.min(hi, Math.max(lo, this.currentTime + d)); }";

/// What the browser can play: `canPlayType` for each of `TYPES` (a JSON
/// array), on a video element that is never added to the page.
#[doc(hidden)]
pub const CAN_PLAY_SCRIPT: &str = "(() => { const v = document.createElement('video'); return TYPES.map(t => v.canPlayType(t)); })()";

/// Read a live log's entries in the isolated world, with the log's node
/// as `this` (see [`PING_SCRIPT`]).
#[doc(hidden)]
pub const LIVE_READ: &str = "function(full) { const live = globalThis.__noctilucaLive; return live ? live.read(this, full) : null; }";

/// The object group of a live read's handles, released after each.
const LIVE_GROUP: &str = "noctiluca-live";

/// The CSS pixels one cell stands for: the page is laid out at the
/// terminal's size times this. Narrower than rs-rich-embed's 10 x 20,
/// so a proportional 16 px font's average glyph is about one cell, and a
/// line of Chrome's is about one row.
#[doc(hidden)]
pub const CELL: (u32, u32) = (8, 18);

/// How long a peek ([`Engine::peek`]) stays after the page's second
/// animation frame there, and the longest it stays when no frame comes,
/// in milliseconds.
const PEEK_AFTER: u32 = 20;
const PEEK_MOST: u32 = 250;

/// How the browser is started: [`ChromeBackend::start`]'s options.
///
/// ```
/// use noctiluca::cdp::ChromeOptions;
///
/// let options = ChromeOptions::new(100, 40).audio(true).no_js(true);
/// assert_eq!(options.size(), (100, 40));
/// ```
#[derive(Clone, Debug, Default)]
pub struct ChromeOptions {
    binary: Option<PathBuf>,
    audio: bool,
    profile: Option<PathBuf>,
    no_js: bool,
    transparent: bool,
    /// More switches for Chrome: only `--ssh`'s proxy ([`crate::ssh`]).
    /// rs-rich-embed passes only the switches on its list.
    switches: Vec<String>,
    columns: u16,
    rows: u16,
}

impl ChromeOptions {
    /// The defaults, with the page laid out at `columns` x `rows` cells.
    pub fn new(columns: u16, rows: u16) -> ChromeOptions {
        ChromeOptions {
            columns,
            rows,
            ..ChromeOptions::default()
        }
    }

    /// The browser to run; else the one found ([`find_chrome`]).
    #[must_use]
    pub fn binary(mut self, binary: impl Into<PathBuf>) -> ChromeOptions {
        self.binary = Some(binary.into());
        self
    }

    /// Let pages play sound. Off by default.
    #[must_use]
    pub fn audio(mut self, on: bool) -> ChromeOptions {
        self.audio = on;
        self
    }

    /// A kept profile directory, opt-in (else a temporary one, removed when
    /// the browser ends). An existing directory that other users can enter,
    /// or that is not the user's, is refused.
    #[must_use]
    pub fn profile(mut self, dir: impl Into<PathBuf>) -> ChromeOptions {
        self.profile = Some(dir.into());
        self
    }

    /// Turn the page's script off.
    #[must_use]
    pub fn no_js(mut self, on: bool) -> ChromeOptions {
        self.no_js = on;
        self
    }

    /// Chrome's default background transparent, not white: where a page
    /// sets none, its captured pixels keep their alpha (`--transparent`).
    #[must_use]
    pub fn transparent(mut self, on: bool) -> ChromeOptions {
        self.transparent = on;
        self
    }

    /// The page's size in cells (at least 20 x 5).
    pub fn size(&self) -> (u16, u16) {
        (self.columns, self.rows)
    }

    /// `--ssh`'s switches.
    #[must_use]
    pub(crate) fn switches(mut self, switches: Vec<String>) -> ChromeOptions {
        self.switches = switches;
        self
    }
}

/// The browser to use when none is named: a system Chrome first, for its
/// codecs (decision 5), then rs-rich-embed's search (Chromium, Chrome for
/// Testing on `PATH`, Edge).
pub fn find_chrome() -> Option<PathBuf> {
    const SYSTEM: &[&str] = &[
        "/usr/bin/google-chrome-stable",
        "/usr/bin/google-chrome",
        "/opt/google/chrome/chrome",
        "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
        r"C:\Program Files\Google\Chrome\Application\chrome.exe",
        r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
    ];
    SYSTEM
        .iter()
        .map(PathBuf::from)
        .find(|path| path.is_file())
        .or_else(ChromeEngine::find)
}

/// A shorter wait for a backend's calls, until it is dropped
/// ([`ChromeBackend::waiting`]).
struct Wait {
    wait: Arc<AtomicU64>,
    before: u64,
}

impl Drop for Wait {
    fn drop(&mut self) {
        self.wait.store(self.before, Ordering::Relaxed);
    }
}

/// Whether this process runs as root, where Chrome refuses its sandbox.
#[cfg(unix)]
#[allow(unsafe_code)] // geteuid has no preconditions and cannot fail.
fn running_as_root() -> bool {
    // SAFETY: geteuid reads the process's own id.
    unsafe { libc::geteuid() == 0 }
}

/// Whether this process runs as root: never, off Unix.
#[cfg(not(unix))]
fn running_as_root() -> bool {
    false
}

/// The [`Engine`] over a headless Chrome, sandboxed, through rs-rich-embed.
///
/// It owns its browser: dropping it ends Chrome and removes the temporary
/// profile, on a short-lived thread that can outlive the drop. A program
/// that exits right after calls [`stop_all`](crate::stop_all) first, which
/// waits for it. `Send`, not `Sync`: one thread drives it.
pub struct ChromeBackend {
    model_scope: Option<ScreencastScope>,
    /// The capture scope of the reading out on the reader's thread, by its
    /// number ([`Engine::begin_read`]), and the last number given.
    read_scope: Option<(u64, ScreencastScope)>,
    reads: u64,
    engine: ChromeEngine,
    devtools: DevTools,
    events: Receiver<DevToolsEvent>,
    /// The execution context of the isolated world that pings, from its
    /// last ping: live logs are read in it, where their state is.
    world: Option<i64>,
    /// What a new browser is set up with: `--no-js`, `--transparent`.
    no_js: bool,
    transparent: bool,
    /// How long a call waits now, in milliseconds: [`CALL`], or less
    /// while the tab's periodic work runs ([`Wait`]).
    wait: Arc<AtomicU64>,
    /// The browser's pages by this engine's ids, and the one in front
    /// ([`Engine::tab_open`]).
    pages: Vec<(u64, rich_embed::PageId)>,
    front: u64,
    next_page: u64,
}

impl std::fmt::Debug for ChromeBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The browser and its options; not the DevTools channel.
        f.debug_struct("ChromeBackend")
            .field("engine", &self.engine)
            .field("no_js", &self.no_js)
            .field("transparent", &self.transparent)
            .field("reads", &self.reads)
            .finish_non_exhaustive()
    }
}

impl ChromeBackend {
    /// Start the browser and set up the isolated world.
    ///
    /// # Errors
    ///
    /// [`Error::NoBrowser`] when none is named and none is found;
    /// [`Error::Sandbox`] when it will not start as root;
    /// [`Error::Browser`] when it fails to start otherwise.
    pub fn start(options: ChromeOptions) -> Result<ChromeBackend, Error> {
        let binary = options
            .binary
            .clone()
            .or_else(find_chrome)
            .ok_or(Error::NoBrowser)?;
        ChromeBackend::start_with(binary, options).map_err(|error| {
            if running_as_root() {
                Error::Sandbox(error)
            } else {
                Error::Browser(error)
            }
        })
    }

    fn start_with(binary: PathBuf, options: ChromeOptions) -> io::Result<ChromeBackend> {
        // Noctiluca reads the page, not its pixels: no screencast, so
        // Chrome encodes no frame and the engine decodes none. It runs only
        // while a video plays, on demand: Chrome paints the next frame
        // once the last is taken.
        // On Windows, DevTools listens on a port of 127.0.0.1, which the
        // privacy guide documents; Linux and macOS use a pipe.
        let mut engine = ChromeEngine::new()
            .allow_debugging_port(true)
            .audio(options.audio)
            .cell_pixels(CELL.0, CELL.1)
            .screencast(false)
            .screencast_on_demand(true);
        engine = engine.binary(binary);
        if let Some(dir) = options.profile {
            engine = engine.profile(dir);
        }
        if !options.switches.is_empty() {
            engine = engine.args(options.switches.clone());
        }
        engine.resize(options.columns.max(20), options.rows.max(5))?;
        let devtools = engine.devtools()?;
        let events = devtools.listen(&[
            "Runtime.bindingCalled",
            "Page.frameNavigated",
            "Page.loadEventFired",
            "Browser.downloadWillBegin",
            "Browser.downloadProgress",
            "Page.windowOpen",
            "RichEmbed.dialogAnswered",
        ]);
        if crate::trace::on() {
            trace_screencast(&devtools);
        }
        let backend = ChromeBackend {
            model_scope: None,
            read_scope: None,
            reads: 0,
            engine,
            devtools,
            events,
            world: None,
            wait: Arc::new(AtomicU64::new(CALL.as_millis() as u64)),
            no_js: options.no_js,
            transparent: options.transparent,
            pages: Vec::new(),
            front: 0,
            next_page: 1,
        };
        backend.set_up()?;
        Ok(backend)
    }

    /// The browser's side of the isolated world: the binding, the script
    /// and the switches. A restarted browser has none of them.
    fn set_up(&self) -> io::Result<()> {
        let devtools = &self.devtools;
        // A binding's calls are reported only while the Runtime domain is
        // on (measured: without it, no ping ever arrives).
        devtools.call("Runtime.enable", json!({}), CALL)?;
        devtools.call(
            "Runtime.addBinding",
            json!({"name": BINDING, "executionContextName": WORLD}),
            CALL,
        )?;
        devtools.call(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({"source": PING_SCRIPT, "worldName": WORLD, "runImmediately": true}),
            CALL,
        )?;
        if self.no_js {
            devtools.call(
                "Emulation.setScriptExecutionDisabled",
                json!({"value": true}),
                CALL,
            )?;
        }
        if self.transparent {
            devtools.call(
                "Emulation.setDefaultBackgroundColorOverride",
                json!({"color": {"r": 0, "g": 0, "b": 0, "a": 0}}),
                CALL,
            )?;
        }
        // The page is asked for the scheme the terminal has
        // (`prefers-color-scheme`): a site with a dark theme gives it on a
        // dark terminal, so its pictures and its pixels match what is
        // around them, and its text colours are chosen for a dark ground.
        // A Chrome that refuses is left as it is: the page still reads.
        let _ = devtools.call(
            "Emulation.setEmulatedMedia",
            json!({"features": [{
                "name": "prefers-color-scheme",
                "value": color_scheme(crate::adapt::background()),
            }]}),
            CALL,
        );
        Ok(())
    }

    /// Start a new browser if the last one has gone, set up as
    /// [`start`](Self::start) set the first one up, before a navigation
    /// goes to it. Its history carries on (rs-rich-embed's
    /// `ChromeEngine::restart`).
    fn revive(&mut self) -> io::Result<()> {
        if !self.engine.ended() {
            return Ok(());
        }
        self.engine.restart()?;
        // The pages in the background went with the browser.
        self.pages.clear();
        self.world = None;
        self.model_scope = None;
        self.read_scope = None;
        self.set_up()
    }

    /// The page's DevTools, for this crate's own calls.
    pub(crate) fn devtools(&self) -> &DevTools {
        &self.devtools
    }

    fn capture_region(&self, region: Rect, format: Format) -> io::Result<Frame> {
        self.capture_clip(region, format, true)
    }

    /// Pixels of `region` of the document; `beyond`: also where the
    /// viewport does not hold it, for which the browser lays the page out
    /// for a larger window for a moment.
    fn capture_clip(&self, region: Rect, format: Format, beyond: bool) -> io::Result<Frame> {
        let result = self.call(
            "Page.captureScreenshot",
            json!({
                "format": match format { Format::Png => "png", Format::Jpeg => "jpeg" },
                "clip": {"x": region.x, "y": region.y, "width": region.width,
                         "height": region.height, "scale": 1},
                "captureBeyondViewport": beyond,
            }),
        )?;
        let bytes = result["data"]
            .as_str()
            .and_then(base64_decode)
            .ok_or_else(|| io::Error::other("a capture that is not base64"))?;
        Ok(Frame { format, bytes })
    }

    /// [`Engine::capture_shown`]: scroll, wait for the page to paint
    /// there (as [`Engine::peek`] does), take the viewport's own pixels of
    /// `region`, and scroll back, whatever the capture came to.
    fn capture_scrolled(&self, region: Rect, to: f64, format: Format) -> io::Result<Frame> {
        let context = self.world()?;
        let expression = format!(
            "(async () => {{ const back = window.scrollY; \
               if (Math.abs(back - {to}) >= 1) {{ \
                 window.scrollTo({{top: {to}, behavior: 'instant'}}); \
                 await new Promise(done => {{ \
                   requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(done, {PEEK_AFTER}))); \
                   setTimeout(done, {PEEK_MOST}); }}); }} \
               return [back, window.scrollY, window.innerHeight]; }})()"
        );
        let scrolled = self.call(
            "Runtime.evaluate",
            json!({"expression": expression, "contextId": context,
                   "awaitPromise": true, "returnByValue": true}),
        )?;
        let at = |n: usize| scrolled["result"]["value"][n].as_f64();
        let (Some(back), Some(top), Some(height)) = (at(0), at(1), at(2)) else {
            return Err(io::Error::other("the page did not say where it is"));
        };
        // The viewport's own pixels: no larger window, so no new layout.
        let held = region.y >= top - 0.5 && region.bottom() <= top + height + 0.5;
        let result = if held {
            self.capture_clip(region, format, false)
        } else {
            Err(io::Error::new(
                ErrorKind::Unsupported,
                "the viewport does not hold the region",
            ))
        };
        if (top - back).abs() >= 1.0 {
            let _ = self.call(
                "Runtime.evaluate",
                json!({"expression": format!("window.scrollTo({{top: {back}, behavior: 'instant'}})"),
                       "contextId": context}),
            );
        }
        result
    }

    fn call(&self, method: &str, params: Value) -> io::Result<Value> {
        let wait = Duration::from_millis(self.wait.load(Ordering::Relaxed));
        traced(&self.devtools, method, params, wait, "tab")
    }

    /// Each call waits at most `timeout` until the [`Wait`] is dropped.
    fn waiting(&self, timeout: Duration) -> Wait {
        let wait = self.wait.clone();
        let before = wait.load(Ordering::Relaxed);
        wait.store(before.min(timeout.as_millis() as u64), Ordering::Relaxed);
        Wait { wait, before }
    }

    /// A fresh isolated world in the main frame, for one action.
    fn world(&self) -> io::Result<i64> {
        world_through(&|method, args| self.call(method, args))
    }

    /// The node as an object of `context`.
    fn resolve(&self, node: i64, context: i64) -> io::Result<String> {
        let object = self.call(
            "DOM.resolveNode",
            json!({"backendNodeId": node, "executionContextId": context}),
        )?;
        object["object"]["objectId"]
            .as_str()
            .map(str::to_string)
            .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "the node is gone"))
    }

    /// Run `function` with the node as `this`, in an isolated world, with
    /// `arguments` (CDP call arguments). A thrown error is an error.
    fn call_on(&self, node: i64, function: &str, arguments: Vec<Value>) -> io::Result<Value> {
        let context = self.world()?;
        let object = self.resolve(node, context)?;
        self.call_on_object(&object, function, arguments)
    }

    fn call_on_object(
        &self,
        object: &str,
        function: &str,
        arguments: Vec<Value>,
    ) -> io::Result<Value> {
        let result = self.call(
            "Runtime.callFunctionOn",
            // As the user's own gesture, so a play the user asked for is
            // not refused as autoplay; promises are awaited.
            json!({"objectId": object, "functionDeclaration": function,
                   "arguments": arguments, "returnByValue": true,
                   "userGesture": true, "awaitPromise": true}),
        )?;
        if let Some(details) = result.get("exceptionDetails") {
            let text = details["exception"]["description"]
                .as_str()
                .or_else(|| details["text"].as_str())
                .unwrap_or("the page refused");
            let first = text.lines().next().unwrap_or(text);
            return Err(io::Error::other(crate::clean::clean(
                first.trim_start_matches("Error: "),
            )));
        }
        Ok(result["result"]["value"].clone())
    }

    fn click(&self, node: i64) -> io::Result<()> {
        // Not every node can scroll (an inline box can); a refusal is not
        // fatal, the quads say whether it can be clicked.
        let _ = self.call("DOM.scrollIntoViewIfNeeded", json!({"backendNodeId": node}));
        let quads = self.call("DOM.getContentQuads", json!({"backendNodeId": node}))?;
        let quad = quads["quads"][0]
            .as_array()
            .filter(|q| q.len() == 8)
            .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "the node is not on screen"))?;
        let at = |i: usize| quad[i].as_f64().unwrap_or(0.0);
        let x = (at(0) + at(2) + at(4) + at(6)) / 4.0;
        let y = (at(1) + at(3) + at(5) + at(7)) / 4.0;
        self.mouse_click(x, y)
    }

    /// A click `x`, `y` CSS pixels into the node's border box, kept inside
    /// it: a picture's or a canvas's own pixel (#819).
    fn click_at(&self, node: i64, x: f64, y: f64) -> io::Result<()> {
        let _ = self.call("DOM.scrollIntoViewIfNeeded", json!({"backendNodeId": node}));
        let model = self.call("DOM.getBoxModel", json!({"backendNodeId": node}))?;
        let quad = model["model"]["border"]
            .as_array()
            .filter(|q| q.len() == 8)
            .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "the node is not on screen"))?;
        let at = |i: usize| quad[i].as_f64().unwrap_or(0.0);
        let (left, top) = (at(0).min(at(6)), at(1).min(at(3)));
        let (right, bottom) = (at(2).max(at(4)), at(5).max(at(7)));
        let (x, y) = crate::layout::inside(left, top, right, bottom, x, y);
        self.mouse_click(x, y)
    }

    /// A left click at `x`, `y` of the viewport, as real input: moved
    /// there, pressed and let go.
    fn mouse_click(&self, x: f64, y: f64) -> io::Result<()> {
        for (kind, buttons) in [("mouseMoved", 0), ("mousePressed", 1), ("mouseReleased", 0)] {
            let mut event = json!({"type": kind, "x": x, "y": y, "modifiers": 0});
            if kind != "mouseMoved" {
                event["button"] = json!("left");
                event["clickCount"] = json!(1);
            }
            event["buttons"] = json!(buttons);
            self.call("Input.dispatchMouseEvent", event)?;
        }
        Ok(())
    }

    fn set_value(&self, node: i64, value: &str) -> io::Result<()> {
        self.call("DOM.focus", json!({"backendNodeId": node}))?;
        self.call_on(
            node,
            "function() { if (this.select) { this.select(); } else { \
               const r = document.createRange(); r.selectNodeContents(this); \
               const s = getSelection(); s.removeAllRanges(); s.addRange(r); } }",
            vec![],
        )?;
        if value.is_empty() {
            for kind in ["rawKeyDown", "keyUp"] {
                self.call(
                    "Input.dispatchKeyEvent",
                    json!({"type": kind, "key": "Delete", "windowsVirtualKeyCode": 46}),
                )?;
            }
        } else {
            self.call("Input.insertText", json!({"text": value}))?;
        }
        self.call_on(
            node,
            "function() { this.dispatchEvent(new Event('change', {bubbles: true})); }",
            vec![],
        )?;
        Ok(())
    }

    fn select_option(&self, select: i64, option: i64) -> io::Result<()> {
        let context = self.world()?;
        let select = self.resolve(select, context)?;
        let option = self.resolve(option, context)?;
        self.call_on_object(
            &option,
            "function(select) { \
               if (this.closest('select') !== select) throw new Error('That option is not in that select.'); \
               if (this.disabled || (this.parentElement && this.parentElement.disabled)) \
                 throw new Error('That option is disabled.'); \
               if (select.disabled) throw new Error('That select is disabled.'); \
               this.selected = true; \
               select.dispatchEvent(new Event('input', {bubbles: true})); \
               select.dispatchEvent(new Event('change', {bubbles: true})); }",
            vec![json!({"objectId": select})],
        )?;
        Ok(())
    }
}

/// A fresh isolated world in the main frame, through `call`.
fn world_through(call: &dyn Fn(&str, Value) -> io::Result<Value>) -> io::Result<i64> {
    let tree = call("Page.getFrameTree", json!({}))?;
    let frame = tree["frameTree"]["frame"]["id"]
        .as_str()
        .ok_or_else(|| io::Error::other("no main frame"))?
        .to_string();
    let world = call(
        "Page.createIsolatedWorld",
        json!({"frameId": frame, "worldName": format!("{WORLD}-act")}),
    )?;
    world["executionContextId"]
        .as_i64()
        .ok_or_else(|| io::Error::other("no isolated world"))
}

/// The page's snapshot and accessibility tree, through `call`: on the
/// tab's thread or the reader's. The caller checks its capture scope.
fn snapshot_through(call: &dyn Fn(&str, Value) -> io::Result<Value>) -> io::Result<PageSnapshot> {
    let context = world_through(call)
        .ok()
        .filter(|&context| source_formatting::begin(&call, context).is_ok());
    let at = crate::trace::start();
    let captured = call(
        "DOMSnapshot.captureSnapshot",
        json!({"computedStyles": SNAPSHOT_STYLES, "includeDOMRects": true,
               "includePaintOrder": true}),
    );
    let dom_ms = crate::trace::ms(at);
    let mut dom = match captured {
        Ok(dom) => dom,
        Err(error) => {
            if let Some(context) = context {
                source_formatting::finish(&call, context, &mut Value::Null);
            }
            return Err(error);
        }
    };
    // The page reads without its AX tree when Chrome refuses one.
    let at = crate::trace::start();
    let ax = call("Accessibility.getFullAXTree", json!({})).unwrap_or(Value::Null);
    if crate::trace::on() {
        trace_snapshot(&dom, &ax, dom_ms, crate::trace::ms(at));
    }
    if let Some(context) = context {
        source_formatting::finish(&call, context, &mut dom);
    }
    Ok(PageSnapshot { dom, ax })
}

/// A media element's playback, as [`playback_of`] reads it.
const PLAYBACK_READ: &str = "function() { return [this.paused, this.muted, this.volume, \
    this.currentTime, isFinite(this.duration) ? this.duration : -1, this.ended, \
    this.readyState, this.error !== null, this.duration === Infinity, \
    (this.networkState === 0 || this.networkState === 3) && !this.currentSrc && !this.srcObject]; }";

/// The playback [`PLAYBACK_READ`] returned.
fn playback_of(value: &Value) -> Playback {
    let at = |i: usize| value.get(i).cloned().unwrap_or(Value::Null);
    Playback {
        paused: at(0).as_bool().unwrap_or(true),
        muted: at(1).as_bool().unwrap_or(false),
        volume: at(2).as_f64().unwrap_or(1.0),
        time: at(3).as_f64().unwrap_or(0.0),
        duration: at(4).as_f64().filter(|d| *d >= 0.0),
        ended: at(5).as_bool().unwrap_or(false),
        ready: at(6).as_u64().unwrap_or(0).min(4) as u8,
        failed: at(7).as_bool().unwrap_or(false),
        live: at(8).as_bool().unwrap_or(false),
        empty: at(9).as_bool().unwrap_or(false),
    }
}

/// The objects the reader's thread makes, released after each read.
const READER_GROUP: &str = "noctiluca-reader";

/// What reads the page on the tab's reader thread ([`Engine::reader`]):
/// the page's DevTools, a snapshot's calls waiting at most [`READING`] and
/// a media element's [`PERIODIC`]; and the isolated world it reads media
/// in, made once and again when the page's document changes.
struct ChromeReader {
    devtools: DevTools,
    world: Option<i64>,
}

impl ChromeReader {
    /// `node`'s playback in the reader's isolated world.
    fn playback_in(&mut self, node: i64) -> io::Result<Playback> {
        let call = |method: &str, args| traced(&self.devtools, method, args, PERIODIC, "reader");
        let context = match self.world {
            Some(context) => context,
            None => world_through(&call)?,
        };
        let result = (|| {
            let object = call(
                "DOM.resolveNode",
                json!({"backendNodeId": node, "executionContextId": context,
                       "objectGroup": READER_GROUP}),
            )?;
            let object = object["object"]["objectId"]
                .as_str()
                .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "the node is gone"))?;
            call(
                "Runtime.callFunctionOn",
                json!({"objectId": object, "functionDeclaration": PLAYBACK_READ,
                       "returnByValue": true}),
            )
        })();
        let _ = call(
            "Runtime.releaseObjectGroup",
            json!({"objectGroup": READER_GROUP}),
        );
        let value = match result {
            Ok(value) if value.get("exceptionDetails").is_none() => value,
            Ok(_) => return Err(io::Error::other("the playback read failed")),
            Err(error) => {
                // Its world may have gone with a document: made again next.
                self.world = None;
                return Err(error);
            }
        };
        self.world = Some(context);
        Ok(playback_of(&value["result"]["value"]))
    }
}

impl crate::engine::PageReader for ChromeReader {
    fn snapshot(&mut self) -> io::Result<PageSnapshot> {
        snapshot_through(&|method, args| traced(&self.devtools, method, args, READING, "reader"))
    }

    fn playback(&mut self, node: i64) -> io::Result<Playback> {
        match self.playback_in(node) {
            Err(_) if self.world.is_none() => self.playback_in(node),
            answer => answer,
        }
    }
}

/// `method` through `devtools`; when tracing, a call that took 50 ms or
/// more writes a `cdp` line with its method, time and the thread (`tab`
/// or `reader`) that waited.
fn traced(
    devtools: &DevTools,
    method: &str,
    params: Value,
    wait: Duration,
    from: &str,
) -> io::Result<Value> {
    let at = crate::trace::start();
    let answer = devtools.call(method, params, wait);
    let ms = crate::trace::ms(at);
    if ms >= 50.0 {
        crate::trace::event(
            "cdp",
            json!({"method": method, "ms": ms, "from": from, "ok": answer.is_ok()}),
        );
    }
    Ok(answer?)
}

/// When tracing, a `chrome_frame` line for each screencast frame Chrome
/// sends, as the engine's thread reads it, with the time Chrome painted
/// it: a gap in these with none in Chrome's times is ours (the engine's
/// thread did not read), a gap in both is Chrome's.
fn trace_screencast(devtools: &DevTools) {
    let frames = devtools.listen(&["Page.screencastFrame"]);
    let _ = std::thread::Builder::new()
        .name("noctiluca-trace".into())
        .spawn(move || {
            for frame in frames {
                let meta = &frame.params["metadata"];
                crate::trace::event(
                    "chrome_frame",
                    json!({"painted": meta["timestamp"].as_f64(),
                           "w": meta["deviceWidth"].as_f64(), "h": meta["deviceHeight"].as_f64()}),
                );
            }
        });
}

/// The trace's line for a snapshot: its two calls' times and its size.
fn trace_snapshot(dom: &Value, ax: &Value, dom_ms: f64, ax_ms: f64) {
    let documents = dom["documents"].as_array().map_or(&[][..], Vec::as_slice);
    let count = |key: &str, list: &str| -> usize {
        documents
            .iter()
            .map(|d| d[key][list].as_array().map_or(0, Vec::len))
            .sum()
    };
    crate::trace::event(
        "snapshot",
        json!({"dom_ms": dom_ms, "ax_ms": ax_ms,
               "nodes": count("nodes", "nodeName"), "boxes": count("layout", "nodeIndex"),
               "documents": documents.len(),
               "ax_nodes": ax["nodes"].as_array().map_or(0, Vec::len)}),
    );
}

/// Standard base64, as DevTools sends captures.
#[doc(hidden)]
pub fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut buffer, mut bits) = (0u32, 0);
    for byte in text.bytes() {
        let value = match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            b'\r' | b'\n' => continue,
            _ => return None,
        };
        buffer = buffer << 6 | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    Some(out)
}

// The same check surrounds synchronous screenshot work: an event can arrive
// while DevTools is answering even when no invalidation was pending at entry.
/// The places a query is in the page's text nodes, each as `[x, y,
/// width, height, words]` in CSS pixels of the document: the first box of
/// the range over it, when it is drawn. At most 500. A read: it leaves
/// the page, its selection and its scroll as they were.
const FIND_SCRIPT: &str = r"q => {
  const out = [], range = document.createRange();
  const needle = q.toLowerCase().replace(/\s+/g, ' ');
  if (!needle) return out;
  // The box a text node's line is laid out in: its nearest ancestor that
  // is not inline. Text nodes next to each other in one such box are one
  // run of text, whatever inline markup splits them.
  const boxes = new Map();
  const boxOf = el => {
    const seen = [];
    let at = el;
    while (at && at.parentElement && !boxes.has(at)) {
      const display = getComputedStyle(at).display;
      if (display !== 'inline' && display !== 'contents') break;
      seen.push(at);
      at = at.parentElement;
    }
    const box = boxes.get(at) || at;
    for (const one of seen) boxes.set(one, box);
    return box;
  };
  // One run: its characters with white space collapsed as the page
  // shows it, and the node and offset each came from.
  const search = nodes => {
    const chars = [], from = [], offsets = [];
    for (const node of nodes) {
      const text = node.data;
      for (let i = 0; i < text.length; i++) {
        let c = text[i];
        if (/\s/.test(c)) {
          if (chars.length && chars[chars.length - 1] === ' ') continue;
          c = ' ';
        }
        chars.push(c); from.push(node); offsets.push(i);
      }
    }
    const lower = chars.map(c => {
      const l = c.toLowerCase();
      return l.length === 1 ? l : c;
    }).join('');
    let at = 0;
    while ((at = lower.indexOf(needle, at)) >= 0 && out.length < 500) {
      const last = at + needle.length - 1;
      range.setStart(from[at], offsets[at]);
      range.setEnd(from[last], offsets[last] + 1);
      // The match's first line: its boxes there, as one.
      let box = null;
      for (const r of range.getClientRects()) {
        if (!(r.width > 0 && r.height > 0)) continue;
        if (!box) { box = {x: r.x, y: r.y, right: r.right, bottom: r.bottom}; continue; }
        if (r.y >= box.bottom - 1 || r.bottom <= box.y + 1) continue;
        box.x = Math.min(box.x, r.x); box.right = Math.max(box.right, r.right);
        box.y = Math.min(box.y, r.y); box.bottom = Math.max(box.bottom, r.bottom);
      }
      if (box)
        out.push([box.x + scrollX, box.y + scrollY, box.right - box.x, box.bottom - box.y,
                  chars.slice(at, last + 1).join('')]);
      at = last + 1;
    }
  };
  const walker = document.createTreeWalker(document.body || document.documentElement,
                                           NodeFilter.SHOW_TEXT);
  let node, run = [], box = null;
  while ((node = walker.nextNode()) && out.length < 500) {
    const own = node.parentElement ? boxOf(node.parentElement) : null;
    if (own !== box) {
      if (run.length) search(run);
      run = []; box = own;
    }
    run.push(node);
  }
  if (run.length && out.length < 500) search(run);
  return out;
}";

fn capture_when_current<T>(
    current: impl Fn() -> bool,
    capture: impl FnOnce() -> io::Result<T>,
) -> io::Result<T> {
    let stale = || {
        io::Error::new(
            ErrorKind::WouldBlock,
            "model document or applied viewport changed",
        )
    };
    if !current() {
        return Err(stale());
    }
    let captured = capture()?;
    if !current() {
        return Err(stale());
    }
    Ok(captured)
}

impl crate::engine::sealed::Sealed for ChromeBackend {}
impl Engine for ChromeBackend {
    fn resize(&mut self, columns: u16, rows: u16) -> io::Result<()> {
        self.engine.resize(columns.max(20), rows.max(5))
    }

    fn open(&mut self, _tab: TabId, url: &str) -> io::Result<()> {
        self.revive()?;
        self.engine.open(url)
    }

    fn tab_open(&mut self, url: &str) -> io::Result<u64> {
        self.revive()?;
        if self.pages.is_empty() {
            self.pages.push((self.front, self.engine.page()));
        }
        // The page is made empty, set up, and only then sent to the
        // address: a setting applied while the address loads would miss
        // the start of the page (a script run before scripts are off).
        let page = self.engine.new_page("about:blank")?;
        let id = self.next_page;
        self.next_page += 1;
        self.pages.push((id, page));
        self.front = id;
        self.world = None;
        self.model_scope = None;
        self.read_scope = None;
        // The binding, the script and the switches are a page's own.
        self.set_up()?;
        self.engine.open(url)?;
        Ok(id)
    }

    fn tab_switch(&mut self, page: u64) -> io::Result<()> {
        if page == self.front {
            return Ok(());
        }
        let Some(&(_, target)) = self.pages.iter().find(|(id, _)| *id == page) else {
            return Err(io::Error::new(io::ErrorKind::NotFound, "no such page"));
        };
        if self.engine.ended() {
            return Err(io::Error::new(io::ErrorKind::NotFound, "the browser went"));
        }
        self.engine.activate_page(target)?;
        self.front = page;
        self.world = None;
        self.model_scope = None;
        self.read_scope = None;
        Ok(())
    }

    fn tab_close(&mut self, page: u64) -> io::Result<()> {
        let Some(at) = self.pages.iter().position(|(id, _)| *id == page) else {
            return Ok(());
        };
        let (_, target) = self.pages.remove(at);
        self.engine.close_page(target)
    }

    fn tab_front(&self) -> u64 {
        self.front
    }

    fn history(&mut self, _tab: TabId, step: HistoryStep) -> io::Result<()> {
        self.revive()?;
        match step {
            HistoryStep::Back => self.engine.back(),
            HistoryStep::Forward => self.engine.forward(),
            HistoryStep::Reload => self.engine.reload(),
        }
    }

    fn state(&self, _tab: TabId) -> PageState {
        self.engine.state()
    }

    fn snapshot(&mut self, _tab: TabId) -> io::Result<PageSnapshot> {
        let _wait = self.waiting(READING);
        let scope = self.engine.screencast_scope().ok_or_else(|| {
            io::Error::new(ErrorKind::WouldBlock, "viewport metrics not applied yet")
        })?;
        let snapshot = snapshot_through(&|method, args| self.call(method, args))?;
        if !self.engine.screencast_scope_is_current(&scope) {
            return Err(io::Error::new(
                ErrorKind::WouldBlock,
                "document or viewport changed during model read",
            ));
        }
        self.model_scope = Some(scope);
        Ok(snapshot)
    }

    fn reader(&mut self, _tab: TabId) -> Option<Box<dyn crate::engine::PageReader>> {
        Some(Box::new(ChromeReader {
            devtools: self.devtools.clone(),
            world: None,
        }))
    }

    fn begin_read(&mut self, _tab: TabId) -> io::Result<u64> {
        let scope = self.engine.screencast_scope().ok_or_else(|| {
            io::Error::new(ErrorKind::WouldBlock, "viewport metrics not applied yet")
        })?;
        self.reads += 1;
        self.read_scope = Some((self.reads, scope));
        Ok(self.reads)
    }

    fn adopt_read(&mut self, _tab: TabId, read: u64) -> bool {
        let Some((_, scope)) = self.read_scope.take().filter(|(n, _)| *n == read) else {
            return false;
        };
        if !self.engine.screencast_scope_is_current(&scope) {
            return false;
        }
        self.model_scope = Some(scope);
        true
    }

    fn capture(&mut self, _tab: TabId, region: Rect, format: Format) -> io::Result<Frame> {
        let _wait = self.waiting(PERIODIC);
        self.capture_region(region, format)
    }

    fn capture_model(&mut self, _tab: TabId, region: Rect, format: Format) -> io::Result<Frame> {
        let _wait = self.waiting(PERIODIC);
        capture_when_current(
            || {
                self.model_scope
                    .as_ref()
                    .is_some_and(|scope| self.engine.screencast_scope_is_current(scope))
            },
            || self.capture_region(region, format),
        )
    }

    fn capture_shown(
        &mut self,
        _tab: TabId,
        region: Rect,
        to: f64,
        format: Format,
    ) -> io::Result<Frame> {
        let _wait = self.waiting(PERIODIC);
        capture_when_current(
            || {
                self.model_scope
                    .as_ref()
                    .is_some_and(|scope| self.engine.screencast_scope_is_current(scope))
            },
            || self.capture_scrolled(region, to, format),
        )
    }

    fn act(&mut self, _tab: TabId, action: &PageAction) -> io::Result<()> {
        match action {
            PageAction::Click(node) => self.click(*node),
            PageAction::ClickAt { node, x, y } => self.click_at(*node, *x, *y),
            PageAction::ClickPoint { x, y } => self.mouse_click(*x, *y),
            PageAction::Key(key) => {
                for event in ChromeEngine::key_events(*key) {
                    self.call("Input.dispatchKeyEvent", event)?;
                }
                Ok(())
            }
            PageAction::Focus(node) => self
                .call("DOM.focus", json!({"backendNodeId": node}))
                .map(drop),
            PageAction::InsertText(text) => self
                .call("Input.insertText", json!({"text": text}))
                .map(drop),
            PageAction::SetValue { node, value } => self.set_value(*node, value),
            PageAction::SelectOption { select, option } => self.select_option(*select, *option),
            PageAction::SetRange { node, value } => self
                .call_on(
                    *node,
                    "function(v) { this.value = String(v); \
                       this.dispatchEvent(new Event('input', {bubbles: true})); \
                       this.dispatchEvent(new Event('change', {bubbles: true})); }",
                    vec![json!({"value": value})],
                )
                .map(drop),
            PageAction::Media { node, op } => {
                let (function, argument) = match op {
                    MediaOp::Play => (
                        "function() { return this.play().then(() => true); }",
                        json!(null),
                    ),
                    MediaOp::Pause => ("function() { this.pause(); }", json!(null)),
                    MediaOp::Mute(on) => ("function(on) { this.muted = on; }", json!(on)),
                    MediaOp::Volume(v) => (
                        "function(v) { this.volume = Math.min(1, Math.max(0, v)); }",
                        json!(v),
                    ),
                    MediaOp::Seek(d) => (SEEK_SCRIPT, json!(d)),
                };
                self.call_on(*node, function, vec![json!({"value": argument})])
                    .map(drop)
            }
            PageAction::ScrollBox { node, by } => self
                .call_on(
                    *node,
                    "function(by) { this.scrollBy({left: by, behavior: 'instant'}); }",
                    vec![json!({"value": by})],
                )
                .map(drop),
            PageAction::ScrollTo(y) => {
                let context = self.world()?;
                // Past the end is the end: the document's own height.
                let y = if y.is_finite() && *y < 1e12 {
                    format!("{y}")
                } else {
                    "document.scrollingElement.scrollHeight".to_string()
                };
                self.call(
                    "Runtime.evaluate",
                    // A jump, whatever `scroll-behavior` the page sets: an
                    // animated scroll paints frames between two rows.
                    json!({"expression": format!("window.scrollTo({{top: {y}, behavior: 'instant'}})"),
                           "contextId": context}),
                )
                .map(drop)
            }
            PageAction::Wheel(delta) => {
                // At the viewport's top left corner, inside it whatever its
                // size: the wheel scrolls what is under the pointer, and
                // the document when nothing under it scrolls.
                self.call(
                    "Input.dispatchMouseEvent",
                    json!({"type": "mouseWheel", "x": 4, "y": 4,
                           "deltaX": 0, "deltaY": delta, "modifiers": 0}),
                )
                .map(drop)
            }
        }
    }

    fn playback(&mut self, _tab: TabId, node: i64) -> io::Result<Playback> {
        let _wait = self.waiting(PERIODIC);
        let value = self.call_on(node, PLAYBACK_READ, vec![])?;
        Ok(playback_of(&value))
    }

    fn resource(&mut self, _tab: TabId, url: &str) -> io::Result<Vec<u8>> {
        let _wait = self.waiting(PERIODIC);
        let tree = self.call("Page.getFrameTree", json!({}))?;
        let frame = tree["frameTree"]["frame"]["id"]
            .as_str()
            .ok_or_else(|| io::Error::other("no main frame"))?
            .to_string();
        let result = self.call(
            "Page.getResourceContent",
            json!({"frameId": frame, "url": url}),
        )?;
        let content = result["content"].as_str().unwrap_or_default();
        let bytes = if result["base64Encoded"].as_bool() == Some(true) {
            base64_decode(content)
                .ok_or_else(|| io::Error::other("a resource that is not base64"))?
        } else {
            content.as_bytes().to_vec()
        };
        if bytes.is_empty() {
            return Err(io::Error::new(ErrorKind::NotFound, "an empty resource"));
        }
        Ok(bytes)
    }

    fn optional_resources(&mut self) -> Option<crate::engine::ResourceReader> {
        let devtools = self.devtools.clone();
        Some(Box::new(move |url| {
            let tree = devtools.call("Page.getFrameTree", json!({}), CALL)?;
            let frame = tree["frameTree"]["frame"]["id"]
                .as_str()
                .ok_or_else(|| io::Error::other("no main frame"))?;
            let result = devtools.call(
                "Page.getResourceContent",
                json!({"frameId":frame,"url":url}),
                CALL,
            )?;
            let content = result["content"].as_str().unwrap_or_default();
            let bytes = if result["base64Encoded"].as_bool() == Some(true) {
                base64_decode(content)
                    .ok_or_else(|| io::Error::other("a resource that is not base64"))?
            } else {
                content.as_bytes().to_vec()
            };
            if bytes.is_empty() {
                return Err(io::Error::new(ErrorKind::NotFound, "an empty resource"));
            }
            Ok(bytes)
        }))
    }

    fn image_ready(&mut self, _tab: TabId, node: i64) -> io::Result<bool> {
        let _wait = self.waiting(PERIODIC);
        let value = self.call_on(
            node,
            "function() { return !(this instanceof HTMLImageElement) || \
               (this.complete && this.naturalWidth > 0); }",
            vec![],
        )?;
        Ok(value.as_bool().unwrap_or(true))
    }

    fn image_failed(&mut self, _tab: TabId, node: i64) -> io::Result<bool> {
        let _wait = self.waiting(PERIODIC);
        let value = self.call_on(
            node,
            "function() { return this instanceof HTMLImageElement && this.complete && \
               this.naturalWidth === 0 && !!this.currentSrc; }",
            vec![],
        )?;
        Ok(value.as_bool().unwrap_or(false))
    }

    fn read_live(&mut self, _tab: TabId, node: i64, full: bool) -> io::Result<LiveRead> {
        let _wait = self.waiting(PERIODIC);
        let context = self
            .world
            .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "no live world yet"))?;
        let result = (|| {
            let object = self.call(
                "DOM.resolveNode",
                json!({"backendNodeId": node, "executionContextId": context,
                       "objectGroup": LIVE_GROUP}),
            )?;
            let object = object["object"]["objectId"]
                .as_str()
                .ok_or_else(|| io::Error::new(ErrorKind::NotFound, "the log is gone"))?;
            // Not as a user's gesture: a read must leave the page as it was.
            self.call(
                "Runtime.callFunctionOn",
                json!({"objectId": object, "functionDeclaration": LIVE_READ,
                       "arguments": [{"value": full}], "returnByValue": true}),
            )
        })();
        let _ = self.call(
            "Runtime.releaseObjectGroup",
            json!({"objectGroup": LIVE_GROUP}),
        );
        let value = result?;
        if value.get("exceptionDetails").is_some() {
            return Err(io::Error::other("the live read failed"));
        }
        let value = &value["result"]["value"];
        let key = |v: &Value| v.as_u64();
        Ok(LiveRead {
            order: value["order"]
                .as_array()
                .map(|all| all.iter().filter_map(key).collect())
                .unwrap_or_default(),
            fresh: value["fresh"]
                .as_array()
                .map(|all| {
                    all.iter()
                        .filter_map(|pair| Some((key(&pair[0])?, pair[1].clone())))
                        .collect()
                })
                .unwrap_or_default(),
            first_shown: key(&value["first"]),
            interactive: value["interactive"].as_bool().unwrap_or(false),
        })
    }

    fn wake_image(&mut self, _tab: TabId, node: i64) -> io::Result<()> {
        let _wait = self.waiting(PERIODIC);
        self.call_on(
            node,
            "function() { if (this instanceof HTMLImageElement && !this.complete && \
               this.loading === 'lazy') this.loading = 'eager'; }",
            vec![],
        )
        .map(drop)
    }

    fn peek(&mut self, _tab: TabId, y: f64) -> io::Result<()> {
        let _wait = self.waiting(PERIODIC);
        let context = self.world()?;
        // One call: the page is never left scrolled away, whatever comes
        // between two of ours. Two animation frames, so the page's
        // observers have seen the place and run (a frame computes the
        // intersections, their callbacks run after it), and a moment for
        // what they start; a page that paints no frame (hidden) ends on
        // the timer.
        // Past the end is the end: the document's own height.
        let y = if y.is_finite() && y < 1e12 {
            format!("{y}")
        } else {
            "document.scrollingElement.scrollHeight".to_string()
        };
        let expression = format!(
            "(async () => {{ const back = window.scrollY; \
               window.scrollTo({{top: {y}, behavior: 'instant'}}); \
               await new Promise(done => {{ \
                 requestAnimationFrame(() => requestAnimationFrame(() => setTimeout(done, {PEEK_AFTER}))); \
                 setTimeout(done, {PEEK_MOST}); }}); \
               window.scrollTo({{top: back, behavior: 'instant'}}); }})()"
        );
        self.call(
            "Runtime.evaluate",
            json!({"expression": expression, "contextId": context, "awaitPromise": true}),
        )
        .map(drop)
    }

    fn find_text(&mut self, _tab: TabId, query: &str) -> io::Result<Vec<(Rect, String)>> {
        let _wait = self.waiting(PERIODIC);
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let expression = format!("({FIND_SCRIPT})({})", json!(query));
        // In the isolated world: the page's scripts see neither the search
        // nor what is searched for, and cannot change what it finds.
        let context = self.world()?;
        let found = self.call(
            "Runtime.evaluate",
            json!({"expression": expression, "contextId": context, "returnByValue": true}),
        )?;
        let places = found["result"]["value"]
            .as_array()
            .ok_or_else(|| io::Error::other("no places"))?;
        Ok(places
            .iter()
            .filter_map(|place| {
                let number = |k: usize| place.get(k)?.as_f64();
                Some((
                    Rect::new(number(0)?, number(1)?, number(2)?, number(3)?),
                    place.get(4)?.as_str()?.to_string(),
                ))
            })
            .collect())
    }

    fn appended(&mut self, _tab: TabId) -> io::Result<Vec<i64>> {
        let _wait = self.waiting(PERIODIC);
        let Some(context) = self.world else {
            return Ok(Vec::new());
        };
        let count = self.call(
            "Runtime.evaluate",
            json!({"expression": "globalThis.__noctilucaLive ? globalThis.__noctilucaLive.count : 0",
                   "contextId": context, "returnByValue": true}),
        )?;
        let count = count["result"]["value"].as_i64().unwrap_or(0);
        if count == 0 {
            return Ok(Vec::new());
        }
        let result = (|| {
            let boxes = self.call(
                "Runtime.evaluate",
                json!({"expression": "globalThis.__noctilucaLive.boxes()", "contextId": context,
                       "objectGroup": LIVE_GROUP}),
            )?;
            let array = boxes["result"]["objectId"]
                .as_str()
                .ok_or_else(|| io::Error::other("no boxes"))?;
            let properties = self.call(
                "Runtime.getProperties",
                json!({"objectId": array, "ownProperties": true}),
            )?;
            let mut nodes = Vec::new();
            for property in properties["result"]
                .as_array()
                .into_iter()
                .flatten()
                .take(64)
            {
                let Some(object) = property["value"]["objectId"].as_str() else {
                    continue;
                };
                if property["value"]["subtype"] != "node" {
                    continue;
                }
                let node = self.call("DOM.describeNode", json!({"objectId": object}))?;
                if let Some(id) = node["node"]["backendNodeId"].as_i64() {
                    nodes.push(id);
                }
            }
            Ok(nodes)
        })();
        let _ = self.call(
            "Runtime.releaseObjectGroup",
            json!({"objectGroup": LIVE_GROUP}),
        );
        result
    }

    fn metrics(&mut self, _tab: TabId) -> io::Result<Metrics> {
        let _wait = self.waiting(PERIODIC);
        let metrics = self.call("Page.getLayoutMetrics", json!({}))?;
        // The `css…` sizes are CSS pixels; the older names are device
        // pixels, the same at our scale factor of one.
        let pick = |css: &str, old: &str, key: &str| {
            metrics[css][key]
                .as_f64()
                .or_else(|| metrics[old][key].as_f64())
                .unwrap_or(0.0)
        };
        Ok(Metrics {
            scroll_y: pick("cssVisualViewport", "visualViewport", "pageY"),
            content_height: pick("cssContentSize", "contentSize", "height"),
            viewport_height: pick("cssVisualViewport", "visualViewport", "clientHeight"),
        })
    }

    fn set_screencast(&mut self, _tab: TabId, on: bool) -> io::Result<()> {
        self.engine.set_screencast(on)
    }

    fn set_screencast_scale(&mut self, _tab: TabId, scale: f64) -> io::Result<()> {
        self.engine.set_screencast_scale(scale)
    }

    fn set_screencast_lossless(&mut self, _tab: TabId, lossless: bool) -> io::Result<()> {
        self.engine.set_screencast_lossless(lossless)
    }

    fn set_device_scale(&mut self, _tab: TabId, scale: f64) -> io::Result<()> {
        self.engine.set_device_scale(scale)
    }

    fn set_screencast_area(&mut self, _tab: TabId, area: Option<Rect>) -> io::Result<()> {
        let area =
            area.and_then(|r| rich_embed::ScreencastArea::around(r.x, r.y, r.width, r.height));
        self.engine.set_screencast_area(area)
    }

    fn screencast_frame(&mut self, _tab: TabId) -> Option<ScreencastFrame> {
        self.engine.take_screencast_for(self.model_scope.as_ref()?)
    }

    fn can_play(&mut self, _tab: TabId, types: &[&str]) -> io::Result<Vec<String>> {
        let context = self.world()?;
        let result = self.call(
            "Runtime.evaluate",
            json!({"expression": CAN_PLAY_SCRIPT.replace("TYPES", &json!(types).to_string()),
                   "contextId": context, "returnByValue": true}),
        )?;
        let answers = result["result"]["value"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        Ok(types
            .iter()
            .enumerate()
            .map(|(i, _)| {
                crate::clean::clean(answers.get(i).and_then(Value::as_str).unwrap_or_default())
            })
            .collect())
    }

    fn product(&mut self, _tab: TabId) -> String {
        let version = self
            .call("Browser.getVersion", json!({}))
            .unwrap_or(Value::Null);
        let product = version["product"].as_str().unwrap_or("Chrome");
        crate::clean::clean(product)
    }

    fn events(&mut self) -> Vec<EngineEvent> {
        let mut out = Vec::new();
        while let Ok(event) = self.events.try_recv() {
            let params = &event.params;
            let text = |key: &str| crate::clean::clean(params[key].as_str().unwrap_or_default());
            match event.method.as_str() {
                "Runtime.bindingCalled" if params["name"] == BINDING => {
                    if let Some(context) = params["executionContextId"].as_i64() {
                        self.world = Some(context);
                    }
                    let event = if params["payload"] == "live" {
                        EngineEvent::Live
                    } else {
                        EngineEvent::Changed
                    };
                    if out.last() != Some(&event) {
                        out.push(event);
                    }
                }
                "Page.frameNavigated" if params["frame"].get("parentId").is_none() => {
                    self.world = None;
                    let url = params["frame"]["url"].as_str().unwrap_or_default();
                    out.push(EngineEvent::Navigated(crate::clean::clean(url)));
                }
                "Page.loadEventFired" => out.push(EngineEvent::Loaded),
                "Browser.downloadWillBegin" => out.push(EngineEvent::DownloadBegan {
                    guid: text("guid"),
                    name: text("suggestedFilename"),
                    url: text("url"),
                }),
                "Page.windowOpen" => out.push(EngineEvent::Window(text("url"))),
                // The question before leaving a page is answered yes: that
                // is what the user asked for.
                "RichEmbed.dialogAnswered" if params["accepted"] == false => {
                    out.push(EngineEvent::Dialog {
                        kind: text("type"),
                        text: text("message"),
                        front: params["front"] == true,
                    })
                }
                "Browser.downloadProgress" if params["state"] == "completed" => {
                    out.push(EngineEvent::DownloadDone {
                        guid: text("guid"),
                        path: params["filePath"].as_str().unwrap_or_default().to_string(),
                    })
                }
                _ => {}
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_styles_append_clip_margin_without_reindexing_legacy_captures() {
        // Saved snapshots encode these positions, not property names.
        assert_eq!(
            &SNAPSHOT_STYLES[..16],
            &[
                "display",
                "visibility",
                "color",
                "background-color",
                "font-weight",
                "font-style",
                "text-decoration-line",
                "white-space",
                "opacity",
                "background-image",
                "overflow-y",
                "flex-wrap",
                "clip",
                "clip-path",
                "position",
                "overflow-x",
            ]
        );
        assert_eq!(SNAPSHOT_STYLES.get(16), Some(&"overflow-clip-margin"));
    }

    #[test]
    fn model_capture_checks_before_and_after_screenshot_for_both_fallback_formats() {
        use std::cell::Cell;
        for format in [Format::Png, Format::Jpeg] {
            for (before, during, succeeds) in [
                (false, false, false),
                (true, true, false),
                (true, false, true),
            ] {
                let revision = Cell::new(if before { 1 } else { 2 });
                let calls = Cell::new(0);
                let result = capture_when_current(
                    || revision.get() == 1,
                    || {
                        calls.set(calls.get() + 1);
                        if during {
                            revision.set(2);
                        }
                        Ok(Frame {
                            format,
                            bytes: vec![1],
                        })
                    },
                );
                assert_eq!(result.is_ok(), succeeds);
                assert_eq!(calls.get(), usize::from(before));
                if !succeeds {
                    assert_eq!(result.unwrap_err().kind(), ErrorKind::WouldBlock);
                }
            }
        }
    }

    #[test]
    fn captures_decode_from_base64() {
        assert_eq!(base64_decode("aGk=").unwrap(), b"hi");
        assert_eq!(base64_decode("no!"), None);
    }

    #[test]
    fn the_isolated_script_only_pings() {
        // It calls the binding with an empty string: it never reports what
        // changed, so nothing of the page's leaves through it.
        assert!(PING_SCRIPT.contains("ping('')"));
        assert!(PING_SCRIPT.contains("ping('live')"));
        assert_eq!(PING_SCRIPT.matches("ping(").count(), 2);
        assert!(!PING_SCRIPT.contains("ping(sample"));
        assert!(PING_SCRIPT.contains("'password'"));
    }
}
