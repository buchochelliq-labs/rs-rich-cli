//! [`ChromeEngine`]: headless Chrome or Chromium, which the user installs,
//! driven over the DevTools protocol.
//!
//! The protocol subset is spoken directly, on one thread of the engine's
//! own, so no async runtime comes with it:
//!
//! - on Linux and macOS, over a pipe: the browser is started with
//!   `--remote-debugging-pipe` and reads DevTools messages from descriptor 3
//!   and writes them to descriptor 4, each a JSON text ended by a NUL byte.
//!   No port is opened. The descriptors are passed with `command-fds`;
//! - on Windows, over a WebSocket (`tungstenite`) on a random port of
//!   `127.0.0.1` (`--remote-debugging-port=0`), whose address the browser
//!   prints on its standard error. See [`ChromeEngine`]'s security note;
//! - the browser is started headless with a temporary profile directory
//!   (only this user's, removed when the engine goes; or a kept one, when
//!   asked: [`ChromeEngine::profile`]), its sandbox on (no switch that turns
//!   any of it off, ever), muted (unless [`ChromeEngine::audio`]), and
//!   downloads denied (`Browser.setDownloadBehavior`; or kept in a
//!   quarantine directory, when asked: [`ChromeEngine::downloads`]);
//! - a page target is created and attached in flat mode;
//! - frames come from `Page.startScreencast` (JPEG, each acknowledged),
//!   at the page's size in cells times [`ChromeEngine::cell_pixels`], while
//!   the screencast is on ([`ChromeEngine::screencast`]): an app that reads
//!   the page rather than its pixels turns it off, so no frame is decoded;
//! - keys, the mouse and pastes go in as `Input.dispatchKeyEvent`,
//!   `Input.dispatchMouseEvent` and `Input.insertText`;
//! - the address, loading state and history come from `Page` events and
//!   `Page.getNavigationHistory`;
//! - any other command goes to the page through [`DevTools::call`], for an
//!   app that reads the page itself (`DOMSnapshot.captureSnapshot`,
//!   `Accessibility.getFullAXTree`, …), and its events come to
//!   [`DevTools::listen`].
//!
//! The browser is found at an explicit path, else by
//! [`ChromeEngine::find`]. Nothing is downloaded.

use std::io::{BufRead, BufReader, ErrorKind};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
use std::thread;
use std::time::{Duration, Instant};
use std::{fmt, io};

use rich_intuituive::interact::{Button, Key, KeyCode, ModifierKey, Modifiers, Mouse, MouseKind};
use serde_json::{Value, json};
use tungstenite::{Message, WebSocket};

use crate::host::Notify;
use crate::pixels::RgbFrame;
use crate::web::{PageState, WebEngine, WebFrame, WebInput};

/// Where browsers install themselves outside `PATH`.
const KNOWN_PATHS: &[&str] = &[
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
    r"C:\Program Files\Google\Chrome\Application\chrome.exe",
    r"C:\Program Files (x86)\Google\Chrome\Application\chrome.exe",
];

/// How the engine reaches the browser's DevTools.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wire {
    /// `--remote-debugging-pipe`: descriptors 3 and 4, no port.
    #[cfg(unix)]
    Pipe,
    /// `--remote-debugging-port=0`: a WebSocket on a port of `127.0.0.1`.
    /// Windows's; on Unix only the tests choose it, to keep it exercised.
    #[cfg_attr(all(unix, not(test)), allow(dead_code))]
    Port,
}

impl Wire {
    /// The pipe on Linux and macOS; the port on Windows, where the browser
    /// takes the pipe only as two inheritable handles, which nothing here
    /// can pass without `unsafe`.
    #[cfg(unix)]
    const DEFAULT: Wire = Wire::Pipe;
    #[cfg(not(unix))]
    const DEFAULT: Wire = Wire::Port;

    /// The browser's switch for it.
    fn switch(self) -> &'static str {
        match self {
            #[cfg(unix)]
            Wire::Pipe => "--remote-debugging-pipe",
            Wire::Port => "--remote-debugging-port=0",
        }
    }
}

/// The largest DevTools message read, on either transport: a larger one
/// ends the connection, and the engine with it (see
/// [`ChromeEngine`]'s limits).
pub(crate) const MAX_MESSAGE: usize = 256 * 1024 * 1024;
/// Events a [`DevTools::listen`] receiver holds unread at most: past it,
/// newer ones are dropped and counted.
pub(crate) const LISTEN_CAPACITY: usize = 4096;
/// The CSS pixels a cell stands for, at most, each way.
pub(crate) const MAX_CELL_PIXELS: u32 = 512;
/// A decoded screencast frame's size at most, each way, in pixels: beyond
/// any size Chrome paints.
const MAX_FRAME_SIDE: u32 = 16_384;
/// What decoding one frame may allocate at most.
const MAX_FRAME_BYTES: u64 = 256 * 1024 * 1024;

/// How long the browser has to say where its DevTools endpoint is.
const START_TIMEOUT: Duration = Duration::from_secs(30);
/// How long a read of the socket waits before the thread looks at what the
/// app asked for.
const POLL: Duration = Duration::from_millis(15);

/// What the app asked the browser to do, for the engine's thread.
#[derive(Clone, Debug, PartialEq)]
enum Request {
    Open(String),
    Resize(u16, u16, u64),
    Input(WebInput),
    Back,
    Forward,
    Reload,
    Screencast(bool),
    /// Frames this fraction of the viewport's size (`maxWidth`,
    /// `maxHeight`).
    ScreencastScale(f64),
    /// Frames of this part of the document only, or of the viewport.
    ScreencastArea(Option<ScreencastArea>),
    /// Frames as PNG (every pixel as painted), or as JPEG.
    ScreencastLossless(bool),
    /// Device pixels per CSS pixel.
    DeviceScale(f64),
    /// Acknowledge the screencast frame with this session id: Chrome sends
    /// the next one only after it.
    Ack(i64),
    /// The history of the browser before a restart: the addresses before
    /// the page the new one opens, and those after it.
    Inherit(Vec<String>, Vec<String>),
    /// Another page (a target of its own) at this address, in front; the
    /// page that was in front stays, in the background.
    NewPage(u64, String),
    /// Bring this background page in front.
    Activate(u64),
    /// Close this background page.
    ClosePage(u64),
}

/// One of an engine's pages: from [`ChromeEngine::new_page`], or
/// [`ChromeEngine::page`] for the one in front. An engine starts with one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PageId(u64);

/// What the engine's thread keeps of a page in the background: its
/// target and session, and its history as the engine tracks it.
struct Parked {
    session: Option<String>,
    target: Option<String>,
    history: Vec<i64>,
    urls: Vec<String>,
    current: usize,
    older: Vec<String>,
    newer: Vec<String>,
    crossing: Option<String>,
    reset: u64,
    crashed: bool,
}

/// Where a screencast frame was taken: `Page.screencastFrame`'s metadata,
/// in CSS pixels. An output record, which may gain fields in a minor
/// release: build one from [`FrameMeta::default`] and its fields.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct FrameMeta {
    /// The page's scroll position when the frame was painted.
    pub scroll_x: f64,
    /// The page's vertical scroll position when the frame was painted.
    pub scroll_y: f64,
    /// The top of the frame's content in the device's pixels (a browser
    /// bar, none when headless).
    pub offset_top: f64,
    /// The page's zoom: device pixels per CSS pixel of the frame.
    pub page_scale: f64,
    /// The device's size in CSS pixels.
    pub device_width: f64,
    /// The device's height in CSS pixels.
    pub device_height: f64,
    /// When it was painted, in seconds since the epoch, if Chrome says.
    pub timestamp: Option<f64>,
}

impl FrameMeta {
    fn of(metadata: &Value) -> FrameMeta {
        let f = |key: &str, default: f64| metadata[key].as_f64().unwrap_or(default);
        FrameMeta {
            scroll_x: f("scrollOffsetX", 0.0),
            scroll_y: f("scrollOffsetY", 0.0),
            offset_top: f("offsetTop", 0.0),
            page_scale: f("pageScaleFactor", 1.0),
            device_width: f("deviceWidth", 0.0),
            device_height: f("deviceHeight", 0.0),
            timestamp: metadata["timestamp"].as_f64(),
        }
    }
}

/// A part of the document the screencast shows instead of the whole
/// viewport ([`ChromeEngine::set_screencast_area`]), in CSS pixels from the
/// document's top left, in whole pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScreencastArea {
    /// The left edge.
    pub x: u32,
    /// The top edge.
    pub y: u32,
    /// The width.
    pub width: u32,
    /// The height.
    pub height: u32,
}

impl ScreencastArea {
    /// The whole pixels that hold the rectangle `x`, `y`, `width`,
    /// `height` (CSS pixels, as a layout box gives it); `None` when it is
    /// empty or not on the document.
    pub fn around(x: f64, y: f64, width: f64, height: f64) -> Option<ScreencastArea> {
        let finite = [x, y, width, height].iter().all(|n| n.is_finite());
        if !finite || width <= 0.0 || height <= 0.0 || x + width <= 0.0 || y + height <= 0.0 {
            return None;
        }
        let (x0, y0) = (x.max(0.0).floor(), y.max(0.0).floor());
        let (x1, y1) = ((x + width).ceil(), (y + height).ceil());
        Some(ScreencastArea {
            x: x0 as u32,
            y: y0 as u32,
            width: (x1 - x0) as u32,
            height: (y1 - y0) as u32,
        })
    }
}

/// `Emulation.setDeviceMetricsOverride`'s parameters for a viewport of
/// `width` x `height` CSS pixels whose screencast shows `area`: its
/// `viewport`, the visible area, which the page does not see (its layout,
/// its scroll position and its viewport's size stay as they are).
fn device_metrics(
    width: u32,
    height: u32,
    area: Option<ScreencastArea>,
    device_scale: f64,
) -> Value {
    // Whole numbers stay whole, as they were sent before there was a scale.
    let factor = if device_scale.fract() == 0.0 {
        json!(device_scale as u32)
    } else {
        json!(device_scale)
    };
    let mut params = json!({"width": width, "height": height, "deviceScaleFactor": factor,
                            "mobile": false});
    if let Some(a) = area {
        params["viewport"] = json!({"x": a.x, "y": a.y, "width": a.width,
                                    "height": a.height, "scale": 1});
    }
    params
}

/// Where a frame of `meta` was taken while the screencast shows `area`:
/// Chrome says the page's scroll position and the area's size, so a
/// frame of the area is placed at the area's top left, at a zoom of one,
/// and [`ScreencastFrame::crop`] cuts a rectangle of the document from it
/// as from a frame of the viewport.
fn placed(meta: FrameMeta, area: Option<ScreencastArea>) -> FrameMeta {
    match area {
        Some(a) => FrameMeta {
            scroll_x: f64::from(a.x),
            scroll_y: f64::from(a.y),
            offset_top: 0.0,
            page_scale: 1.0,
            ..meta
        },
        None => meta,
    }
}

/// A screencast frame with where it was taken: what
/// [`ChromeEngine::take_screencast`] hands back. It may gain fields in a
/// minor release (its capture scope, a timestamp): build one with
/// [`new`](Self::new).
#[derive(Clone, Debug, Default, PartialEq)]
#[non_exhaustive]
pub struct ScreencastFrame {
    /// The viewport's pixels.
    pub pixels: RgbFrame,
    /// Where the frame was taken.
    pub meta: FrameMeta,
}

impl ScreencastFrame {
    /// A frame of `pixels`, taken where `meta` says.
    pub fn new(pixels: RgbFrame, meta: FrameMeta) -> ScreencastFrame {
        ScreencastFrame { pixels, meta }
    }

    /// The pixels of a rectangle of the document, in CSS pixels (as a
    /// layout box gives it): mapped through the frame's scroll position,
    /// zoom and size, and clipped to what the frame shows. `None` when
    /// none of it is in the frame.
    pub fn crop(&self, x: f64, y: f64, width: f64, height: f64) -> Option<RgbFrame> {
        let meta = &self.meta;
        // Frame pixels per CSS pixel: the frame may be scaled down from
        // the device (`maxWidth`), and zoomed.
        let device = if meta.device_width > 0.0 {
            meta.device_width
        } else {
            self.pixels.width() as f64
        };
        let scale = self.pixels.width() as f64 / device * meta.page_scale.max(f64::MIN_POSITIVE);
        let left = (x - meta.scroll_x) * scale;
        let top = (y - meta.scroll_y) * scale + meta.offset_top;
        let x0 = left.max(0.0).floor();
        let y0 = top.max(0.0).floor();
        let x1 = ((left + width * scale).ceil()).min(self.pixels.width() as f64);
        let y1 = ((top + height * scale).ceil()).min(self.pixels.height() as f64);
        if x1 <= x0 || y1 <= y0 {
            return None;
        }
        self.pixels
            .crop(x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32)
    }
}

/// A frame Chrome sent and the engine has not yet decoded (on-demand
/// screencast): base64 image data, metadata, and the session id to
/// acknowledge when it is taken (`None`: acknowledged as it came).
type RawFrame = (String, FrameMeta, Option<i64>);

/// Keep `frame` (whose session id is `ack`) as the newest waiting to be
/// taken, in place of any other; the id to acknowledge now, if any.
///
/// When none was waiting (the last was taken), it is acknowledged at once,
/// so Chrome paints the next while this one waits: the app takes a frame
/// at most one paint old, not one painted a round trip after its last
/// take. When one was waiting, this one waits unacknowledged in its place
/// and is acknowledged when taken: Chrome is at most one frame ahead of
/// the app, so it encodes no more than about two frames a take.
fn keep_frame(
    waiting: &mut Option<RawFrame>,
    data: String,
    meta: FrameMeta,
    ack: i64,
) -> Option<i64> {
    let ahead = waiting.is_none();
    *waiting = Some((data, meta, (!ahead).then_some(ack)));
    ahead.then_some(ack)
}

#[derive(Default)]
struct Shared {
    revision: u64,
    viewport_revision: u64,
    applied_viewport: Option<u64>,
    expected_viewport: Option<(u32, u32)>,
    frame: Option<RgbFrame>,
    /// Where the last decoded frame was taken.
    meta: FrameMeta,
    /// On demand: the newest frame, waiting to be taken.
    raw: Option<RawFrame>,
    /// Area and scale changes the app asked for, and the last whose
    /// restart Chrome answered: until it has answered them all, a frame
    /// may have been painted at the old area or scale, even one that comes
    /// before the engine's thread has seen the change.
    restarts_asked: u64,
    restarts_answered: u64,
    /// The image size of the area's frames, while one is cast: a frame
    /// Chrome sent while it was still painting the new area holds the
    /// area's size in CSS pixels but only part of its pixels.
    expect: Option<(u32, u32)>,
    /// The size the screencast's frames were asked for, which a waiting
    /// frame is decoded within.
    limit: (u32, u32),
    state: PageState,
    notify: Option<Notify>,
    /// The browser process, so the engine can end it from any thread.
    child: Option<Child>,
    /// Which start of the browser is current: each start and each retire
    /// moves it on, so an engine thread that ends late (a retired browser
    /// whose read failed after it was killed) leaves the next browser and
    /// the state alone.
    generation: u64,
    /// Whether the engine's thread ended with an error: the browser went,
    /// or its connection did.
    ended: bool,
    /// The page's history as addresses, and the current one's index, for
    /// a restart to carry on.
    kept: (Vec<String>, usize),
}

/// An opaque document/viewport capture scope for this engine. Obtain it before
/// a model read, verify it afterward, then take a frame conditionally. A scope
/// is available only after Chrome acknowledges the requested viewport metrics.
#[derive(Clone)]
pub struct ScreencastScope {
    owner: Weak<Mutex<Shared>>,
    revision: u64,
}

impl fmt::Debug for ScreencastScope {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ScreencastScope")
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

fn discard_frame(state: &mut Shared) -> Option<i64> {
    state.frame = None;
    state.meta = FrameMeta::default();
    state.raw.take().and_then(|(_, _, ack)| ack)
}

/// What the browser does with a download: [`ChromeEngine::downloads`].
///
/// Not exhaustive: a later version may add a way (ask first). Matching it
/// needs a wildcard arm.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Downloads {
    /// Refuse every download (the default).
    #[default]
    Deny,
    /// Let the browser download into this directory, each file under its
    /// download's id (`Browser.setDownloadBehavior`'s `allowAndName`), so a
    /// page cannot choose a name or a place. A missing directory is made,
    /// this user's only; an existing one is used only if it is this user's
    /// and no one else can enter it (on Unix), else the browser does not
    /// start. The app hears of each download through
    /// [`DevTools::listen`] (`Browser.downloadWillBegin`,
    /// `Browser.downloadProgress`) and decides what to keep: nothing here
    /// opens, runs or moves a file.
    Quarantine(PathBuf),
}

/// An event from the browser, for [`DevTools::listen`]: its method and its
/// parameters, which are the page's and untrusted. An output record, which
/// may gain fields in a minor release.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct DevToolsEvent {
    /// The event's method, such as `Page.loadEventFired`.
    pub method: String,
    /// The event's parameters, as the browser sent them.
    pub params: Value,
}

/// The apps' event listeners: the methods each wants, and where they go;
/// and how many events were dropped because a listener's channel was full.
#[derive(Debug, Default)]
struct ListenerList {
    listeners: Mutex<Vec<(Vec<String>, SyncSender<DevToolsEvent>)>>,
    dropped: AtomicU64,
}

type Listeners = Arc<ListenerList>;

/// What a [`DevTools::call`] answers.
type Answer = Result<Value, DevToolsError>;

/// A command an app sends a page, the page it was made for (the one in
/// front when [`DevTools::call`] was called), and where its answer goes.
struct Call {
    method: String,
    params: Value,
    page: u64,
    answer: Sender<Answer>,
}

/// The id of the page the engine has in front, as its own thread last
/// set it: a call is made for that page, and the browser's thread, which
/// follows a moment behind, sends it there.
type Front = Arc<AtomicU64>;

/// Why a [`DevTools::call`] failed.
///
/// Not exhaustive: a later version may add reasons. It converts into an
/// [`io::Error`] (whose [`get_ref`](io::Error::get_ref) is this error), so
/// `?` works in a function that returns [`io::Result`].
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum DevToolsError {
    /// Chrome answered with an error: its code and message, as it sent
    /// them (the page's, and untrusted).
    Protocol {
        /// The protocol's error code.
        code: i64,
        /// The protocol's message.
        message: String,
    },
    /// The method is one the engine relies on, which an app may not call
    /// (see [`DevTools`]'s reserved methods).
    Reserved {
        /// The method refused.
        method: String,
    },
    /// The browser has gone, or its connection did.
    Gone,
    /// No answer came in time.
    TimedOut {
        /// The method that was not answered.
        method: String,
    },
    /// The page's renderer crashed: it answers nothing but a navigation
    /// until it is reloaded.
    Crashed,
    /// The page the call was made for (the one in front when it was
    /// made) has been closed since.
    PageClosed,
}

impl fmt::Display for DevToolsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DevToolsError::Protocol { code, message } => {
                write!(f, "DevTools error {code}: {message}")
            }
            DevToolsError::Reserved { method } => {
                write!(f, "{method} is reserved for the engine")
            }
            DevToolsError::Gone => f.write_str("the browser has gone"),
            DevToolsError::TimedOut { method } => write!(f, "{method}: no answer in time"),
            DevToolsError::Crashed => f.write_str("the page crashed"),
            DevToolsError::PageClosed => f.write_str("the page was closed"),
        }
    }
}

impl std::error::Error for DevToolsError {}

impl From<DevToolsError> for io::Error {
    fn from(error: DevToolsError) -> io::Error {
        let kind = match &error {
            DevToolsError::Protocol { .. } => ErrorKind::Other,
            DevToolsError::Reserved { .. } => ErrorKind::PermissionDenied,
            DevToolsError::Gone => ErrorKind::BrokenPipe,
            DevToolsError::TimedOut { .. } => ErrorKind::TimedOut,
            DevToolsError::Crashed => ErrorKind::ConnectionAborted,
            DevToolsError::PageClosed => ErrorKind::NotFound,
        };
        io::Error::new(kind, error)
    }
}

impl DevToolsError {
    /// Chrome's `error` object, as an error.
    fn protocol(error: &Value) -> DevToolsError {
        DevToolsError::Protocol {
            code: error["code"].as_i64().unwrap_or_default(),
            message: error["message"]
                .as_str()
                .map_or_else(|| error.to_string(), str::to_string),
        }
    }
}

/// The methods [`DevTools::call`] refuses: the engine sends them itself,
/// and its state depends on what they set.
pub(crate) const RESERVED: &[&str] = &[
    "Browser.close",
    "Browser.setDownloadBehavior",
    "Emulation.clearDeviceMetricsOverride",
    "Emulation.setDeviceMetricsOverride",
    "Inspector.disable",
    "Page.disable",
    "Page.resetNavigationHistory",
    "Page.screencastFrameAck",
    "Page.setDownloadBehavior",
    "Page.startScreencast",
    "Page.stopScreencast",
    "Target.attachToTarget",
    "Target.closeTarget",
    "Target.detachFromTarget",
];

/// The page's DevTools, for the commands the engine does not send itself:
/// from [`ChromeEngine::devtools`]. `Clone`, `Send` and `Sync`: a thread
/// of the app's may hold one. Every call goes to the page's session, after
/// the page is attached; what the page says back is the page's, and is
/// untrusted.
///
/// # What is promised
///
/// The passthrough promises method names and JSON values as Chrome sends
/// and takes them, unchanged, and nothing about Chrome's protocol itself,
/// which follows Chrome's releases. The commands the engine sends for its
/// own work (creating and attaching the page, the screencast, the
/// viewport, history and navigation) are internal and may change in any
/// release.
///
/// # Reserved methods
///
/// The engine's state depends on a few methods, which [`call`](Self::call)
/// refuses with [`DevToolsError::Reserved`]: `Browser.close`,
/// `Browser.setDownloadBehavior`, `Emulation.clearDeviceMetricsOverride`,
/// `Emulation.setDeviceMetricsOverride`, `Inspector.disable`,
/// `Page.disable`, `Page.resetNavigationHistory`,
/// `Page.screencastFrameAck`, `Page.setDownloadBehavior`,
/// `Page.startScreencast`, `Page.stopScreencast`,
/// `Target.attachToTarget`, `Target.closeTarget` and
/// `Target.detachFromTarget`. The list may grow in a minor release. Use
/// the engine's own methods instead ([`ChromeEngine::set_screencast`],
/// [`ChromeEngine::downloads`], …).
#[derive(Clone, Debug)]
pub struct DevTools {
    calls: Calls,
    listeners: Listeners,
    front: Front,
}

/// Where the app's calls go: the running browser's session, replaced when
/// the engine starts another ([`ChromeEngine::restart`]).
type Calls = Arc<Mutex<Option<Sender<Call>>>>;

fn gone() -> io::Error {
    DevToolsError::Gone.into()
}

impl DevTools {
    /// Send `method` with `params` to the page, and wait up to `timeout`
    /// for its `result`. Chrome's own error, a reserved method, a browser
    /// that has gone, a crashed page and a timeout are errors.
    pub fn call(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, DevToolsError> {
        if RESERVED.contains(&method) {
            return Err(DevToolsError::Reserved {
                method: method.to_string(),
            });
        }
        let (answer, wait) = mpsc::channel();
        let call = Call {
            method: method.to_string(),
            params,
            page: self.front.load(Ordering::SeqCst),
            answer,
        };
        let calls = self
            .calls
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        calls
            .ok_or(DevToolsError::Gone)?
            .send(call)
            .map_err(|_| DevToolsError::Gone)?;
        match wait.recv_timeout(timeout) {
            Ok(result) => result,
            Err(mpsc::RecvTimeoutError::Timeout) => Err(DevToolsError::TimedOut {
                method: method.to_string(),
            }),
            Err(mpsc::RecvTimeoutError::Disconnected) => Err(DevToolsError::Gone),
        }
    }

    /// The browser's events named in `methods` (`"Runtime.bindingCalled"`,
    /// `"Browser.downloadWillBegin"`, …), from now on, as they come: the
    /// page's own session's and the browser's. A domain's events come only
    /// once it is enabled, which the app does with [`call`](Self::call)
    /// (`Page` is always on). The channel ends when the browser goes; drop
    /// the receiver to stop listening.
    ///
    /// **Script dialogs and windows.** The engine shows neither, and a
    /// dialog stops its page until it is answered. So a dialog is
    /// dismissed (a `beforeunload` question is answered yes), and
    /// `"RichEmbed.dialogAnswered"`, an event of the engine's own, has its
    /// `type`, its `message`, whether it was `accepted` and whether its
    /// page is the one in `front`. A window a page opens is closed;
    /// `"Page.windowOpen"` has its address. To answer the front page's
    /// dialogs yourself, listen for `"Page.javascriptDialogOpening"`; to
    /// keep the windows, listen for `"Target.targetCreated"`.
    ///
    /// The channel holds up to 4,096 events unread: while it is full, newer
    /// events are dropped, and counted in
    /// [`dropped_events`](Self::dropped_events). A listener that may fall
    /// behind a busy event reads on a thread of its own.
    pub fn listen(&self, methods: &[&str]) -> Receiver<DevToolsEvent> {
        let (send, receive) = mpsc::sync_channel(LISTEN_CAPACITY);
        let methods = methods.iter().map(|m| m.to_string()).collect();
        self.listeners
            .listeners
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((methods, send));
        receive
    }

    /// How many events were dropped, across this engine's listeners,
    /// because a listener's channel was full.
    pub fn dropped_events(&self) -> u64 {
        self.listeners.dropped.load(Ordering::Relaxed)
    }
}

/// Send `event` to every listener that asked for its method, and forget
/// the listeners that have gone. A full listener loses the event, counted.
/// Whether any listener has it now.
fn deliver(listeners: &Listeners, method: &str, params: &Value) -> bool {
    let mut delivered = false;
    let mut list = listeners
        .listeners
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    list.retain(|(methods, send)| {
        if !methods.iter().any(|m| m == method) {
            return true;
        }
        match send.try_send(DevToolsEvent {
            method: method.to_string(),
            params: params.clone(),
        }) {
            Ok(()) => {
                delivered = true;
                true
            }
            Err(mpsc::TrySendError::Full(_)) => {
                listeners.dropped.fetch_add(1, Ordering::Relaxed);
                true
            }
            Err(mpsc::TrySendError::Disconnected(_)) => false,
        }
    });
    delivered
}

fn lock(shared: &Mutex<Shared>) -> MutexGuard<'_, Shared> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn notify(shared: &Mutex<Shared>) {
    let notify = lock(shared).notify.clone();
    if let Some(notify) = notify {
        notify();
    }
}

/// A headless Chrome or Chromium behind a web view. Frames are pixels,
/// drawn as half blocks.
///
/// # Trust model
///
/// - **DevTools.** On Linux and macOS the engine drives the browser over
///   DevTools on a pipe only the two processes hold: no port is opened,
///   and nothing else on the machine can reach it. On Windows it uses a
///   random TCP port of `127.0.0.1`, which other programs and other users
///   on the machine can reach while the browser runs; DevTools has no
///   authentication of its own, so whoever finds it can drive the browser
///   as this user (open local files, run script in pages). So on Windows
///   the engine does not start unless the app opts in with
///   [`allow_debugging_port`](Self::allow_debugging_port): use it on a
///   machine you do not share. The opt-in stays meaningful once Windows
///   gets the pipe too, when it will change nothing.
/// - **Switches.** [`args`](Self::args) takes only switches on a list
///   known not to weaken the browser; anything else goes through
///   [`unchecked_args`](Self::unchecked_args). Neither can turn the
///   sandbox off or move DevTools.
/// - **Addresses.** [`open`](WebEngine::open) takes any address Chrome
///   navigates to: `http:`, `https:`, `data:`, `about:`, `file:`,
///   `chrome:` and the rest. A page cannot navigate itself to `file:` or
///   `chrome:` (Chrome's own rule); the app can, so it never passes text a
///   page controls to `open`.
/// - **Directories.** The temporary profile is made this user's only
///   (`0700` on Unix) under a new name. A kept [`profile`](Self::profile)
///   or a [quarantine](Downloads::Quarantine) directory that is missing is
///   made so; one that exists is used only if it is this user's and no one
///   else can enter it (on Unix), else the browser does not start
///   ([`PermissionDenied`](io::ErrorKind::PermissionDenied)).
/// - **Downloads.** Denied unless the app asks for a quarantine.
///
/// # Lifecycle
///
/// The browser starts at the first request (or
/// [`devtools`](Self::devtools)), in a process group of its own on Unix,
/// so ending it ends its helpers. Dropping the engine ends the browser at
/// once (SIGKILL to its group, then a wait for the browser itself, which
/// is quick) and removes the temporary profile on a short-lived thread of
/// its own, so the dropping thread does not wait for the browser's
/// helpers to let go of it. [`end_all`](crate::end_all) ends every browser
/// still running and removes every temporary profile, on the calling
/// thread, for an app's way out.
///
/// # Limits
///
/// - One DevTools message is at most 256 MiB, on either transport: a
///   larger one ends the connection, and [`ended`](Self::ended) is then
///   true.
/// - [`cell_pixels`](Self::cell_pixels) is clamped to 1..=512 each way,
///   which bounds the page's size and the screencast's.
/// - Screencast frames are JPEG (PNG only after
///   [`set_screencast_lossless`](Self::set_screencast_lossless) asked for
///   it), decoded with limits sized to the frame asked for. Every frame Chrome paints is decoded as it comes
///   unless the screencast is [on demand](Self::screencast_on_demand),
///   which is the way to bound the work.
/// - A [`DevTools::listen`] channel holds 4,096 events unread.
/// - Chrome's own memory per page is Chrome's, and not limited here.
///
/// `ChromeEngine` is `Send`, not `Sync`: build it on any thread, and drive
/// it from one.
pub struct ChromeEngine {
    binary: Option<PathBuf>,
    args: Vec<String>,
    cell: (u32, u32),
    shared: Arc<Mutex<Shared>>,
    commands: Option<Sender<Request>>,
    calls: Calls,
    /// The pane's size in cells, as last asked for: a restart lays the
    /// new page out at it.
    size: Option<(u16, u16)>,
    /// After a restart, the old browser's history, until a navigation
    /// says where the new one goes ([`ChromeEngine::restart`]).
    carried: Option<(Vec<String>, usize)>,
    /// How long a new browser has to open its page.
    start_timeout: Duration,
    /// The profile the browser runs in, once it started.
    profile: Option<PathBuf>,
    /// A kept profile the app chose: never removed.
    kept_profile: Option<PathBuf>,
    audio: bool,
    downloads: Downloads,
    listeners: Listeners,
    wire: Wire,
    screencast: bool,
    on_demand: bool,
    /// The screencast's frames as a fraction of the viewport's size.
    scale: f64,
    /// Whether the screencast's frames are PNG, not JPEG.
    lossless: bool,
    /// Device pixels per CSS pixel.
    device_scale: f64,
    /// The part of the document the screencast shows, if not the viewport.
    area: Option<ScreencastArea>,
    /// The app accepts DevTools on a port (Windows).
    debugging_port: bool,
    /// The pages of the running browser, oldest first, the one in front,
    /// and the next id: ids are never used twice, across restarts too.
    pages: Vec<u64>,
    front: u64,
    next_page: u64,
    /// The page in front again, where a [`DevTools`] handle and the
    /// browser's thread read it: each call is made for it.
    wanted: Front,
    /// Driven from one thread: `Send`, not `Sync`.
    _not_sync: crate::NotSync,
}

impl fmt::Debug for ChromeEngine {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ChromeEngine")
            .field("binary", &self.binary)
            .field("args", &self.args)
            .field("cell", &self.cell)
            .field("size", &self.size)
            .field("profile", &self.kept_profile)
            .field("downloads", &self.downloads)
            .field("screencast", &self.screencast)
            .field("started", &self.commands.is_some())
            .finish_non_exhaustive()
    }
}

impl Default for ChromeEngine {
    fn default() -> Self {
        ChromeEngine::new()
    }
}

impl ChromeEngine {
    /// The browser found by [`find`](Self::find) when it starts.
    pub fn new() -> ChromeEngine {
        ChromeEngine {
            binary: None,
            args: Vec::new(),
            cell: (10, 20),
            shared: Arc::default(),
            commands: None,
            calls: Arc::default(),
            size: None,
            carried: None,
            start_timeout: START_TIMEOUT,
            profile: None,
            kept_profile: None,
            audio: false,
            downloads: Downloads::Deny,
            listeners: Arc::default(),
            wire: Wire::DEFAULT,
            screencast: true,
            on_demand: false,
            scale: 1.0,
            lossless: false,
            device_scale: 1.0,
            area: None,
            debugging_port: false,
            pages: vec![0],
            front: 0,
            next_page: 1,
            wanted: Arc::default(),
            _not_sync: crate::NotSync::default(),
        }
    }

    /// Names the browser is looked for under on `PATH`, in order.
    pub const BINARY_NAMES: &[&str] = &[
        "google-chrome",
        "google-chrome-stable",
        "chromium",
        "chromium-browser",
        "chrome",
        "headless_shell",
        "microsoft-edge",
    ];

    /// The environment variable [`find`](Self::find) reads first: the path
    /// of a Chrome or Chromium.
    pub const BROWSER_VARIABLE: &str = "RICH_EMBED_CHROME";

    /// The switches [`args`](Self::args) passes on, by name (any case, one
    /// dash or two, with or without a value). None of them weakens the
    /// browser. The list may grow in a minor release.
    pub const ALLOWED_SWITCHES: &[&str] = &[
        "accept-lang",
        "autoplay-policy",
        "deny-permission-prompts",
        "disable-background-timer-throttling",
        "disable-backgrounding-occluded-windows",
        "disable-breakpad",
        "disable-component-update",
        "disable-crash-reporter",
        "disable-default-apps",
        "disable-dev-shm-usage",
        "disable-domain-reliability",
        "disable-gpu",
        "disable-notifications",
        "disable-quic",
        "disable-renderer-backgrounding",
        "font-render-hinting",
        "force-color-profile",
        "force-dark-mode",
        "force-device-scale-factor",
        "force-webrtc-ip-handling-policy",
        "hide-scrollbars",
        "host-resolver-rules",
        "incognito",
        "lang",
        "mute-audio",
        "no-proxy-server",
        "proxy-bypass-list",
        "proxy-pac-url",
        "proxy-server",
        "user-agent",
    ];

    /// The `Input.dispatchKeyEvent` parameters for a key press: down (with
    /// its text, if it types one) and up, as Chrome takes them. For
    /// programs that drive a page over [`DevTools`] themselves.
    pub fn key_events(key: Key) -> Vec<Value> {
        key_events(key)
    }

    /// Let the browser's DevTools listen on a random port of `127.0.0.1`
    /// where the engine cannot use a pipe: on Windows (see the trust
    /// model). Without it, the engine does not start there
    /// ([`PermissionDenied`](io::ErrorKind::PermissionDenied)). It changes
    /// nothing on Linux and macOS, and will change nothing on Windows once
    /// the pipe works there.
    #[must_use]
    pub fn allow_debugging_port(mut self, on: bool) -> ChromeEngine {
        self.debugging_port = on;
        self
    }

    /// Let the page's sound play (on the machine the browser runs on). Off
    /// by default: the browser starts with `--mute-audio`.
    #[must_use]
    pub fn audio(mut self, on: bool) -> ChromeEngine {
        self.audio = on;
        self
    }

    /// What the browser does with downloads: [`Downloads::Deny`] (the
    /// default) or [`Downloads::Quarantine`].
    #[must_use]
    pub fn downloads(mut self, downloads: Downloads) -> ChromeEngine {
        self.downloads = downloads;
        self
    }

    /// Run the browser in `dir`, a profile kept between runs (its cookies,
    /// its storage and its cache), rather than a temporary one. Opt-in: by
    /// default every engine gets a new, private profile, removed when it
    /// goes. `dir` is made if it is missing (this user's only, on Unix) and
    /// is never removed. One that exists must be this user's, and no one
    /// else may be able to enter it (on Unix), or the browser does not
    /// start. Two browsers cannot share one profile at a time.
    #[must_use]
    pub fn profile(mut self, dir: impl Into<PathBuf>) -> ChromeEngine {
        self.kept_profile = Some(dir.into());
        self
    }

    /// Run the browser at `path`.
    #[must_use]
    pub fn binary(mut self, path: impl Into<PathBuf>) -> ChromeEngine {
        self.binary = Some(path.into());
        self
    }

    /// More command-line switches for the browser, from
    /// [`ALLOWED_SWITCHES`](Self::ALLOWED_SWITCHES) (language, proxy, user
    /// agent, scale, …): any other argument is dropped, a switch or not.
    #[must_use]
    pub fn args<I: IntoIterator<Item = S>, S: Into<String>>(mut self, args: I) -> ChromeEngine {
        self.args.extend(
            args.into_iter()
                .map(Into::into)
                .filter(|arg| allowed_switch(arg)),
        );
        self
    }

    /// Command-line switches for the browser that are not on
    /// [`ALLOWED_SWITCHES`](Self::ALLOWED_SWITCHES), passed as they are:
    /// these can weaken the browser (web security, file access, extensions,
    /// remote origins), and are the app's to answer for. Even here, a
    /// switch that turns any part of the sandbox off (by its name, or by
    /// naming a sandbox feature in `--disable-features`), one that moves
    /// DevTools (`--remote-debugging-…`) and `--remote-allow-origins` are
    /// dropped, however they are spelled.
    #[must_use]
    pub fn unchecked_args<I: IntoIterator<Item = S>, S: Into<String>>(
        mut self,
        args: I,
    ) -> ChromeEngine {
        self.args.extend(
            args.into_iter()
                .map(Into::into)
                .filter(|arg| !never_passed(arg)),
        );
        self
    }

    /// Whether the page's pixels stream in as frames (`Page.startScreencast`,
    /// each JPEG decoded). On by default; an app that reads the page itself
    /// (its snapshot, its accessibility tree) and never shows the frames
    /// turns it off, so the browser does not encode them nor the engine
    /// decode them. [`set_screencast`](Self::set_screencast) switches it
    /// while the page is open: screencast on demand.
    #[must_use]
    pub fn screencast(mut self, on: bool) -> ChromeEngine {
        self.screencast = on;
        self
    }

    /// Start or stop the screencast now (see [`screencast`](Self::screencast)).
    /// Frames come again from the next one Chrome paints.
    pub fn set_screencast(&mut self, on: bool) -> io::Result<()> {
        self.screencast = on;
        if self.commands.is_none() {
            return Ok(());
        }
        self.send(Request::Screencast(on))
    }

    /// Screencast frames on demand: each frame is kept as Chrome sent it,
    /// and decoded only when the app takes it
    /// ([`take_screencast`](Self::take_screencast)). Chrome sends the next
    /// frame only after an acknowledgement, and the engine keeps it at
    /// most one frame ahead of the app: a frame that comes when the last
    /// was taken is acknowledged at once (so the next is painted while it
    /// waits, and the app's next take finds a fresh one), one that comes
    /// while another waits is acknowledged when taken. So the browser
    /// encodes about as many frames as the app takes: an app that wants a
    /// few frames a second of a video costs a few. Off by default: each
    /// frame is decoded and acknowledged as it comes, for
    /// [`WebEngine::poll`].
    #[must_use]
    pub fn screencast_on_demand(mut self, on: bool) -> ChromeEngine {
        self.on_demand = on;
        self
    }

    /// The screencast's frames as `scale` (above 0, at most 1) of the
    /// viewport's size, through `maxWidth` and `maxHeight`: an app that
    /// draws a region in fewer pixels than the page has (character art,
    /// two pixels a cell) asks for no more, and Chrome encodes and the
    /// engine decodes a fraction of the bytes.
    /// [`ScreencastFrame::crop`] maps through the frame's own size, so a
    /// region is cut the same at any scale. Taking effect restarts the
    /// screencast: a frame waiting to be taken is dropped, and so is every
    /// frame Chrome painted at the old scale, before it restarted.
    pub fn set_screencast_scale(&mut self, scale: f64) -> io::Result<()> {
        let scale = if scale.is_finite() {
            scale.clamp(0.01, 1.0)
        } else {
            1.0
        };
        if (scale - self.scale).abs() < f64::EPSILON {
            return Ok(());
        }
        self.scale = scale;
        if self.commands.is_none() {
            return Ok(());
        }
        let ack = {
            let mut shared = lock(&self.shared);
            shared.frame = None;
            shared.restarts_asked += 1;
            shared.raw.take().and_then(|(_, _, ack)| ack)
        };
        if let Some(ack) = ack {
            self.send(Request::Ack(ack))?;
        }
        self.send(Request::ScreencastScale(scale))
    }

    /// The screencast's frames as PNG (`true`: every pixel as Chrome
    /// painted it) or as JPEG (`false`, the default: fewer bytes from the
    /// browser, with JPEG's blur around text and its blocks, which also
    /// make two frames of the same pixels differ once the page scrolled).
    /// An app that draws the page itself as pixels, and compares frames
    /// to send only what changed, asks for PNG; one that crops a playing
    /// video keeps JPEG. Taking effect restarts the screencast, as a new
    /// [scale](Self::set_screencast_scale) does.
    pub fn set_screencast_lossless(&mut self, lossless: bool) -> io::Result<()> {
        if lossless == self.lossless {
            return Ok(());
        }
        self.lossless = lossless;
        if self.commands.is_none() {
            return Ok(());
        }
        let ack = {
            let mut shared = lock(&self.shared);
            shared.frame = None;
            shared.restarts_asked += 1;
            shared.raw.take().and_then(|(_, _, ack)| ack)
        };
        if let Some(ack) = ack {
            self.send(Request::Ack(ack))?;
        }
        self.send(Request::ScreencastLossless(lossless))
    }

    /// How many device pixels Chrome paints a CSS pixel in (1 by default;
    /// kept within 1 to 4): `Emulation.setDeviceMetricsOverride`'s
    /// `deviceScaleFactor`. The page's layout stays as it is (its size in
    /// CSS pixels does not change); its text and pictures are painted
    /// sharper, the page sees it as `devicePixelRatio`, and the
    /// screencast's frames and screenshots grow by it, so an app that
    /// draws the page's pixels in a terminal whose cells are larger than
    /// the page's asks for the pixels the terminal has.
    /// [`ScreencastFrame::crop`] and [`FrameMeta`] stay in CSS pixels.
    /// Taking effect restarts the screencast, as a new
    /// [scale](Self::set_screencast_scale) does.
    pub fn set_device_scale(&mut self, scale: f64) -> io::Result<()> {
        let scale = if scale.is_finite() {
            scale.clamp(1.0, 4.0)
        } else {
            1.0
        };
        if (scale - self.device_scale).abs() < f64::EPSILON {
            return Ok(());
        }
        self.device_scale = scale;
        if self.commands.is_none() {
            return Ok(());
        }
        let ack = {
            let mut shared = lock(&self.shared);
            shared.frame = None;
            shared.restarts_asked += 1;
            shared.raw.take().and_then(|(_, _, ack)| ack)
        };
        if let Some(ack) = ack {
            self.send(Request::Ack(ack))?;
        }
        self.send(Request::DeviceScale(scale))
    }

    /// Screencast only `area` of the document (`None`: the viewport), where
    /// one region is all the app shows of the frames: Chrome encodes, and
    /// the engine decodes, that region's pixels rather than the whole
    /// viewport's. The page sees no change (`setDeviceMetricsOverride`'s
    /// `viewport`, the visible area): its layout, scroll position, input
    /// and screenshots stay. Chrome paints only what its viewport holds, so
    /// the area is one the viewport shows. Frames are of the area's size
    /// (times the [scale](Self::set_screencast_scale)), and say where they
    /// were taken as the area's top left, so [`ScreencastFrame::crop`] cuts
    /// a rectangle of the document from them as from a frame of the
    /// viewport. Taking effect restarts the screencast: a frame waiting to
    /// be taken is dropped, and so is every frame Chrome painted before it
    /// restarted, whatever its size. The capture scope stays: the page did
    /// not change.
    pub fn set_screencast_area(&mut self, area: Option<ScreencastArea>) -> io::Result<()> {
        if area == self.area {
            return Ok(());
        }
        self.area = area;
        if self.commands.is_none() {
            return Ok(());
        }
        let ack = {
            let mut shared = lock(&self.shared);
            shared.frame = None;
            shared.restarts_asked += 1;
            shared.raw.take().and_then(|(_, _, ack)| ack)
        };
        if let Some(ack) = ack {
            self.send(Request::Ack(ack))?;
        }
        self.send(Request::ScreencastArea(area))
    }

    /// The newest screencast frame since the last call, with where it was
    /// taken (its scroll position, for [`ScreencastFrame::crop`]). On
    /// demand, it is decoded now, and acknowledged if it was not as it
    /// came, which lets Chrome send the next.
    pub fn take_screencast(&mut self) -> Option<ScreencastFrame> {
        self.take_scoped(None)
    }

    /// The current capture scope, once the requested viewport is applied.
    pub fn screencast_scope(&self) -> Option<ScreencastScope> {
        let state = lock(&self.shared);
        (state.applied_viewport == Some(state.viewport_revision)).then(|| ScreencastScope {
            owner: Arc::downgrade(&self.shared),
            revision: state.revision,
        })
    }

    /// Whether a model read stayed in this engine's document and applied viewport.
    pub fn screencast_scope_is_current(&self, scope: &ScreencastScope) -> bool {
        let state = lock(&self.shared);
        self.scope_matches(&state, scope)
    }

    fn scope_matches(&self, state: &Shared, scope: &ScreencastScope) -> bool {
        Weak::ptr_eq(&scope.owner, &Arc::downgrade(&self.shared))
            && scope.revision == state.revision
            && state.applied_viewport == Some(state.viewport_revision)
    }

    /// Take only a frame in `scope`. A fresh frame for a newer scope remains
    /// pending for its model; a navigation/resize during decode discards only
    /// that old decode, without consuming a later frame.
    pub fn take_screencast_for(&mut self, scope: &ScreencastScope) -> Option<ScreencastFrame> {
        self.take_scoped(Some(scope))
    }

    fn take_scoped(&mut self, scope: Option<&ScreencastScope>) -> Option<ScreencastFrame> {
        let (raw, decoded, revision, expect, limit) = {
            let mut shared = lock(&self.shared);
            if scope.is_some_and(|scope| !self.scope_matches(&shared, scope)) {
                return None;
            }
            let meta = shared.meta;
            (
                shared.raw.take(),
                shared.frame.take().map(|p| (p, meta)),
                shared.revision,
                shared.expect,
                shared.limit,
            )
        };
        let frame = if let Some((data, meta, ack)) = raw {
            if let Some(ack) = ack {
                let _ = self.send(Request::Ack(ack));
            }
            decode_frame(&data, limit, self.lossless)
                .filter(|pixels| whole(pixels, expect))
                .map(|pixels| ScreencastFrame { pixels, meta })
        } else {
            decoded.map(|(pixels, meta)| ScreencastFrame { pixels, meta })
        };
        (lock(&self.shared).revision == revision)
            .then_some(frame)
            .flatten()
    }

    /// The CSS pixels one cell of the pane stands for (default 10 x 20),
    /// each clamped to 1..=512: the page is laid out at the pane's size
    /// times this.
    #[must_use]
    pub fn cell_pixels(mut self, width: u32, height: u32) -> ChromeEngine {
        self.cell = (
            width.clamp(1, MAX_CELL_PIXELS),
            height.clamp(1, MAX_CELL_PIXELS),
        );
        self
    }

    /// End every browser an engine started: [`rich_embed::end_all`](crate::end_all),
    /// which ends every program and browser this crate started.
    #[deprecated(since = "0.1.0", note = "use `rich_embed::end_all`")]
    pub fn end_all() {
        crate::end_all();
    }

    /// The browser in [`BROWSER_VARIABLE`](Self::BROWSER_VARIABLE), if it
    /// names a file; else the first on `PATH` by
    /// [`BINARY_NAMES`](Self::BINARY_NAMES), or in a usual install
    /// location.
    pub fn find() -> Option<PathBuf> {
        ChromeEngine::find_with(std::env::var_os(Self::BROWSER_VARIABLE))
    }

    /// [`find`](Self::find), with `named` as the variable's value.
    fn find_with(named: Option<std::ffi::OsString>) -> Option<PathBuf> {
        if let Some(named) = named.map(PathBuf::from)
            && named.is_file()
        {
            return Some(named);
        }
        let path = std::env::var_os("PATH").unwrap_or_default();
        for name in Self::BINARY_NAMES {
            for dir in std::env::split_paths(&path) {
                let candidate = dir.join(name);
                if candidate.is_file() {
                    return Some(candidate);
                }
                let exe = candidate.with_extension("exe");
                if cfg!(windows) && exe.is_file() {
                    return Some(exe);
                }
            }
        }
        KNOWN_PATHS
            .iter()
            .map(PathBuf::from)
            .find(|path| path.is_file())
    }

    /// The page's DevTools, for commands of the app's own. Starts the
    /// browser if it has not started.
    pub fn devtools(&mut self) -> io::Result<DevTools> {
        if self.commands.is_none() {
            self.start()?;
        }
        Ok(DevTools {
            calls: Arc::clone(&self.calls),
            listeners: Arc::clone(&self.listeners),
            front: Arc::clone(&self.wanted),
        })
    }

    /// The page in front: the one every other method of the engine is
    /// about (navigation, input, frames, [`devtools`](Self::devtools)).
    pub fn page(&self) -> PageId {
        PageId(self.front)
    }

    /// The engine's pages, oldest first: the one in front and those in
    /// the background.
    pub fn pages(&self) -> Vec<PageId> {
        self.pages.iter().copied().map(PageId).collect()
    }

    /// Open `url` in another page, which comes in front. The page that
    /// was in front goes to the background and stays loaded: its
    /// document, its scroll position, a form's text and what it plays are
    /// kept, and [`activate_page`](Self::activate_page) brings it back as
    /// it was. Only the page in front is cast: a background page sends no
    /// frames, and its events reach no [`DevTools::listen`] listener.
    ///
    /// Each page is a Chrome target of its own, with its own renderer:
    /// the app bounds how many it keeps. Scripts and bindings the app
    /// added through [`devtools`](Self::devtools) are a page's own, so a
    /// new page needs them added again. The browser must be running
    /// (after the first [`open`](WebEngine::open)); a browser that goes
    /// takes its background pages with it.
    pub fn new_page(&mut self, url: &str) -> io::Result<PageId> {
        if self.commands.is_none() || self.ended() {
            return Err(gone());
        }
        let id = self.next_page;
        self.post(Request::NewPage(id, url.to_string()))?;
        self.left_front();
        self.next_page += 1;
        self.pages.push(id);
        self.front = id;
        self.wanted.store(id, Ordering::SeqCst);
        Ok(PageId(id))
    }

    /// Bring the background page `page` in front, as it was left. The
    /// page that was in front goes to the background. Nothing changes
    /// when `page` is in front already; a page that is not this engine's
    /// (closed, or of a browser that went) is `NotFound`.
    pub fn activate_page(&mut self, page: PageId) -> io::Result<()> {
        if page.0 == self.front {
            return Ok(());
        }
        if !self.pages.contains(&page.0) {
            return Err(io::Error::new(ErrorKind::NotFound, "no such page"));
        }
        self.post(Request::Activate(page.0))?;
        self.left_front();
        self.front = page.0;
        self.wanted.store(page.0, Ordering::SeqCst);
        Ok(())
    }

    /// What a browser's thread is set up with when it starts.
    fn wiring(&self) -> Wiring {
        Wiring {
            downloads: self.downloads.clone(),
            listeners: Arc::clone(&self.listeners),
            screencast: self.screencast,
            on_demand: self.on_demand,
            scale: self.scale,
            lossless: self.lossless,
            device_scale: self.device_scale,
            area: self.area,
            start_timeout: self.start_timeout,
            front: self.front,
            wanted: Arc::clone(&self.wanted),
        }
    }

    /// Another page is coming in front: from this call on, what was read
    /// or cast of the page that was is not the front page's. A capture
    /// scope taken before it is no longer current, and none is given
    /// until the new front page's viewport is applied.
    fn left_front(&mut self) {
        let mut state = lock(&self.shared);
        state.revision = state.revision.wrapping_add(1);
        state.applied_viewport = None;
        state.frame = None;
        state.raw = None;
    }

    /// Close the background page `page`: its target ends. The page in
    /// front cannot be closed (`InvalidInput`): bring another in front
    /// first. A page that is not this engine's is `NotFound`.
    pub fn close_page(&mut self, page: PageId) -> io::Result<()> {
        if page.0 == self.front {
            return Err(io::Error::new(
                ErrorKind::InvalidInput,
                "the page in front cannot be closed: activate another first",
            ));
        }
        let Some(at) = self.pages.iter().position(|p| *p == page.0) else {
            return Err(io::Error::new(ErrorKind::NotFound, "no such page"));
        };
        self.post(Request::ClosePage(page.0))?;
        self.pages.remove(at);
        Ok(())
    }

    /// Whether the browser this engine started has gone: its process
    /// exited (it crashed, or was killed), or its DevTools connection
    /// ended. The state's [`error`](PageState::error) says why. The next
    /// navigation ([`open`](WebEngine::open), [`reload`](WebEngine::reload),
    /// back or forward) starts another; other requests fail until then.
    pub fn ended(&self) -> bool {
        lock(&self.shared).ended
    }

    /// End what is left of the browser and start another, at a blank page,
    /// with this engine's settings. The page's history carries on: the
    /// next [`reload`](WebEngine::reload), back or forward opens the
    /// address the old browser was at, and back and forward go on from it
    /// through the old browser's entries; an [`open`](WebEngine::open)
    /// goes on from that address instead. [`DevTools`] handles made
    /// before reach the new browser, which has none of the old one's
    /// bindings, scripts and enabled domains: an app sets those up again
    /// before it navigates. Listeners stay.
    pub fn restart(&mut self) -> io::Result<()> {
        let kept = {
            let shared = lock(&self.shared);
            let (urls, at) = &shared.kept;
            match urls.get(*at) {
                Some(_) => (urls.clone(), *at),
                None if !shared.state.url.is_empty() => (vec![shared.state.url.clone()], 0),
                None => (Vec::new(), 0),
            }
        };
        self.retire();
        {
            let mut shared = lock(&self.shared);
            shared.ended = false;
            shared.state = PageState::default();
            shared.kept = (Vec::new(), 0);
            shared.revision = shared.revision.wrapping_add(1);
            shared.applied_viewport = None;
            // The new browser's session numbers its restarts from one
            // again: counts kept from the old one would leave every later
            // area or scale change unanswered, and its frames dropped.
            shared.restarts_asked = 0;
            shared.restarts_answered = 0;
            discard_frame(&mut shared);
        }
        self.carried = (!kept.0.is_empty()).then_some(kept);
        self.start()?;
        if let Some((columns, rows)) = self.size {
            let revision = lock(&self.shared).viewport_revision;
            self.send(Request::Resize(columns, rows, revision))?;
        }
        Ok(())
    }

    /// Forget the browser: end its process if it is still there, close the
    /// channels to its thread and remove its temporary profile.
    fn retire(&mut self) {
        RUNNING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|running| !std::ptr::eq(running.shared.as_ptr(), Arc::as_ptr(&self.shared)));
        // Closing the channel ends the thread's loop; the browser goes now.
        // Its thread may still be reading: it no longer speaks for the
        // engine.
        lock(&self.shared).generation += 1;
        self.commands = None;
        *self.calls.lock().unwrap_or_else(PoisonError::into_inner) = None;
        let child = lock(&self.shared).child.take();
        if let Some(mut child) = child {
            end_browser(&mut child);
        }
        if let Some(profile) = self.profile.take()
            && self.kept_profile.is_none()
        {
            remove_profile_later(profile);
        }
    }

    fn fail(&self, message: impl Into<String>) {
        lock(&self.shared).state.error = Some(message.into());
        notify(&self.shared);
    }

    /// Start the browser and the engine's thread.
    fn start(&mut self) -> io::Result<()> {
        if self.wire == Wire::Port && !self.debugging_port {
            let message = "DevTools would listen on a port of 127.0.0.1, which other \
                           users of this machine can reach: allow it with \
                           ChromeEngine::allow_debugging_port(true)";
            self.fail(message);
            return Err(io::Error::new(ErrorKind::PermissionDenied, message));
        }
        let Some(binary) = self.binary.clone().or_else(ChromeEngine::find) else {
            let message = format!(
                "no Chrome or Chromium found: install one, or name it with \
                 ChromeEngine::binary or {} (looked for {})",
                ChromeEngine::BROWSER_VARIABLE,
                ChromeEngine::BINARY_NAMES.join(", ")
            );
            self.fail(message.clone());
            return Err(io::Error::new(ErrorKind::NotFound, message));
        };
        // Checked before a temporary profile is made, so a refusal leaves
        // none behind.
        if let Downloads::Quarantine(dir) = &self.downloads {
            private_dir(dir).inspect_err(|error| self.fail(error.to_string()))?;
        }
        let profile = match &self.kept_profile {
            Some(dir) => {
                private_dir(dir).inspect_err(|error| self.fail(error.to_string()))?;
                dir.clone()
            }
            None => temporary_profile()?,
        };
        // The window's first size; the page is sized to the pane once
        // attached.
        let mut command = Command::new(&binary);
        command
            .args(launch_args(
                &profile, &self.args, 80, 24, self.cell, self.wire, self.audio,
            ))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped());
        // A group of its own, so ending it ends its helpers too (the
        // zygote, renderers, GPU and crash handler), which otherwise keep
        // writing to the profile while it is removed.
        #[cfg(unix)]
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
        let spawned = connect(&mut command, self.wire).and_then(|connect| {
            let child = command.spawn()?;
            Ok((child, connect))
        });
        // Our copies of the browser's ends of the pipe close with the
        // command, so its exit reads as the end of the pipe.
        drop(command);
        // The profile is the engine's to remove only once Chrome runs in
        // it; a failed start removes it here, so retries leave none behind.
        let (mut child, connect) = match spawned {
            Ok(spawned) => spawned,
            Err(error) => {
                if self.kept_profile.is_none() {
                    let _ = std::fs::remove_dir_all(&profile);
                }
                return Err(error);
            }
        };
        self.profile = Some(profile.clone());
        RUNNING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(Running {
                shared: Arc::downgrade(&self.shared),
                profile: self.kept_profile.is_none().then(|| profile.clone()),
            });
        let stderr = child.stderr.take().expect("piped stderr");
        let generation = {
            let mut shared = lock(&self.shared);
            shared.generation += 1;
            shared.child = Some(child);
            shared.generation
        };
        let (sender, receiver) = mpsc::channel();
        self.commands = Some(sender);
        // A browser that starts has one page, the one in front: the pages
        // of a browser that went are gone with it.
        self.pages = vec![self.front];
        let (calls, called) = mpsc::channel();
        *self.calls.lock().unwrap_or_else(PoisonError::into_inner) = Some(calls);
        let shared = Arc::clone(&self.shared);
        let cell = self.cell;
        let wiring = self.wiring();
        thread::spawn(move || {
            if let Err(error) = run(connect, stderr, receiver, called, &shared, cell, wiring) {
                thread_ended(&shared, generation, &error.to_string());
            }
        });
        Ok(())
    }

    fn send(&mut self, command: Request) -> io::Result<()> {
        let navigates = matches!(
            command,
            Request::Open(_) | Request::Reload | Request::Back | Request::Forward
        );
        if self.commands.is_none() {
            self.start()?;
        } else if self.ended() {
            if !navigates {
                return Err(gone());
            }
            self.restart()?;
        }
        let command = match self.carried.take() {
            // The first navigation after a restart says where the history
            // goes on from.
            Some((urls, at)) if navigates => {
                let (older, newer) = match &command {
                    Request::Open(_) => (urls[..=at].to_vec(), Vec::new()),
                    _ => (urls[..at].to_vec(), urls[at + 1..].to_vec()),
                };
                self.post(Request::Inherit(older, newer))?;
                lock(&self.shared).state.loading = true;
                match command {
                    Request::Open(url) => Request::Open(url),
                    _ => Request::Open(urls[at].clone()),
                }
            }
            carried => {
                self.carried = carried;
                command
            }
        };
        self.post(command)
    }

    fn post(&mut self, command: Request) -> io::Result<()> {
        if let Some(commands) = &self.commands {
            commands.send(command).map_err(|_| gone())?;
        }
        Ok(())
    }
}

/// A browser an engine started, for [`end_all`](crate::end_all): its
/// process (in the engine's shared state) and its temporary profile.
struct Running {
    shared: Weak<Mutex<Shared>>,
    profile: Option<PathBuf>,
}

/// Every browser started and not yet ended by its engine's `Drop`.
static RUNNING: Mutex<Vec<Running>> = Mutex::new(Vec::new());

/// Temporary profiles being removed on a thread of their own, for
/// [`end_all`](crate::end_all) to finish on the calling thread.
static REMOVING: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

/// End every browser an engine started and has not ended, and remove each
/// one's temporary profile, and every profile still being removed, on this
/// thread: [`end_all`](crate::end_all)'s part. An engine used after it has
/// no browser, and starts no other.
pub(crate) fn end_all() {
    let all = std::mem::take(&mut *RUNNING.lock().unwrap_or_else(PoisonError::into_inner));
    for running in all {
        if let Some(shared) = running.shared.upgrade() {
            let child = lock(&shared).child.take();
            if let Some(mut child) = child {
                end_browser(&mut child);
            }
        }
        if let Some(profile) = running.profile {
            remove_profile(&profile);
        }
    }
    let removing = REMOVING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    for profile in removing {
        remove_profile(&profile);
    }
}

/// Remove a temporary profile on a short-lived thread, so the thread that
/// ended the browser does not wait for its helpers to let go of it.
fn remove_profile_later(profile: PathBuf) {
    REMOVING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .push(profile.clone());
    let spawned = thread::Builder::new()
        .name("rich-embed profile removal".into())
        .spawn({
            let profile = profile.clone();
            move || {
                remove_profile(&profile);
                REMOVING
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .retain(|p| *p != profile);
            }
        });
    if spawned.is_err() {
        remove_profile(&profile);
        REMOVING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|p| *p != profile);
    }
}

impl Drop for ChromeEngine {
    fn drop(&mut self) {
        // This engine ends its own browser here.
        self.retire();
    }
}

/// How the browser exited, if it has (waiting a moment: its pipe closes
/// as it goes): the signal that killed it, or its exit status.
fn exited(child: &mut Child) -> Option<String> {
    for _ in 0..20 {
        match child.try_wait() {
            Ok(Some(status)) => {
                #[cfg(unix)]
                if let Some(signal) = std::os::unix::process::ExitStatusExt::signal(&status) {
                    let name = match signal {
                        6 => " (SIGABRT)",
                        9 => " (SIGKILL)",
                        11 => " (SIGSEGV)",
                        15 => " (SIGTERM)",
                        _ => "",
                    };
                    return Some(format!("killed by signal {signal}{name}"));
                }
                return status.code().map(|code| format!("exit status {code}"));
            }
            Ok(None) => thread::sleep(Duration::from_millis(25)),
            Err(_) => return None,
        }
    }
    None
}

/// End the browser and every helper in its process group, then reap it.
fn end_browser(child: &mut Child) {
    kill_group(child);
    let _ = child.kill();
    let _ = child.wait();
}

/// Kill the process group the browser leads, with SIGKILL.
#[cfg(unix)]
#[allow(unsafe_code)]
fn kill_group(child: &Child) {
    if let Ok(group) = libc::pid_t::try_from(child.id()) {
        // SAFETY: `killpg` takes plain integers. The browser has not been
        // reaped, so its id still names the group it leads.
        unsafe {
            libc::killpg(group, libc::SIGKILL);
        }
    }
}

/// Elsewhere only the browser itself is ended.
#[cfg(not(unix))]
fn kill_group(_child: &Child) {}

/// Remove a temporary profile. A helper the kill has not reached yet can
/// still write into it for a moment, so the removal is tried again for up
/// to a second while the directory is there.
fn remove_profile(profile: &std::path::Path) {
    for _ in 0..20 {
        let _ = std::fs::remove_dir_all(profile);
        if !profile.exists() {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

impl WebEngine for ChromeEngine {
    fn open(&mut self, url: &str) -> io::Result<()> {
        {
            let mut shared = lock(&self.shared);
            shared.state.loading = true;
            shared.state.error = None;
        }
        self.send(Request::Open(url.to_string()))
    }

    fn resize(&mut self, columns: u16, rows: u16) -> io::Result<()> {
        self.size = Some((columns, rows));
        let size = viewport(columns, rows, self.cell);
        let (revision, ack) = {
            let mut shared = lock(&self.shared);
            let ack = if shared.expected_viewport != Some(size) {
                shared.expected_viewport = Some(size);
                shared.viewport_revision = shared.viewport_revision.wrapping_add(1);
                shared.revision = shared.revision.wrapping_add(1);
                discard_frame(&mut shared)
            } else {
                None
            };
            (shared.viewport_revision, ack)
        };
        if let Some(ack) = ack {
            self.send(Request::Ack(ack))?;
        }
        self.send(Request::Resize(columns, rows, revision))
    }

    fn input(&mut self, input: WebInput) -> io::Result<()> {
        self.send(Request::Input(input))
    }

    fn back(&mut self) -> io::Result<()> {
        self.send(Request::Back)
    }

    fn forward(&mut self) -> io::Result<()> {
        self.send(Request::Forward)
    }

    fn reload(&mut self) -> io::Result<()> {
        self.send(Request::Reload)
    }

    fn poll(&mut self) -> Option<WebFrame> {
        lock(&self.shared).frame.take().map(WebFrame::Pixels)
    }

    fn state(&self) -> PageState {
        lock(&self.shared).state.clone()
    }

    fn set_notify(&mut self, notify: Notify) {
        lock(&self.shared).notify = Some(notify);
    }
}

/// The engine's ends of the browser's DevTools connection, before it runs.
enum Connect {
    /// Read the address from the browser's standard error, then connect.
    Port,
    /// Write to the browser's descriptor 3, read from its descriptor 4.
    #[cfg(unix)]
    Pipe(io::PipeWriter, io::PipeReader),
}

/// Set `command` up for `wire`: for the pipe, two pipes whose far ends the
/// browser gets as descriptors 3 (it reads) and 4 (it writes).
#[cfg_attr(not(unix), allow(unused_variables))]
fn connect(command: &mut Command, wire: Wire) -> io::Result<Connect> {
    match wire {
        #[cfg(unix)]
        Wire::Pipe => {
            use command_fds::{CommandFdExt, FdMapping};

            let (browser_reads, we_write) = io::pipe()?;
            let (we_read, browser_writes) = io::pipe()?;
            command
                .fd_mappings(vec![
                    FdMapping {
                        parent_fd: browser_reads.into(),
                        child_fd: 3,
                    },
                    FdMapping {
                        parent_fd: browser_writes.into(),
                        child_fd: 4,
                    },
                ])
                .map_err(|_| io::Error::other("descriptors 3 and 4 collide"))?;
            Ok(Connect::Pipe(we_write, we_read))
        }
        Wire::Port => Ok(Connect::Port),
    }
}

/// A new, empty directory for the browser's profile.
fn temporary_profile() -> io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    loop {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "rich-embed-chrome-{}-{n}-{nanos}",
            std::process::id()
        ));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        // This user's only: it holds the browser's cookies and its cache.
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        match builder.create(&dir) {
            Ok(()) => {
                #[cfg(test)]
                tests::MADE.with(|made| made.borrow_mut().push(dir.clone()));
                return Ok(dir);
            }
            Err(error) if error.kind() == ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

/// Make `dir` if it is missing, this user's only on Unix. One that is
/// there already is used only if it is a directory of this user's that no
/// one else can enter (on Unix): it holds cookies or downloaded files.
fn private_dir(dir: &Path) -> io::Result<()> {
    if dir.exists() {
        return check_private(dir);
    }
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    builder.create(dir)
}

/// Refuse `dir` unless it is a directory this user owns that no one else
/// can enter (no execute bit for its group or others).
#[cfg(unix)]
pub(crate) fn check_private(dir: &Path) -> io::Result<()> {
    use std::os::unix::fs::MetadataExt;
    let metadata = std::fs::metadata(dir)?;
    let refuse = |why: &str| {
        Err(io::Error::new(
            ErrorKind::PermissionDenied,
            format!("{} {why}", dir.display()),
        ))
    };
    if !metadata.is_dir() {
        return refuse("is not a directory");
    }
    if metadata.uid() != crate::effective_uid() {
        return refuse("belongs to another user");
    }
    if metadata.mode() & 0o011 != 0 {
        return refuse("can be entered by other users: make it this user's only (chmod 700)");
    }
    Ok(())
}

/// Elsewhere only a directory is asked for.
#[cfg(not(unix))]
pub(crate) fn check_private(dir: &Path) -> io::Result<()> {
    if std::fs::metadata(dir)?.is_dir() {
        Ok(())
    } else {
        Err(io::Error::new(
            ErrorKind::PermissionDenied,
            format!("{} is not a directory", dir.display()),
        ))
    }
}

/// A switch's name as the browser reads it: without its dashes (or a slash
/// on Windows) and its value, in lower case; `None` for an argument that is
/// not a switch.
fn switch_name(arg: &str) -> Option<String> {
    let name = arg.trim_start_matches(|c| c == '-' || (cfg!(windows) && c == '/'));
    if name.len() == arg.len() {
        return None;
    }
    Some(
        name.split('=')
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase(),
    )
}

/// Whether [`ChromeEngine::args`] passes `arg` on: a switch on
/// [`ChromeEngine::ALLOWED_SWITCHES`].
pub(crate) fn allowed_switch(arg: &str) -> bool {
    switch_name(arg).is_some_and(|name| ChromeEngine::ALLOWED_SWITCHES.contains(&name.as_str()))
        && !never_passed(arg)
}

/// Whether `arg` is never passed, even by [`ChromeEngine::unchecked_args`]:
/// it turns the sandbox off, moves DevTools, or lets other origins reach
/// DevTools.
pub(crate) fn never_passed(arg: &str) -> bool {
    turns_sandbox_off(arg)
        || moves_devtools(arg)
        || switch_name(arg).is_some_and(|name| name == "remote-allow-origins")
}

/// Whether `arg` is a switch that turns any part of the browser's sandbox
/// off (`--no-sandbox`, `--disable-setuid-sandbox`, `--single-process`, …),
/// in any spelling the browser reads as one: one dash or two (or a slash
/// on Windows), any case, with or without a value.
pub(crate) fn turns_sandbox_off(arg: &str) -> bool {
    let name = arg.trim_start_matches(|c| c == '-' || (cfg!(windows) && c == '/'));
    if name.len() == arg.len() {
        // Not a switch: an address.
        return false;
    }
    let name = name
        .split('=')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let value = arg.split_once('=').map(|(_, v)| v.to_ascii_lowercase());
    ((name.starts_with("no-") || name.starts_with("disable-")) && name.contains("sandbox"))
        || matches!(name.as_str(), "single-process" | "no-zygote" | "in-process-gpu")
        // A feature list that turns a sandbox feature off, or on (the
        // features whose names say "sandbox" are switches of its parts).
        || (matches!(name.as_str(), "disable-features" | "enable-features")
            && value.is_some_and(|value| value.contains("sandbox")))
}

/// Whether `arg` opens DevTools somewhere of its own
/// (`--remote-debugging-port`, `--remote-debugging-pipe`, …): the engine
/// chooses where DevTools goes, and a port would undo the pipe.
pub(crate) fn moves_devtools(arg: &str) -> bool {
    let name = arg.trim_start_matches(|c| c == '-' || (cfg!(windows) && c == '/'));
    name.len() != arg.len() && name.to_ascii_lowercase().starts_with("remote-debugging-")
}

/// The browser's command line: headless, with DevTools on `wire`, in its
/// own profile, without first-run screens, extensions or background
/// traffic, muted unless `audio`. Never a switch that turns the sandbox
/// off, nor one that moves DevTools elsewhere.
pub(crate) fn launch_args(
    profile: &Path,
    extra: &[String],
    columns: u16,
    rows: u16,
    cell: (u32, u32),
    wire: Wire,
    audio: bool,
) -> Vec<String> {
    let (width, height) = viewport(columns, rows, cell);
    let mut args = vec![
        "--headless=new".to_string(),
        wire.switch().to_string(),
        format!("--user-data-dir={}", profile.display()),
        format!("--window-size={width},{height}"),
        "--no-first-run".to_string(),
        "--no-default-browser-check".to_string(),
        "--disable-extensions".to_string(),
        "--disable-background-networking".to_string(),
        "--disable-sync".to_string(),
        "--hide-scrollbars".to_string(),
    ];
    if !audio {
        args.push("--mute-audio".to_string());
    }
    args.extend(extra.iter().filter(|arg| !never_passed(arg)).cloned());
    args.push("about:blank".to_string());
    args
}

/// The page's size in CSS pixels for a pane of `columns` x `rows` cells.
fn viewport(columns: u16, rows: u16, (cw, ch): (u32, u32)) -> (u32, u32) {
    (columns.max(1) as u32 * cw, rows.max(1) as u32 * ch)
}

/// `size` times `scale`, rounded up, at least a pixel.
fn scaled((width, height): (u32, u32), scale: f64) -> (u32, u32) {
    let by = |n: u32| ((f64::from(n) * scale).ceil() as u32).clamp(1, n.max(1));
    (by(width), by(height))
}

/// The DevTools address in a line of the browser's standard error.
pub(crate) fn devtools_url(line: &str) -> Option<String> {
    let at = line.find("ws://")?;
    let url = line[at..].trim();
    url.contains("/devtools/browser/").then(|| url.to_string())
}

/// A DevTools command: `{"id", "method", "params"}`, and the session it is
/// for (none: the browser itself).
pub(crate) fn command(id: u64, method: &str, params: Value, session: Option<&str>) -> String {
    let mut message = json!({"id": id, "method": method, "params": params});
    if let Some(session) = session {
        message["sessionId"] = Value::String(session.to_string());
    }
    message.to_string()
}

/// The DevTools modifier bits: Alt 1, Ctrl 2, Meta 4, Shift 8.
fn modifier_bits(modifiers: Modifiers) -> u8 {
    modifiers.alt as u8 + 2 * modifiers.ctrl as u8 + 8 * modifiers.shift as u8
}

/// A key's DOM name, its Windows virtual key code, and the text it types.
fn key_parts(key: Key) -> (String, u32, Option<String>) {
    let named = |name: &str, code: u32| (name.to_string(), code, None);
    match key.code {
        KeyCode::Char(c) => {
            let upper = c.to_ascii_uppercase();
            let code = if upper.is_ascii_alphanumeric() {
                upper as u32
            } else if c == ' ' {
                32
            } else {
                0
            };
            let text = (!key.modifiers.ctrl && !key.modifiers.alt).then(|| c.to_string());
            (c.to_string(), code, text)
        }
        KeyCode::Enter => ("Enter".into(), 13, Some("\r".into())),
        KeyCode::Tab => named("Tab", 9),
        KeyCode::BackTab => named("Tab", 9),
        KeyCode::Backspace => named("Backspace", 8),
        KeyCode::Delete => named("Delete", 46),
        KeyCode::Insert => named("Insert", 45),
        KeyCode::Escape => named("Escape", 27),
        KeyCode::Up => named("ArrowUp", 38),
        KeyCode::Down => named("ArrowDown", 40),
        KeyCode::Left => named("ArrowLeft", 37),
        KeyCode::Right => named("ArrowRight", 39),
        KeyCode::Home => named("Home", 36),
        KeyCode::End => named("End", 35),
        KeyCode::PageUp => named("PageUp", 33),
        KeyCode::PageDown => named("PageDown", 34),
        KeyCode::Menu => named("ContextMenu", 93),
        KeyCode::Modifier(which) => match which {
            ModifierKey::Shift => named("Shift", 16),
            ModifierKey::Ctrl => named("Control", 17),
            ModifierKey::Alt => named("Alt", 18),
            ModifierKey::Super => named("Meta", 91),
            _ => named("Unidentified", 0),
        },
        KeyCode::F(n) => (format!("F{n}"), 111 + n as u32, None),
        // A key this version does not know: the DOM's name for one.
        _ => named("Unidentified", 0),
    }
}

/// The `Input.dispatchKeyEvent` parameters for a key press: down (with its
/// text, if it types one) and up ([`ChromeEngine::key_events`]).
pub(crate) fn key_events(key: Key) -> Vec<Value> {
    let (name, code, text) = key_parts(key);
    let mut modifiers = modifier_bits(key.modifiers);
    if key.code == KeyCode::BackTab {
        modifiers |= 8;
    }
    let mut down = json!({
        "type": if text.is_some() { "keyDown" } else { "rawKeyDown" },
        "key": name,
        "windowsVirtualKeyCode": code,
        "modifiers": modifiers,
    });
    if let Some(text) = text {
        down["text"] = Value::String(text.clone());
        down["unmodifiedText"] = Value::String(text);
    }
    let up = json!({
        "type": "keyUp",
        "key": name,
        "windowsVirtualKeyCode": code,
        "modifiers": modifiers,
    });
    vec![down, up]
}

/// The `Input.dispatchMouseEvent` parameters for `mouse` at a cell of the
/// pane, at the middle of that cell in CSS pixels.
pub(crate) fn mouse_event(mouse: Mouse, (cw, ch): (u32, u32)) -> Value {
    let x = mouse.column as f64 * cw as f64 + cw as f64 / 2.0;
    let y = mouse.row as f64 * ch as f64 + ch as f64 / 2.0;
    let button = |b: Button| match b {
        Button::Left => "left",
        Button::Middle => "middle",
        Button::Right => "right",
        _ => "none",
    };
    let (kind, button, clicks) = match mouse.kind {
        MouseKind::Down(b) => ("mousePressed", button(b), 1),
        MouseKind::Up(b) => ("mouseReleased", button(b), 1),
        MouseKind::Drag(b) => ("mouseMoved", button(b), 0),
        MouseKind::Moved => ("mouseMoved", "none", 0),
        MouseKind::ScrollUp | MouseKind::ScrollDown => ("mouseWheel", "none", 0),
        // A mouse event this version does not know: a move, which does
        // nothing on its own.
        _ => ("mouseMoved", "none", 0),
    };
    let mut event = json!({
        "type": kind,
        "x": x,
        "y": y,
        "button": button,
        "clickCount": clicks,
        "modifiers": modifier_bits(mouse.modifiers),
    });
    if kind == "mouseWheel" {
        let rows = if mouse.kind == MouseKind::ScrollUp {
            -3.0
        } else {
            3.0
        };
        event["deltaX"] = json!(0);
        event["deltaY"] = json!(rows * ch as f64);
    }
    event
}

/// Standard base64, as DevTools sends screencast frames.
pub(crate) fn base64_decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut buffer = 0u32;
    let mut bits = 0;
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

/// Whether `pixels` are a whole frame of the size `expect` (`None`: any):
/// Chrome fits a frame in the size it was asked for, keeping its shape,
/// so both sides are within a rounding of it.
fn whole(pixels: &RgbFrame, expect: Option<(u32, u32)>) -> bool {
    expect.is_none_or(|(width, height)| {
        let near = |got: u32, want: u32| got.abs_diff(want) <= 2.max(want / 50);
        near(pixels.width(), width) && near(pixels.height(), height)
    })
}

/// A screencast frame (base64 JPEG, or PNG when lossless frames were
/// asked for) as RGB pixels, if it is an image of at most `limit` pixels
/// each way (with a pixel to spare for rounding).
fn decode_frame(data: &str, limit: (u32, u32), lossless: bool) -> Option<RgbFrame> {
    use image::ImageDecoder;
    let bytes = base64_decode(data)?;
    let (width, height) = (
        limit.0.saturating_add(2).min(MAX_FRAME_SIDE),
        limit.1.saturating_add(2).min(MAX_FRAME_SIDE),
    );
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(width);
    limits.max_image_height = Some(height);
    limits.max_alloc = Some((u64::from(width) * u64::from(height) * 4).min(MAX_FRAME_BYTES));
    // PNG only when it was asked for: else a frame is a JPEG or nothing.
    let image = if lossless && bytes.starts_with(b"\x89PNG") {
        let mut decoder = image::codecs::png::PngDecoder::new(io::Cursor::new(bytes)).ok()?;
        decoder.set_limits(limits).ok()?;
        let (w, h) = decoder.dimensions();
        if w > width || h > height {
            return None;
        }
        image::DynamicImage::from_decoder(decoder).ok()?.to_rgb8()
    } else {
        let mut decoder = image::codecs::jpeg::JpegDecoder::new(io::Cursor::new(bytes)).ok()?;
        decoder.set_limits(limits).ok()?;
        let (w, h) = decoder.dimensions();
        if w > width || h > height {
            return None;
        }
        image::DynamicImage::from_decoder(decoder).ok()?.to_rgb8()
    };
    RgbFrame::new(image.width(), image.height(), image.into_raw())
}

/// Wait for the browser to print where DevTools listens, then keep reading
/// its standard error so it never blocks on a full pipe.
fn devtools_address(stderr: ChildStderr) -> io::Result<String> {
    let (found, wait) = mpsc::channel();
    thread::spawn(move || {
        let mut found = Some(found);
        let mut last = String::new();
        for line in BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            if let Some(url) = devtools_url(&line) {
                if let Some(found) = found.take() {
                    let _ = found.send(Ok(url));
                }
            } else if found.is_some() && !line.trim().is_empty() {
                last = line;
            }
        }
        if let Some(found) = found {
            let _ = found.send(Err(last));
        }
    });
    match wait.recv_timeout(START_TIMEOUT) {
        Ok(Ok(url)) => Ok(url),
        Ok(Err(last)) => Err(io::Error::other(if last.is_empty() {
            "the browser exited before DevTools started".to_string()
        } else {
            format!("the browser exited before DevTools started: {last}")
        })),
        Err(_) => Err(io::Error::new(
            ErrorKind::TimedOut,
            "the browser did not start DevTools in time",
        )),
    }
}

/// Keep reading the browser's standard error so it never blocks on a full
/// pipe; its last line, once it ends, says why the browser went.
#[cfg(unix)]
fn drain(stderr: ChildStderr) -> Receiver<String> {
    let (last_line, wait) = mpsc::channel();
    thread::spawn(move || {
        let mut last = String::new();
        for line in BufReader::new(stderr).lines() {
            let Ok(line) = line else { break };
            if !line.trim().is_empty() {
                last = line;
            }
        }
        let _ = last_line.send(last);
    });
    wait
}

/// The DevTools connection's messages, whichever way they travel.
enum Transport {
    /// A WebSocket on a port of `127.0.0.1`, read with a timeout.
    WebSocket(Box<WebSocket<TcpStream>>),
    /// NUL-ended JSON on a pipe each way, read on a thread of its own so
    /// the engine's thread can wait with a timeout.
    #[cfg(unix)]
    Pipe {
        write: io::PipeWriter,
        read: Receiver<Vec<u8>>,
        /// The browser's last line on standard error, once it ends.
        stderr: Receiver<String>,
    },
    /// A test's: what was sent, kept to be looked at; nothing comes back
    /// but what the test gives [`Session::message`] itself.
    #[cfg(test)]
    Script(Vec<String>),
}

impl Transport {
    /// Over the WebSocket the browser announced on its standard error.
    fn websocket(stderr: ChildStderr) -> io::Result<Transport> {
        let url = devtools_address(stderr)?;
        let address = url
            .trim_start_matches("ws://")
            .split('/')
            .next()
            .unwrap_or_default()
            .to_string();
        let stream = TcpStream::connect(&address)?;
        let config = tungstenite::protocol::WebSocketConfig::default()
            .max_message_size(Some(MAX_MESSAGE))
            .max_frame_size(Some(MAX_MESSAGE));
        let (socket, _) =
            tungstenite::client::client_with_config(url.as_str(), stream, Some(config))
                .map_err(|error| io::Error::other(error.to_string()))?;
        socket.get_ref().set_read_timeout(Some(POLL))?;
        Ok(Transport::WebSocket(Box::new(socket)))
    }

    /// Over the pipe to the browser's descriptors 3 and 4.
    #[cfg(unix)]
    fn pipe(write: io::PipeWriter, read: io::PipeReader, stderr: ChildStderr) -> Transport {
        let (messages, receive) = mpsc::channel();
        thread::spawn(move || {
            let mut read = BufReader::new(read);
            // The pipe's end, or a message over the cap: the connection
            // ends, and the engine's thread hears so.
            while let Ok(Some(message)) = read_message(&mut read, MAX_MESSAGE) {
                if messages.send(message).is_err() {
                    break;
                }
            }
        });
        Transport::Pipe {
            write,
            read: receive,
            stderr: drain(stderr),
        }
    }

    fn send(&mut self, text: &str) -> io::Result<()> {
        match self {
            Transport::WebSocket(socket) => socket
                .send(Message::text(text))
                .map_err(|error| io::Error::other(error.to_string())),
            #[cfg(unix)]
            Transport::Pipe { write, .. } => {
                // JSON escapes NUL inside strings, so it only ever ends one.
                let mut bytes = Vec::with_capacity(text.len() + 1);
                bytes.extend_from_slice(text.as_bytes());
                bytes.push(0);
                io::Write::write_all(write, &bytes)?;
                io::Write::flush(write)
            }
            #[cfg(test)]
            Transport::Script(sent) => {
                sent.push(text.to_string());
                Ok(())
            }
        }
    }

    /// The next message, or none if none came within [`POLL`].
    fn read(&mut self) -> io::Result<Option<String>> {
        match self {
            Transport::WebSocket(socket) => match socket.read() {
                Ok(Message::Text(text)) => Ok(Some(text.as_str().to_string())),
                Ok(Message::Close(_)) => Err(io::Error::other("the browser closed")),
                Ok(_) => Ok(None),
                Err(tungstenite::Error::Io(error))
                    if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) =>
                {
                    Ok(None)
                }
                Err(error) => Err(io::Error::other(error.to_string())),
            },
            #[cfg(unix)]
            Transport::Pipe { read, stderr, .. } => match read.recv_timeout(POLL) {
                Ok(message) => Ok(Some(String::from_utf8_lossy(&message).into_owned())),
                Err(mpsc::RecvTimeoutError::Timeout) => Ok(None),
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    let last = stderr
                        .recv_timeout(Duration::from_secs(1))
                        .unwrap_or_default();
                    Err(io::Error::other(if last.is_empty() {
                        "the browser closed".to_string()
                    } else {
                        format!("the browser closed: {last}")
                    }))
                }
            },
            #[cfg(test)]
            Transport::Script(_) => Ok(None),
        }
    }
}

/// The next NUL-ended message on `read`, without its NUL; `None` at the
/// end. A message longer than `cap` bytes is an error, read no further, so
/// memory stays bounded.
#[cfg_attr(not(unix), allow(dead_code))]
pub(crate) fn read_message(read: &mut impl BufRead, cap: usize) -> io::Result<Option<Vec<u8>>> {
    let mut message = Vec::new();
    loop {
        let buffer = read.fill_buf()?;
        if buffer.is_empty() {
            // A message cut off by the end is dropped with it.
            return Ok(None);
        }
        let (part, ended) = match buffer.iter().position(|&b| b == 0) {
            Some(at) => (&buffer[..at], Some(at + 1)),
            None => (buffer, None),
        };
        if message.len() + part.len() > cap {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                format!("a DevTools message over {} MiB", cap / (1024 * 1024)),
            ));
        }
        message.extend_from_slice(part);
        let used = ended.unwrap_or(buffer.len());
        read.consume(used);
        if ended.is_some() {
            return Ok(Some(message));
        }
    }
}

/// How long after Chrome refuses the screencast's start it is asked again:
/// a navigation's swap of renderers takes a few milliseconds. Each refusal
/// in a row doubles it, up to [`RETRY_MAX`].
const RETRY: Duration = Duration::from_millis(50);
const RETRY_MAX: Duration = Duration::from_secs(1);

/// How long a page may send no frame after its screencast has started, or
/// after a navigation, before the screencast is started again: Chrome sends
/// one as soon as it has painted, and a page that does not change sends no
/// other if that one is lost. Each time in a row doubles it, up to
/// [`SILENT_STARTS`] times: a page may have nothing to show.
const SILENT: Duration = Duration::from_secs(1);
const SILENT_STARTS: u32 = 4;

/// What a pending command's answer is for.
enum Pending {
    CreateTarget,
    Attach,
    History,
    Viewport(u64),
    /// The screencast started again after its area changed (the restart's
    /// number): frames before its answer were painted before the change.
    Restarted(u64),
    /// The screencast started.
    Started,
    /// An app's, through [`DevTools`]: the answer goes back to it.
    Call(Sender<Answer>),
    Other,
}

/// The engine's own event, for [`DevTools::listen`]: it answered a script
/// dialog.
const DIALOG_ANSWERED: &str = "RichEmbed.dialogAnswered";

/// How long after a page asks for a window (`Page.windowOpen`) a new page
/// target is taken for it.
const POPUP_WINDOW: Duration = Duration::from_secs(5);

/// The DevTools connection, on the engine's thread.
struct Session {
    transport: Transport,
    next: u64,
    pending: Vec<(u64, Pending)>,
    session: Option<String>,
    target: Option<String>,
    /// History entries' ids and addresses, and the current one's index.
    history: Vec<i64>,
    urls: Vec<String>,
    current: usize,
    /// A restarted browser's history from before ([`Request::Inherit`]):
    /// the addresses before Chrome's first entry, and after its last. Back
    /// and forward go on into them; a new entry ends `newer`.
    older: Vec<String>,
    newer: Vec<String>,
    /// A navigation of ours into `older` or `newer` is under way, from the
    /// address Chrome was at: once Chrome's history is at another, it is
    /// cleared, so it holds that entry only.
    crossing: Option<String>,
    /// The id of the last history reset: a history read asked before it
    /// holds entries Chrome no longer has.
    reset: u64,
    /// The page's renderer crashed: calls to it fail at once until it is
    /// reloaded.
    crashed: bool,
    /// The page's area in cells, for the viewport and the screencast.
    size: (u16, u16),
    viewport_revision: u64,
    cell: (u32, u32),
    /// What the app asked for before the page was attached.
    waiting: Vec<Request>,
    /// The app's DevTools calls made before the page was attached.
    calls: Vec<Call>,
    listeners: Listeners,
    /// Whether frames stream in.
    screencast: bool,
    /// Whether frames wait, undecoded, to be taken.
    on_demand: bool,
    /// The frames as a fraction of the viewport's size.
    scale: f64,
    /// Whether the frames are PNG, not JPEG.
    lossless: bool,
    /// Device pixels per CSS pixel.
    device_scale: f64,
    /// The part of the document the screencast shows, if not the viewport.
    area: Option<ScreencastArea>,
    /// The area's changes, counted, and the one whose restart Chrome has
    /// not answered yet: until it does, a frame may have been painted
    /// before the change, and placed at the new area it would be cut in
    /// the wrong place, so it is dropped.
    restarts: u64,
    restarting: Option<u64>,
    /// The number of the last command that started the screencast: a
    /// refusal of an earlier one no longer matters.
    start: u64,
    /// When to start the screencast again, as Chrome refused it: it does
    /// while a navigation swaps the page's renderer, after it has taken
    /// the `Page.stopScreencast` before, so no frame would ever come.
    retry: Option<Instant>,
    /// How long the next retry waits.
    retry_wait: Duration,
    /// How many times in a row the screencast was started again as no
    /// frame came: [`SILENT_STARTS`] at most.
    silent_starts: u32,
    /// Whether [`retry`](Self::retry) is for a frame that has not come.
    silent: bool,
    /// Until when a page target the engine did not make is taken for the
    /// window a page asked for ([`POPUP_WINDOW`]).
    popup_until: Option<Instant>,
    /// The pages in the background, by id: each keeps its target, so its
    /// document, its scroll position and what it plays stay as they are.
    parked: Vec<(u64, Parked)>,
    /// The id of the page in front.
    front: u64,
    /// The page the engine has in front, as its own thread last set it:
    /// ahead of [`front`](Self::front) while a change of page waits in
    /// the requests.
    wanted: Front,
    /// The highest page id this browser has had in front: a call for a
    /// higher one is for a page still to come.
    newest: u64,
}

/// What the engine's thread is set up with besides its channels.
struct Wiring {
    downloads: Downloads,
    listeners: Listeners,
    screencast: bool,
    on_demand: bool,
    scale: f64,
    lossless: bool,
    device_scale: f64,
    area: Option<ScreencastArea>,
    start_timeout: Duration,
    /// The id of the page the browser starts with: the engine's page in
    /// front, which keeps its id across a restart.
    front: u64,
    /// The page the engine has in front, as its own thread last set it.
    wanted: Front,
}

/// The `Browser.setDownloadBehavior` parameters for `downloads`.
pub(crate) fn download_behavior(downloads: &Downloads) -> Value {
    match downloads {
        Downloads::Deny => json!({"behavior": "deny"}),
        Downloads::Quarantine(dir) => json!({
            "behavior": "allowAndName",
            "downloadPath": dir.display().to_string(),
            "eventsEnabled": true,
        }),
    }
}

impl Session {
    /// The session of a browser that just started: no page yet, and the
    /// page it will open numbered as the engine numbers its front one.
    fn new(transport: Transport, cell: (u32, u32), wiring: &Wiring) -> Session {
        Session {
            transport,
            next: 0,
            pending: Vec::new(),
            session: None,
            target: None,
            history: Vec::new(),
            urls: Vec::new(),
            current: 0,
            older: Vec::new(),
            newer: Vec::new(),
            crossing: None,
            reset: 0,
            crashed: false,
            size: (80, 24),
            viewport_revision: 0,
            cell,
            waiting: Vec::new(),
            calls: Vec::new(),
            listeners: Arc::clone(&wiring.listeners),
            screencast: wiring.screencast,
            on_demand: wiring.on_demand,
            scale: wiring.scale,
            lossless: wiring.lossless,
            device_scale: wiring.device_scale,
            area: wiring.area,
            restarts: 0,
            restarting: None,
            start: 0,
            retry: None,
            retry_wait: RETRY,
            silent_starts: 0,
            silent: false,
            popup_until: None,
            parked: Vec::new(),
            front: wiring.front,
            wanted: Arc::clone(&wiring.wanted),
            newest: wiring.front,
        }
    }

    fn send(&mut self, method: &str, params: Value, kind: Pending, page: bool) -> io::Result<()> {
        self.next += 1;
        let session = if page { self.session.clone() } else { None };
        let text = command(self.next, method, params, session.as_deref());
        self.pending.push((self.next, kind));
        self.transport.send(&text)
    }

    fn page(&mut self, method: &str, params: Value) -> io::Result<()> {
        self.send(method, params, Pending::Other, true)
    }

    /// Send an app's call to the page it was made for, or keep it until
    /// that page is there. The engine's thread changes the page in front
    /// before this thread hears of it, so a call can be for a page that
    /// is not in front here yet: one in the background gets it on its own
    /// session, one still to come gets it once it is attached, and one
    /// closed since refuses it. It never goes to whatever page happens to
    /// be in front. A crashed page answers nothing but a navigation, so
    /// anything else fails at once.
    fn call(&mut self, call: Call) -> io::Result<()> {
        if call.page != self.front {
            let parked = self.parked.iter().find(|(id, _)| *id == call.page);
            return match parked {
                Some((_, page)) if page.crashed && !NAVIGATIONS.contains(&call.method.as_str()) => {
                    let _ = call.answer.send(Err(DevToolsError::Crashed));
                    Ok(())
                }
                Some((_, page)) => match page.session.clone() {
                    Some(session) => {
                        self.next += 1;
                        let text = command(self.next, &call.method, call.params, Some(&session));
                        self.pending.push((self.next, Pending::Call(call.answer)));
                        self.transport.send(&text)
                    }
                    None => {
                        let _ = call.answer.send(Err(DevToolsError::PageClosed));
                        Ok(())
                    }
                },
                // A page this browser has not had yet: its request is
                // still on its way here.
                None if call.page > self.newest => {
                    self.calls.push(call);
                    Ok(())
                }
                None => {
                    let _ = call.answer.send(Err(DevToolsError::PageClosed));
                    Ok(())
                }
            };
        }
        if self.session.is_none() {
            self.calls.push(call);
            return Ok(());
        }
        if self.crashed && !NAVIGATIONS.contains(&call.method.as_str()) {
            let _ = call.answer.send(Err(DevToolsError::Crashed));
            return Ok(());
        }
        self.send(&call.method, call.params, Pending::Call(call.answer), true)
    }

    /// Go to `url`, an address of `older` or `newer`: Chrome has no entry
    /// for it.
    fn cross(&mut self, url: String, from: String) -> io::Result<()> {
        self.crossing = Some(from);
        self.page("Page.navigate", json!({ "url": url }))
    }

    /// The address of Chrome's current entry, as last read.
    fn here(&self) -> String {
        self.urls.get(self.current).cloned().unwrap_or_default()
    }

    /// The size the screencast's frames are asked for (`maxWidth`,
    /// `maxHeight`).
    fn frame_limit(&self) -> (u32, u32) {
        let (width, height) = viewport(self.size.0, self.size.1, self.cell);
        let shown = self.area.map_or((width, height), |a| (a.width, a.height));
        self.sized(shown)
    }

    /// The frame's size in pixels for `shown` CSS pixels of the page: at
    /// the screencast's scale, in device pixels.
    fn sized(&self, shown: (u32, u32)) -> (u32, u32) {
        let (width, height) = scaled(shown, self.scale);
        let by = |n: u32| ((f64::from(n) * self.device_scale).ceil() as u32).max(1);
        (by(width), by(height))
    }

    fn screencast(&mut self) -> io::Result<()> {
        self.retry = None;
        self.silent = false;
        let (width, height) = viewport(self.size.0, self.size.1, self.cell);
        self.send(
            "Emulation.setDeviceMetricsOverride",
            device_metrics(width, height, self.area, self.device_scale),
            Pending::Viewport(self.viewport_revision),
            true,
        )?;
        self.page("Page.stopScreencast", json!({}))?;
        if !self.screencast {
            return Ok(());
        }
        let shown = self.area.map_or((width, height), |a| (a.width, a.height));
        let (max_width, max_height) = self.sized(shown);
        let params = if self.lossless {
            json!({"format": "png", "maxWidth": max_width,
                   "maxHeight": max_height, "everyNthFrame": 1})
        } else {
            json!({"format": "jpeg", "quality": 70, "maxWidth": max_width,
                   "maxHeight": max_height, "everyNthFrame": 1})
        };
        let kind = self.restarting.map_or(Pending::Started, Pending::Restarted);
        self.send("Page.startScreencast", params, kind, true)?;
        self.start = self.next;
        Ok(())
    }

    /// Chrome refused the screencast's start, command `id`: ask again
    /// soon, unless another was sent since.
    fn screencast_refused(&mut self, id: u64) {
        if id == self.start && self.screencast {
            self.retry = Some(Instant::now() + self.retry_wait);
            self.retry_wait = (self.retry_wait * 2).min(RETRY_MAX);
            self.silent = false;
        }
    }

    /// A frame is due: start the screencast again if none comes.
    fn frame_due(&mut self) {
        if self.screencast && self.silent_starts < SILENT_STARTS {
            self.retry = Some(Instant::now() + SILENT * 2u32.pow(self.silent_starts));
            self.silent = true;
        }
    }

    /// A frame came, and was kept.
    fn frame_came(&mut self) {
        self.silent_starts = 0;
        if std::mem::take(&mut self.silent) {
            self.retry = None;
        }
    }

    /// Start a refused or silent screencast again when it is time. A
    /// crashed page refuses everything: its retry waits for it to come back.
    fn retry_screencast(&mut self, now: Instant) -> io::Result<()> {
        if self.retry.is_some_and(|at| at <= now) && !self.crashed {
            if self.silent {
                self.silent_starts += 1;
            }
            self.screencast()?;
        }
        Ok(())
    }

    fn ensure_viewport(&mut self, shared: &Mutex<Shared>) -> io::Result<()> {
        let revision = lock(shared).viewport_revision;
        if lock(shared).applied_viewport != Some(revision)
            && !self
                .pending
                .iter()
                .any(|(_, p)| matches!(p, Pending::Viewport(r) if *r == revision))
        {
            self.screencast()?;
        }
        Ok(())
    }

    fn history(&mut self) -> io::Result<()> {
        self.send(
            "Page.getNavigationHistory",
            json!({}),
            Pending::History,
            true,
        )
    }

    /// The page in front goes to the background: its screencast stops
    /// (frames are the front page's only), and answers still on their way
    /// to it no longer set the engine's state.
    fn park(&mut self, shared: &Mutex<Shared>) -> io::Result<()> {
        if self.session.is_some() {
            self.page("Page.stopScreencast", json!({}))?;
        }
        for (_, pending) in &mut self.pending {
            if matches!(
                pending,
                Pending::History | Pending::Viewport(_) | Pending::Restarted(_) | Pending::Started
            ) {
                *pending = Pending::Other;
            }
        }
        self.retry = None;
        self.retry_wait = RETRY;
        self.silent_starts = 0;
        self.silent = false;
        if let Some(restart) = self.restarting.take() {
            let mut state = lock(shared);
            state.restarts_answered = state.restarts_answered.max(restart);
        }
        let parked = Parked {
            session: self.session.take(),
            target: self.target.take(),
            history: std::mem::take(&mut self.history),
            urls: std::mem::take(&mut self.urls),
            current: std::mem::take(&mut self.current),
            older: std::mem::take(&mut self.older),
            newer: std::mem::take(&mut self.newer),
            crossing: self.crossing.take(),
            reset: self.reset,
            crashed: std::mem::take(&mut self.crashed),
        };
        self.parked.push((self.front, parked));
        // What is drawn and known is the old page's: none of it is the
        // new front's.
        // (The engine moved the revision on when it asked for the change,
        // so a reading begun since is the new front's.)
        let mut state = lock(shared);
        state.frame = None;
        state.raw = None;
        state.applied_viewport = None;
        state.state = PageState::default();
        Ok(())
    }

    /// A request of the engine's: one about its pages, or one for the
    /// page in front.
    fn route(&mut self, command: Request, shared: &Mutex<Shared>) -> io::Result<()> {
        if self.session.is_none() {
            self.waiting.push(command);
            return Ok(());
        }
        match command {
            Request::NewPage(id, url) => {
                self.park(shared)?;
                self.front = id;
                self.newest = self.newest.max(id);
                lock(shared).state.loading = true;
                self.send(
                    "Target.createTarget",
                    json!({"url": url}),
                    Pending::CreateTarget,
                    false,
                )
            }
            Request::Activate(id) => {
                let Some(at) = self.parked.iter().position(|(page, _)| *page == id) else {
                    return Ok(());
                };
                self.park(shared)?;
                let (_, page) = self.parked.remove(at);
                self.front = id;
                self.session = page.session;
                self.target = page.target;
                self.history = page.history;
                self.urls = page.urls;
                self.current = page.current;
                self.older = page.older;
                self.newer = page.newer;
                self.crossing = page.crossing;
                self.reset = page.reset;
                self.crashed = page.crashed;
                {
                    let mut state = lock(shared);
                    state.state.url = self.urls.get(self.current).cloned().unwrap_or_default();
                    state.state.crashed = self.crashed;
                }
                if let Some(target) = self.target.clone() {
                    self.send(
                        "Target.activateTarget",
                        json!({"targetId": target}),
                        Pending::Other,
                        false,
                    )?;
                }
                // Its viewport as the pane is now, its frames again, and
                // its history as Chrome has it.
                self.screencast()?;
                self.history()?;
                notify(shared);
                Ok(())
            }
            Request::ClosePage(id) => {
                let Some(at) = self.parked.iter().position(|(page, _)| *page == id) else {
                    return Ok(());
                };
                let (_, page) = self.parked.remove(at);
                match page.target {
                    Some(target) => self.send(
                        "Target.closeTarget",
                        json!({"targetId": target}),
                        Pending::Other,
                        false,
                    ),
                    None => Ok(()),
                }
            }
            command => self.apply(command),
        }
    }

    fn apply(&mut self, command: Request) -> io::Result<()> {
        if self.session.is_none() {
            self.waiting.push(command);
            return Ok(());
        }
        match command {
            Request::Open(url) => {
                if self.crossing.as_deref() == Some(url.as_str()) {
                    self.crossing = None;
                }
                self.page("Page.navigate", json!({"url": url}))
            }
            Request::Resize(columns, rows, revision) => {
                self.size = (columns, rows);
                self.viewport_revision = revision;
                self.screencast()
            }
            Request::Input(WebInput::Key(key)) => {
                for event in key_events(key) {
                    self.page("Input.dispatchKeyEvent", event)?;
                }
                Ok(())
            }
            Request::Input(WebInput::Mouse(mouse)) => {
                let event = mouse_event(mouse, self.cell);
                self.page("Input.dispatchMouseEvent", event)
            }
            Request::Input(WebInput::Paste(text)) => {
                self.page("Input.insertText", json!({"text": text}))
            }
            Request::Back if self.current > 0 => {
                let entry = self.history[self.current - 1];
                self.page("Page.navigateToHistoryEntry", json!({"entryId": entry}))
            }
            Request::Forward if self.current + 1 < self.history.len() => {
                let entry = self.history[self.current + 1];
                self.page("Page.navigateToHistoryEntry", json!({"entryId": entry}))
            }
            Request::Back if !self.older.is_empty() && self.crossing.is_none() => {
                let from = self.here();
                let mut newer = std::mem::take(&mut self.urls);
                newer.append(&mut self.newer);
                self.newer = newer;
                let url = self.older.pop().unwrap_or_default();
                self.cross(url, from)
            }
            Request::Forward if !self.newer.is_empty() && self.crossing.is_none() => {
                let from = self.here();
                let end = (self.current + 1).min(self.urls.len());
                self.older.extend(self.urls.drain(..end));
                let url = self.newer.remove(0);
                self.cross(url, from)
            }
            Request::Back | Request::Forward => Ok(()),
            // (The pages' own requests are [`route`](Self::route)'s.)
            Request::NewPage(..) | Request::Activate(_) | Request::ClosePage(_) => Ok(()),
            Request::Inherit(older, newer) => {
                self.older = older;
                self.newer = newer;
                // The navigation that comes next is a crossing too: the new
                // browser's blank page is no entry of the history.
                self.crossing = Some("about:blank".into());
                Ok(())
            }
            Request::Reload => self.page("Page.reload", json!({})),
            Request::Screencast(on) => {
                self.screencast = on;
                self.screencast()
            }
            Request::ScreencastScale(scale) => {
                // Like an area: frames Chrome painted at the old scale have
                // the same size in CSS pixels, and would be cut small.
                self.scale = scale;
                self.restarts += 1;
                self.restarting = Some(self.restarts);
                self.screencast()
            }
            Request::ScreencastArea(area) => {
                self.area = area;
                self.restarts += 1;
                self.restarting = Some(self.restarts);
                self.screencast()
            }
            Request::ScreencastLossless(lossless) => {
                self.lossless = lossless;
                self.restarts += 1;
                self.restarting = Some(self.restarts);
                self.screencast()
            }
            Request::DeviceScale(scale) => {
                // Frames painted at the old scale have another size.
                self.device_scale = scale;
                self.restarts += 1;
                self.restarting = Some(self.restarts);
                self.screencast()
            }
            Request::Ack(id) => self.page("Page.screencastFrameAck", json!({"sessionId": id})),
        }
    }

    /// Handle one message from the browser.
    fn message(&mut self, text: &str, shared: &Mutex<Shared>) -> io::Result<()> {
        let Ok(message) = serde_json::from_str::<Value>(text) else {
            return Ok(());
        };
        if let Some(id) = message.get("id").and_then(Value::as_u64) {
            let kind = self
                .pending
                .iter()
                .position(|(n, _)| *n == id)
                .map(|at| self.pending.remove(at).1)
                .unwrap_or(Pending::Other);
            let started = matches!(kind, Pending::Started | Pending::Restarted(_));
            if let Some(error) = message.get("error") {
                if started {
                    self.screencast_refused(id);
                }
                // A restart Chrome refused is answered all the same: else
                // every frame after it is dropped as painted before it.
                if let Pending::Restarted(restart) = kind {
                    if self.restarting == Some(restart) {
                        self.restarting = None;
                    }
                    let mut state = lock(shared);
                    state.restarts_answered = state.restarts_answered.max(restart);
                }
                return match kind {
                    // The history is asked for again at the next
                    // navigation event. A request sent while a navigation
                    // swaps the page's renderer process (from `about:blank`
                    // to a `file://` page, or to another site) is refused
                    // with "Not attached to an active page"; that must not
                    // end the engine.
                    Pending::Other
                    | Pending::History
                    | Pending::Viewport(_)
                    | Pending::Restarted(_)
                    | Pending::Started => Ok(()),
                    // An app's call failing fails only that call.
                    Pending::Call(answer) => {
                        let _ = answer.send(Err(DevToolsError::protocol(error)));
                        Ok(())
                    }
                    _ => Err(io::Error::other(error.to_string())),
                };
            }
            if started {
                self.retry_wait = RETRY;
                if id == self.start {
                    self.frame_due();
                }
            }
            let result = &message["result"];
            match kind {
                Pending::CreateTarget => {
                    let target = result["targetId"].as_str().unwrap_or_default().to_string();
                    self.target = Some(target.clone());
                    self.send(
                        "Target.attachToTarget",
                        json!({"targetId": target, "flatten": true}),
                        Pending::Attach,
                        false,
                    )?;
                }
                Pending::Attach => {
                    self.session = result["sessionId"].as_str().map(str::to_string);
                    self.page("Page.enable", json!({}))?;
                    // Its events (a crashed renderer, a detach) are not
                    // promised to a session that has not enabled it.
                    self.page("Inspector.enable", json!({}))?;
                    // The pages a page opens are announced, to be closed.
                    self.send(
                        "Target.setDiscoverTargets",
                        json!({"discover": true, "filter": [{"type": "page"}]}),
                        Pending::Other,
                        false,
                    )?;
                    self.screencast()?;
                    for command in std::mem::take(&mut self.waiting) {
                        self.route(command, shared)?;
                    }
                    for call in std::mem::take(&mut self.calls) {
                        self.call(call)?;
                    }
                }
                Pending::Call(answer) => {
                    let _ = answer.send(Ok(result.clone()));
                }
                Pending::History => {
                    let mut entries = result["entries"].as_array().cloned().unwrap_or_default();
                    let mut current = result["currentIndex"].as_u64().unwrap_or(0) as usize;
                    let url = |entry: &Value| entry["url"].as_str().unwrap_or_default().to_string();
                    let at = entries.get(current).map(url).unwrap_or_default();
                    let before = match &self.crossing {
                        _ if id < self.reset => return Ok(()),
                        // Still where the crossing set out from: of the
                        // entries it moved, or before it landed.
                        Some(from) if *from == at => return Ok(()),
                        // Landed: Chrome keeps this entry only, as older
                        // and newer hold the rest.
                        Some(_) => {
                            self.crossing = None;
                            self.page("Page.resetNavigationHistory", json!({}))?;
                            self.reset = self.next;
                            entries = entries.get(current).cloned().into_iter().collect();
                            current = 0;
                            0
                        }
                        None => self.history.len(),
                    };
                    self.history = entries
                        .iter()
                        .filter_map(|entry| entry["id"].as_i64())
                        .collect();
                    self.urls = entries.iter().map(url).collect();
                    self.current = current;
                    // A new entry of the page's own drops what was ahead.
                    if before > 0 && self.history.len() > before {
                        self.newer.clear();
                    }
                    let entry = entries.get(self.current);
                    {
                        let mut shared = lock(shared);
                        if let Some(entry) = entry {
                            if let Some(url) = entry["url"].as_str() {
                                shared.state.url = url.to_string();
                            }
                            shared.state.title =
                                entry["title"].as_str().unwrap_or_default().to_string();
                        }
                        shared.state.can_go_back = self.current > 0 || !self.older.is_empty();
                        shared.state.can_go_forward =
                            self.current + 1 < self.history.len() || !self.newer.is_empty();
                        let mut all = self.older.clone();
                        all.extend(self.urls.iter().cloned());
                        all.extend(self.newer.iter().cloned());
                        shared.kept = (all, self.older.len() + self.current);
                    }
                    notify(shared);
                }
                Pending::Viewport(revision) => {
                    // Not while the engine has asked for another page in
                    // front and this thread has not taken the change yet:
                    // the answer is the page left's, and a reading begun
                    // on it would pass for the new page's.
                    let mut state = lock(shared);
                    if state.viewport_revision == revision
                        && self.wanted.load(Ordering::SeqCst) == self.front
                    {
                        state.applied_viewport = Some(revision);
                    }
                }
                Pending::Restarted(restart) => {
                    if self.restarting == Some(restart) {
                        self.restarting = None;
                    }
                    let mut state = lock(shared);
                    state.restarts_answered = state.restarts_answered.max(restart);
                }
                Pending::Started | Pending::Other => {}
            }
            return Ok(());
        }
        let params = &message["params"];
        let method = message["method"].as_str().unwrap_or_default();
        if self.dialog_or_window(&message, method, params)? {
            return Ok(());
        }
        // The page's session's events and the browser's own; never another
        // target's.
        let ours = match message.get("sessionId").and_then(Value::as_str) {
            Some(id) => self.session.as_deref() == Some(id),
            None => true,
        };
        if !ours {
            return Ok(());
        }
        // The browser's own detach events name the target: only the page's
        // own ends the engine.
        if method == "Target.detachedFromTarget" {
            let session = params["sessionId"].as_str();
            let target = params["targetId"].as_str();
            let page = (session.is_some() && session == self.session.as_deref())
                || (target.is_some() && target == self.target.as_deref());
            if !page {
                return Ok(());
            }
        }
        // The engine has asked for another page in front and this thread
        // has not taken the change yet: the engine has already put away
        // what it knew of this page, so its frames and what it says of
        // its address and loading are not kept (they would be read as the
        // new front page's), and its events reach no listener, as a
        // background page's do not. That it crashed or went is still
        // heard: it stays true of the page when it comes back.
        if message.get("sessionId").is_some()
            && self.wanted.load(Ordering::SeqCst) != self.front
            && !matches!(
                method,
                "Inspector.targetCrashed" | "Inspector.detached" | "Target.detachedFromTarget"
            )
        {
            if let ("Page.screencastFrame", Some(ack)) = (method, params["sessionId"].as_i64()) {
                self.page("Page.screencastFrameAck", json!({"sessionId": ack}))?;
            }
            return Ok(());
        }
        // Retire the previous document's buffers before a listener can publish
        // the new document. A pending raw frame owns at most one outstanding ACK.
        if method == "Page.frameNavigated" && params["frame"].get("parentId").is_none() {
            let ack = {
                let mut state = lock(shared);
                state.revision = state.revision.wrapping_add(1);
                discard_frame(&mut state)
            };
            if let Some(ack) = ack {
                self.page("Page.screencastFrameAck", json!({"sessionId": ack}))?;
            }
            // The new document's own first frame may have come before this
            // and gone with the rest. A refused start's retry stays.
            self.silent_starts = 0;
            if self.retry.is_none() || self.silent {
                self.frame_due();
            }
        }
        if !method.is_empty() {
            deliver(&self.listeners, method, params);
        }
        match method {
            "Page.screencastFrame" => {
                let meta = FrameMeta::of(&params["metadata"]);
                let ack = params["sessionId"].as_i64();
                // Of the viewport, or of the area: Chrome gives an area's
                // frames the area's size.
                let expected = match self.area {
                    Some(a) => Some((a.width, a.height)),
                    None => lock(shared).expected_viewport,
                };
                let matching_viewport = expected.is_none_or(|(w, h)| {
                    meta.device_width == f64::from(w) && meta.device_height == f64::from(h)
                });
                let meta = placed(meta, self.area);
                let unanswered = {
                    let state = lock(shared);
                    state.restarts_asked > state.restarts_answered
                };
                if !matching_viewport || self.restarting.is_some() || unanswered {
                    if let Some(ack) = ack {
                        self.page("Page.screencastFrameAck", json!({"sessionId": ack}))?;
                    }
                    return Ok(());
                }
                if self.on_demand {
                    // Kept as sent, at most one frame ahead of the app
                    // ([`keep_frame`]). Without an id there is nothing to
                    // wait for.
                    if let (Some(data), Some(ack)) = (params["data"].as_str(), ack) {
                        let expect = self.area.map(|a| self.sized((a.width, a.height)));
                        let limit = self.frame_limit();
                        let now = {
                            let mut state = lock(shared);
                            state.expect = expect;
                            state.limit = limit;
                            keep_frame(&mut state.raw, data.to_string(), meta, ack)
                        };
                        if let Some(ack) = now {
                            self.page("Page.screencastFrameAck", json!({"sessionId": ack}))?;
                        }
                        self.frame_came();
                        notify(shared);
                        return Ok(());
                    }
                }
                if let Some(ack) = ack {
                    self.page("Page.screencastFrameAck", json!({"sessionId": ack}))?;
                }
                let expect = self.area.map(|a| self.sized((a.width, a.height)));
                if let Some(pixels) = params["data"]
                    .as_str()
                    .and_then(|data| decode_frame(data, self.frame_limit(), self.lossless))
                    .filter(|pixels| whole(pixels, expect))
                {
                    let mut state = lock(shared);
                    state.frame = Some(pixels);
                    state.meta = meta;
                    drop(state);
                    self.frame_came();
                    notify(shared);
                }
            }
            "Page.frameStartedLoading" | "Page.frameStoppedLoading" => {
                let main = params["frameId"].as_str() == self.target.as_deref();
                if main {
                    let started = message["method"] == "Page.frameStartedLoading";
                    lock(shared).state.loading = started;
                    notify(shared);
                    if !started {
                        self.history()?;
                    }
                }
            }
            "Page.frameNavigated" if params["frame"].get("parentId").is_none() => {
                self.recovered(shared);
                self.ensure_viewport(shared)?;
                if let Some(url) = params["frame"]["url"].as_str() {
                    lock(shared).state.url = url.to_string();
                    notify(shared);
                }
                self.history()?;
            }
            "Page.loadEventFired" => {
                self.ensure_viewport(shared)?;
                if self.crossing.is_some() {
                    self.history()?;
                }
            }
            "Page.navigatedWithinDocument" => {
                if let Some(url) = params["url"].as_str() {
                    lock(shared).state.url = url.to_string();
                    notify(shared);
                }
                self.history()?;
            }
            "Inspector.detached" | "Target.detachedFromTarget" => {
                return Err(io::Error::other("the page was closed"));
            }
            "Target.targetCrashed"
                if params["targetId"].as_str().is_some()
                    && params["targetId"].as_str() == self.target.as_deref() =>
            {
                self.page_crashed(shared);
            }
            "Inspector.targetCrashed" => self.page_crashed(shared),
            "Inspector.targetReloadedAfterCrash" => self.recovered(shared),
            _ => {}
        }
        Ok(())
    }

    /// What a page, in front or not, opens outside itself: no view of the
    /// engine's shows it.
    ///
    /// - A script dialog stops the page until it is answered, so it is
    ///   dismissed; a `beforeunload` question is answered yes, as the app
    ///   asked for the navigation. Then [`DIALOG_ANSWERED`] says so. In the
    ///   page in front it is left to a listener that has been given
    ///   `Page.javascriptDialogOpening`, which answers it itself; one that
    ///   has gone, or whose channel is full, answers nothing.
    /// - A window (`window.open`, a `target=_blank` link) would run unseen,
    ///   so it is closed, unless a listener that has been given
    ///   `Target.targetCreated` looks after the browser's targets itself.
    ///
    /// Whether the event has been dealt with, its listeners told.
    fn dialog_or_window(
        &mut self,
        message: &Value,
        method: &str,
        params: &Value,
    ) -> io::Result<bool> {
        match method {
            "Page.javascriptDialogOpening" => {
                let session = message["sessionId"].as_str();
                let front = session == self.session.as_deref()
                    && self.wanted.load(Ordering::SeqCst) == self.front;
                if front && deliver(&self.listeners, method, params) {
                    return Ok(true);
                }
                self.next += 1;
                let accept = params["type"] == "beforeunload";
                let text = command(
                    self.next,
                    "Page.handleJavaScriptDialog",
                    json!({"accept": accept}),
                    session,
                );
                self.pending.push((self.next, Pending::Other));
                self.transport.send(&text)?;
                deliver(
                    &self.listeners,
                    DIALOG_ANSWERED,
                    &json!({"type": params["type"], "message": params["message"],
                            "accepted": accept, "front": front}),
                );
                Ok(true)
            }
            "Page.windowOpen" => {
                self.popup_until = Some(Instant::now() + POPUP_WINDOW);
                Ok(false)
            }
            "Target.targetCreated" => {
                let info = &params["targetInfo"];
                let id = info["targetId"].as_str();
                let own = id == self.target.as_deref()
                    || self
                        .parked
                        .iter()
                        .any(|(_, page)| page.target.as_deref() == id)
                    // The engine's own next page, not named yet.
                    || self
                        .pending
                        .iter()
                        .any(|(_, kind)| matches!(kind, Pending::CreateTarget));
                let asked = self.popup_until.is_some_and(|until| Instant::now() < until);
                let taken = deliver(&self.listeners, method, params);
                if info["type"] != "page" || own || !asked || taken {
                    return Ok(true);
                }
                self.send(
                    "Target.closeTarget",
                    json!({"targetId": id}),
                    Pending::Other,
                    false,
                )?;
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    /// The page's renderer crashed. The browser lives; the page answers
    /// nothing until it is reloaded, so the calls waiting on it fail now.
    fn page_crashed(&mut self, shared: &Mutex<Shared>) {
        if self.crashed {
            return;
        }
        self.crashed = true;
        for (_, pending) in &mut self.pending {
            if let Pending::Call(answer) = std::mem::replace(pending, Pending::Other) {
                let _ = answer.send(Err(DevToolsError::Crashed));
            }
        }
        {
            let mut state = lock(shared);
            state.state.crashed = true;
            state.state.loading = false;
        }
        notify(shared);
    }

    /// The page answers again: reloaded after a crash, or at a new
    /// document.
    fn recovered(&mut self, shared: &Mutex<Shared>) {
        if !self.crashed {
            return;
        }
        self.crashed = false;
        lock(shared).state.crashed = false;
        notify(shared);
    }
}

/// The calls a crashed page answers: they bring it back.
const NAVIGATIONS: &[&str] = &[
    "Page.reload",
    "Page.navigate",
    "Page.navigateToHistoryEntry",
];

/// The engine's thread of browser `generation` ended with `error`: a
/// browser still there (it did not open a page, or its page detached) is
/// no use now and ends too, and the state says why. A thread of a browser
/// since retired or replaced changes nothing.
fn thread_ended(shared: &Arc<Mutex<Shared>>, generation: u64, error: &str) {
    let mut child = {
        let mut state = lock(shared);
        if state.generation != generation {
            return;
        }
        state.child.take()
    };
    // How the browser went, when it did: killed, or its exit.
    let mut error = error.to_string();
    if let Some(rest) = error.strip_prefix("the browser closed")
        && let Some(how) = child.as_mut().and_then(exited)
    {
        error = format!("the browser closed ({how}){rest}");
    }
    if let Some(child) = &mut child {
        end_browser(child);
    }
    let mut state = lock(shared);
    if state.generation != generation {
        return;
    }
    state.state.error = Some(format!("Chrome: {error}"));
    state.state.loading = false;
    state.ended = true;
    drop(state);
    notify(shared);
}

/// The engine's thread: connect, then pass messages both ways until the
/// engine goes.
fn run(
    connect: Connect,
    stderr: ChildStderr,
    commands: Receiver<Request>,
    calls: Receiver<Call>,
    shared: &Mutex<Shared>,
    cell: (u32, u32),
    wiring: Wiring,
) -> io::Result<()> {
    let transport = match connect {
        Connect::Port => Transport::websocket(stderr)?,
        #[cfg(unix)]
        Connect::Pipe(write, read) => Transport::pipe(write, read, stderr),
    };
    let mut session = Session::new(transport, cell, &wiring);
    session.send(
        "Browser.setDownloadBehavior",
        download_behavior(&wiring.downloads),
        Pending::Other,
        false,
    )?;
    session.send(
        "Target.createTarget",
        json!({"url": "about:blank"}),
        Pending::CreateTarget,
        false,
    )?;
    // A browser that answers but is slow (a loaded machine) gets a second
    // wait; one that has said nothing at all does not.
    let mut deadline = Instant::now() + wiring.start_timeout;
    let mut renewed = false;
    let mut answered = false;
    loop {
        loop {
            match commands.try_recv() {
                Ok(command) => session.route(command, shared)?,
                Err(mpsc::TryRecvError::Empty) => break,
                // The engine went: close the browser.
                Err(mpsc::TryRecvError::Disconnected) => {
                    let _ = session.send("Browser.close", json!({}), Pending::Other, false);
                    return Ok(());
                }
            }
        }
        while let Ok(call) = calls.try_recv() {
            session.call(call)?;
        }
        if let Some(text) = session.transport.read()? {
            answered = true;
            session.message(&text, shared)?;
        }
        session.retry_screencast(Instant::now())?;
        if session.session.is_none() && Instant::now() > deadline {
            if answered && !renewed {
                renewed = true;
                deadline = Instant::now() + wiring.start_timeout;
                continue;
            }
            return Err(io::Error::new(
                ErrorKind::TimedOut,
                "the browser did not open a page in time",
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Held by the tests that start a Chrome that is not there: each makes
    /// and removes a profile, which would move another's count of them.
    static STARTS: Mutex<()> = Mutex::new(());

    thread_local! {
        /// The profiles this test thread made: a count of the temporary
        /// directory would also see those of tests that start a real Chrome
        /// alongside.
        pub(super) static MADE: std::cell::RefCell<Vec<PathBuf>> =
            const { std::cell::RefCell::new(Vec::new()) };
    }

    #[test]
    fn a_chrome_that_cannot_start_leaves_no_profile_behind() {
        let _starts = STARTS.lock().unwrap_or_else(|e| e.into_inner());
        MADE.with(|made| made.borrow_mut().clear());
        let mut engine = ChromeEngine::new().binary("/nonexistent/rich-embed-chrome");
        for _ in 0..3 {
            assert!(engine.start().is_err());
        }
        assert!(engine.profile.is_none());
        let made = MADE.with(|made| made.borrow().clone());
        // Each start made a profile, and took it away again.
        assert_eq!(made.len(), 3, "{made:?}");
        let left: Vec<_> = made.iter().filter(|dir| dir.exists()).collect();
        assert!(left.is_empty(), "left behind: {left:?}");
    }

    #[test]
    fn only_listed_switches_pass_and_some_never_do() {
        let engine = ChromeEngine::new().args([
            "--lang=fr",
            "-Proxy-Server=socks5://127.0.0.1:1080",
            "--disable-web-security",
            "--allow-file-access-from-files",
            "--load-extension=/tmp/x",
            "--remote-allow-origins=*",
            "--disable-features=NetworkServiceSandbox",
            "https://example.com",
        ]);
        assert_eq!(
            engine.args,
            ["--lang=fr", "-Proxy-Server=socks5://127.0.0.1:1080"]
        );
        // Noctiluca's tunnel switches are all on the list.
        let tunnel = [
            "--proxy-server=socks5://127.0.0.1:9",
            "--proxy-bypass-list=<-loopback>",
            "--host-resolver-rules=MAP * ~NOTFOUND , EXCLUDE 127.0.0.1",
            "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
            "--disable-quic",
        ];
        assert_eq!(ChromeEngine::new().args(tunnel).args, tunnel);
        // Unchecked: the app's to answer for, but never the sandbox, a
        // DevTools switch or other origins on DevTools.
        let unchecked = ChromeEngine::new().unchecked_args([
            "--disable-web-security",
            "--no-sandbox",
            "--disable-features=Foo,NetworkServiceSandbox",
            "--enable-features=RendererSandbox",
            "--DISABLE-FEATURES=Foo",
            "--remote-allow-origins=*",
            "--Remote-Debugging-Port=9222",
        ]);
        assert_eq!(
            unchecked.args,
            ["--disable-web-security", "--DISABLE-FEATURES=Foo"]
        );
    }

    #[test]
    fn the_browser_is_found_by_its_variable_first() {
        let file = std::env::temp_dir().join(format!("rich-embed-find-{}", std::process::id()));
        std::fs::write(&file, b"").unwrap();
        assert_eq!(
            ChromeEngine::find_with(Some(file.clone().into())),
            Some(file.clone())
        );
        // A variable that names no file is passed over.
        let missing = file.with_extension("missing");
        assert_ne!(
            ChromeEngine::find_with(Some(missing.clone().into())),
            Some(missing)
        );
        let _ = std::fs::remove_file(file);
    }

    #[test]
    fn cell_pixels_are_clamped() {
        assert_eq!(ChromeEngine::new().cell_pixels(0, 9999).cell, (1, 512));
        // The largest page fits its sizes.
        assert_eq!(
            viewport(u16::MAX, u16::MAX, (512, 512)),
            (65_535 * 512, 65_535 * 512)
        );
    }

    #[test]
    fn a_devtools_message_over_the_cap_ends_the_connection() {
        let mut read = io::Cursor::new(b"{\"a\":1}\0{\"b\":2}\0".to_vec());
        assert_eq!(read_message(&mut read, 64).unwrap().unwrap(), b"{\"a\":1}");
        assert_eq!(read_message(&mut read, 64).unwrap().unwrap(), b"{\"b\":2}");
        assert_eq!(read_message(&mut read, 64).unwrap(), None);
        // Over the cap, in one piece or split across reads: an error, and
        // no more than the cap is held.
        let big = [vec![b'x'; 100], vec![0]].concat();
        let error = read_message(&mut io::Cursor::new(big.clone()), 64).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidData);
        let mut slow = BufReader::with_capacity(8, io::Cursor::new(big));
        assert!(read_message(&mut slow, 64).is_err());
        // An endless message without a NUL stops at the cap.
        let mut endless = BufReader::new(io::repeat(b'x'));
        assert!(read_message(&mut endless, 1 << 16).is_err());
    }

    #[test]
    fn reserved_methods_are_refused() {
        let devtools = DevTools {
            calls: Arc::default(),
            listeners: Arc::default(),
            front: Arc::default(),
        };
        for method in RESERVED {
            assert_eq!(
                devtools.call(method, json!({}), Duration::from_millis(1)),
                Err(DevToolsError::Reserved {
                    method: method.to_string()
                })
            );
        }
        // Any other goes on: here to a browser that has gone.
        assert_eq!(
            devtools.call("Runtime.evaluate", json!({}), Duration::from_millis(1)),
            Err(DevToolsError::Gone)
        );
        let error: io::Error = DevToolsError::Reserved {
            method: "Page.stopScreencast".into(),
        }
        .into();
        assert_eq!(error.kind(), ErrorKind::PermissionDenied);
        assert!(error.get_ref().unwrap().is::<DevToolsError>());
        let protocol = DevToolsError::protocol(&json!({"code": -32000, "message": "no node"}));
        assert_eq!(protocol.to_string(), "DevTools error -32000: no node");
    }

    #[test]
    fn a_slow_listener_loses_events_counted_not_memory() {
        let devtools = DevTools {
            calls: Arc::default(),
            listeners: Arc::default(),
            front: Arc::default(),
        };
        let events = devtools.listen(&["Page.loadEventFired"]);
        for _ in 0..LISTEN_CAPACITY + 10 {
            deliver(&devtools.listeners, "Page.loadEventFired", &json!({}));
        }
        assert_eq!(devtools.dropped_events(), 10);
        assert_eq!(events.try_iter().count(), LISTEN_CAPACITY);
        // Read, it takes events again.
        deliver(&devtools.listeners, "Page.loadEventFired", &json!({}));
        assert_eq!(events.try_iter().count(), 1);
        drop(events);
        deliver(&devtools.listeners, "Page.loadEventFired", &json!({}));
        assert!(devtools.listeners.listeners.lock().unwrap().is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn an_existing_directory_others_can_enter_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let _starts = STARTS.lock().unwrap_or_else(|e| e.into_inner());
        MADE.with(|made| made.borrow_mut().clear());
        let dir = std::env::temp_dir().join(format!("rich-embed-private-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        // Missing: made, this user's only.
        private_dir(&dir).unwrap();
        let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
        // Others can enter it: refused, as a profile and as a quarantine.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        let error = private_dir(&dir).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::PermissionDenied);
        for engine in [
            ChromeEngine::new().profile(&dir),
            ChromeEngine::new().downloads(Downloads::Quarantine(dir.clone())),
        ] {
            let mut engine = engine.binary("/nonexistent/rich-embed-chrome");
            assert_eq!(
                engine.start().unwrap_err().kind(),
                ErrorKind::PermissionDenied
            );
            assert!(engine.state().error.unwrap().contains("other users"));
        }
        // No temporary profile was made for either.
        assert!(MADE.with(|made| made.borrow().is_empty()));
        // Readable but not enterable by others: still private enough.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o744)).unwrap();
        private_dir(&dir).unwrap();
        // A file is not a directory.
        let file = dir.join("file");
        std::fs::write(&file, b"").unwrap();
        assert_eq!(
            private_dir(&file).unwrap_err().kind(),
            ErrorKind::PermissionDenied
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn commands_are_devtools_json() {
        let text = command(7, "Page.navigate", json!({"url": "https://a"}), Some("S1"));
        let value: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            value,
            json!({"id": 7, "method": "Page.navigate", "params": {"url": "https://a"},
                   "sessionId": "S1"})
        );
        let browser: Value =
            serde_json::from_str(&command(1, "Browser.close", json!({}), None)).unwrap();
        assert!(browser.get("sessionId").is_none());
    }

    #[test]
    fn keys_become_key_events() {
        let events = key_events(Key::char('a'));
        assert_eq!(
            events[0],
            json!({"type": "keyDown", "key": "a", "windowsVirtualKeyCode": 65, "modifiers": 0,
                   "text": "a", "unmodifiedText": "a"})
        );
        assert_eq!(events[1]["type"], "keyUp");
        let enter = key_events(Key::parse("enter").unwrap());
        assert_eq!(enter[0]["text"], "\r");
        let up = key_events(Key::parse("ctrl+up").unwrap());
        assert_eq!(
            up[0],
            json!({"type": "rawKeyDown", "key": "ArrowUp", "windowsVirtualKeyCode": 38,
                   "modifiers": 2})
        );
        // Ctrl with a letter types nothing; Shift+Tab is Tab with Shift.
        assert!(key_events(Key::ctrl('l'))[0].get("text").is_none());
        assert_eq!(
            key_events(Key::parse("shift+tab").unwrap())[0]["modifiers"],
            8
        );
        assert_eq!(
            key_events(Key::parse("f5").unwrap())[0]["windowsVirtualKeyCode"],
            116
        );
    }

    #[test]
    fn the_mouse_lands_in_the_middle_of_its_cell() {
        let press = mouse_event(Mouse::new(MouseKind::Down(Button::Left), 2, 1), (10, 20));
        assert_eq!(
            press,
            json!({"type": "mousePressed", "x": 25.0, "y": 30.0, "button": "left",
                   "clickCount": 1, "modifiers": 0})
        );
        let wheel = mouse_event(Mouse::new(MouseKind::ScrollDown, 0, 0), (10, 20));
        assert_eq!(wheel["type"], "mouseWheel");
        assert_eq!(wheel["deltaY"], 60.0);
        let moved = mouse_event(Mouse::new(MouseKind::Moved, 0, 0), (10, 20));
        assert_eq!(moved["button"], "none");
    }

    #[test]
    fn the_browser_is_launched_sandboxed_in_its_own_profile() {
        let extra = vec!["--no-sandbox".to_string(), "--lang=en".to_string()];
        let args = launch_args(
            Path::new("/tmp/profile"),
            &extra,
            80,
            24,
            (10, 20),
            Wire::DEFAULT,
            false,
        );
        assert!(args.contains(&"--headless=new".to_string()));
        assert!(args.contains(&"--user-data-dir=/tmp/profile".to_string()));
        assert!(args.contains(&"--window-size=800,480".to_string()));
        assert!(args.contains(&"--lang=en".to_string()));
        assert!(!args.iter().any(|arg| arg.contains("no-sandbox")));
        assert_eq!(args.last().unwrap(), "about:blank");
        let engine = ChromeEngine::new().args(["--no-sandbox"]);
        assert!(engine.args.is_empty());
    }

    #[test]
    fn devtools_runs_over_a_pipe_on_unix_and_a_port_elsewhere() {
        let args = launch_args(Path::new("/p"), &[], 80, 24, (10, 20), Wire::DEFAULT, false);
        let pipe = args.iter().any(|arg| arg == "--remote-debugging-pipe");
        let port = args.iter().any(|arg| arg == "--remote-debugging-port=0");
        assert_eq!((pipe, port), (cfg!(unix), !cfg!(unix)), "{args:?}");
        assert_eq!(ChromeEngine::new().wire, Wire::DEFAULT);
    }

    #[test]
    fn a_devtools_switch_of_the_callers_is_dropped() {
        let extra: Vec<String> = [
            "--remote-debugging-port=9222",
            "-Remote-Debugging-Address=0.0.0.0",
            "--remote-debugging-pipe",
            "--lang=en",
            "https://remote-debugging-port.example",
        ]
        .map(String::from)
        .to_vec();
        let args = launch_args(
            Path::new("/p"),
            &extra,
            80,
            24,
            (10, 20),
            Wire::DEFAULT,
            false,
        );
        let devtools: Vec<_> = args
            .iter()
            .filter(|arg| arg.to_ascii_lowercase().starts_with("--remote-debugging"))
            .collect();
        assert_eq!(devtools, [Wire::DEFAULT.switch()]);
        let engine = ChromeEngine::new().args(extra);
        // Of the rest, only a switch on the list passes: not an address.
        assert_eq!(engine.args, ["--lang=en"]);
    }

    /// A page's first frame over `wire`, from the browser `RICH_EMBED_CHROME`
    /// names (skipped without one). Both ways are tried on Linux and macOS,
    /// so the port Windows uses is still exercised where a browser is.
    fn a_frame_arrives_over(wire: Wire) {
        let Some(binary) = std::env::var_os("RICH_EMBED_CHROME") else {
            eprintln!("skipped: set RICH_EMBED_CHROME to a Chrome or Chromium binary to run");
            return;
        };
        let mut engine = ChromeEngine::new()
            .binary(binary)
            .allow_debugging_port(true);
        engine.wire = wire;
        engine.resize(8, 4).unwrap();
        engine
            .open("data:text/html,<body style='background:%2300ff00'>")
            .unwrap();
        // A green frame at the pane's size: 8 x 4 cells of 10 x 20 pixels.
        let green = |frame: &Option<WebFrame>| match frame {
            Some(WebFrame::Pixels(p)) => {
                let (width, height) = (p.width() as usize, p.height() as usize);
                let at = (width * height / 2 + width / 2) * 3;
                (width, height) == (80, 80)
                    && p.rgb()
                        .get(at..at + 3)
                        .is_some_and(|c| c[0] < 60 && c[1] > 200 && c[2] < 60)
            }
            _ => false,
        };
        let start = Instant::now();
        let mut frame = None;
        while !green(&frame) && start.elapsed() < Duration::from_secs(60) {
            frame = engine.poll().or(frame);
            thread::sleep(Duration::from_millis(20));
        }
        let shown = frame.as_ref().map(|frame| match frame {
            WebFrame::Pixels(p) => format!("{}x{} {:?}", p.width(), p.height(), p.rgb().get(..3)),
            _ => "no pixels".into(),
        });
        assert!(
            green(&frame),
            "no green frame over {wire:?}: the last was {shown:?}, {:?}",
            engine.state()
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_frame_arrives_over_the_pipe() {
        a_frame_arrives_over(Wire::Pipe);
    }

    #[test]
    fn a_frame_arrives_over_the_port() {
        a_frame_arrives_over(Wire::Port);
    }

    #[test]
    fn a_debugging_port_needs_the_apps_consent() {
        let mut engine = ChromeEngine::new().binary("/nonexistent/rich-embed-chrome");
        engine.wire = Wire::Port;
        let error = engine.resize(8, 4).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::PermissionDenied);
        assert!(
            engine
                .state()
                .error
                .unwrap()
                .contains("allow_debugging_port")
        );
        assert!(engine.profile.is_none());
        // With it, the engine goes on to look for the browser.
        let mut engine = engine.allow_debugging_port(true);
        engine.wire = Wire::Port;
        assert_eq!(engine.resize(8, 4).unwrap_err().kind(), ErrorKind::NotFound);
    }

    /// On demand, frames of a page that keeps painting wait to be taken,
    /// and keep coming as they are (each take acknowledges one), with the
    /// scroll position they were painted at.
    #[test]
    fn on_demand_frames_come_as_they_are_taken() {
        let Some(binary) = std::env::var_os("RICH_EMBED_CHROME") else {
            eprintln!("skipped: set RICH_EMBED_CHROME to a Chrome or Chromium binary to run");
            return;
        };
        let mut engine = ChromeEngine::new()
            .binary(binary)
            .screencast_on_demand(true);
        engine.resize(8, 4).unwrap();
        // A page that changes colour every frame, scrolled 40 pixels down.
        engine
            .open(
                "data:text/html,<body style='height:2000px;margin:0'><script>                 scrollTo(0,40);let n=0;(function f(){document.body.style.background=                 'rgb('+(n++%25256)+',0,0)';requestAnimationFrame(f)})()</script>",
            )
            .unwrap();
        let start = Instant::now();
        let mut taken = Vec::new();
        while taken.len() < 4 && start.elapsed() < Duration::from_secs(60) {
            if let Some(frame) = engine.take_screencast() {
                taken.push(frame);
            }
            thread::sleep(Duration::from_millis(30));
        }
        assert_eq!(taken.len(), 4, "{:?}", engine.state().error);
        let last = taken.last().unwrap();
        assert_eq!((last.pixels.width(), last.pixels.height()), (80, 80));
        assert_eq!(last.meta.scroll_y, 40.0);
    }

    /// After the browser is restarted, a change of the screencast's area
    /// restarts the new browser's screencast, and its frames come through.
    #[test]
    fn area_frames_come_after_the_browser_is_restarted() {
        let Some(binary) = std::env::var_os("RICH_EMBED_CHROME") else {
            eprintln!("skipped: set RICH_EMBED_CHROME to a Chrome or Chromium binary to run");
            return;
        };
        let mut engine = ChromeEngine::new()
            .binary(binary)
            .screencast_on_demand(true);
        engine.resize(20, 10).unwrap();
        let page = "data:text/html,<body style='margin:0'><script>let n=0;(function f(){\
                    document.body.style.background='rgb('+(n++%25256)+',0,0)';\
                    requestAnimationFrame(f)})()</script>";
        let area = |x| ScreencastArea {
            x,
            y: 0,
            width: 40,
            height: 40,
        };
        let frame = |engine: &mut ChromeEngine, area: ScreencastArea| {
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(30) {
                if let Some(frame) = engine.take_screencast()
                    && frame.pixels.width().abs_diff(area.width) <= 2
                {
                    return Some(frame);
                }
                thread::sleep(Duration::from_millis(20));
            }
            None
        };
        engine.open(page).unwrap();
        for x in [0, 10, 20] {
            engine.set_screencast_area(Some(area(x))).unwrap();
            assert!(frame(&mut engine, area(x)).is_some(), "no frame at {x}");
        }
        engine.restart().unwrap();
        engine.open(page).unwrap();
        engine.set_screencast_area(Some(area(30))).unwrap();
        assert!(
            frame(&mut engine, area(30)).is_some(),
            "no area frame after the restart: {:?}",
            engine.state().error
        );
    }

    /// A session over a scripted transport, its first page (id 0)
    /// attached as `S0`, with the engine's shared state and the page the
    /// engine's own thread has in front.
    fn scripted() -> (Session, Arc<Mutex<Shared>>, Front) {
        let engine = ChromeEngine::new();
        let wanted: Front = Arc::default();
        let wiring = Wiring {
            wanted: Arc::clone(&wanted),
            ..engine.wiring()
        };
        let mut session = Session::new(Transport::Script(Vec::new()), (8, 18), &wiring);
        session
            .send(
                "Target.createTarget",
                json!({}),
                Pending::CreateTarget,
                false,
            )
            .unwrap();
        let shared = Arc::clone(&engine.shared);
        attach(&mut session, &shared, 0);
        (session, shared, wanted)
    }

    /// Answer the scripted session's waiting `Target.createTarget` and the
    /// attach that follows it: the page in front is attached as `S<n>`.
    fn attach(session: &mut Session, shared: &Mutex<Shared>, n: u64) {
        let answer = |session: &mut Session, kind: fn(&Pending) -> bool, result: Value| {
            let id = session
                .pending
                .iter()
                .find(|(_, p)| kind(p))
                .map(|(id, _)| *id)
                .expect("the request is waiting");
            session
                .message(&json!({"id": id, "result": result}).to_string(), shared)
                .unwrap();
        };
        answer(
            session,
            |p| matches!(p, Pending::CreateTarget),
            json!({"targetId": format!("T{n}")}),
        );
        answer(
            session,
            |p| matches!(p, Pending::Attach),
            json!({"sessionId": format!("S{n}")}),
        );
    }

    /// What the scripted session sent last: its method and its session.
    fn last_sent(session: &Session) -> (String, String) {
        let Transport::Script(sent) = &session.transport else {
            panic!("a scripted session");
        };
        let message: Value = serde_json::from_str(sent.last().expect("something sent")).unwrap();
        let text = |key: &str| message[key].as_str().unwrap_or_default().to_string();
        (text("method"), text("sessionId"))
    }

    /// An app's call made for `page`, and where its answer comes.
    fn call_for(page: u64, method: &str) -> (Call, Receiver<Answer>) {
        let (answer, wait) = mpsc::channel();
        let call = Call {
            method: method.to_string(),
            params: json!({}),
            page,
            answer,
        };
        (call, wait)
    }

    #[test]
    fn a_call_goes_to_the_page_it_was_made_for_whichever_is_in_front_here() {
        // The engine's thread changes the page in front and makes a call
        // for it; this thread can see the call before the change. The
        // call still goes to the page it was made for.
        let (mut session, shared, _wanted) = scripted();
        session
            .route(Request::NewPage(1, "about:blank".into()), &shared)
            .unwrap();
        attach(&mut session, &shared, 1);
        assert_eq!(session.front, 1);
        // Made for page 0 (the engine has asked for it in front again;
        // the request is not here yet): page 0's session, not the front's.
        let (call, _wait) = call_for(0, "DOMSnapshot.captureSnapshot");
        session.call(call).unwrap();
        assert_eq!(
            last_sent(&session),
            ("DOMSnapshot.captureSnapshot".into(), "S0".into())
        );
        // Made for the page in front: its own.
        let (call, _wait) = call_for(1, "Accessibility.getFullAXTree");
        session.call(call).unwrap();
        assert_eq!(
            last_sent(&session),
            ("Accessibility.getFullAXTree".into(), "S1".into())
        );
        // Made for a page whose request is still on its way here: held,
        // then sent to that page once it is attached.
        let (call, wait) = call_for(2, "Runtime.evaluate");
        session.call(call).unwrap();
        assert_ne!(last_sent(&session).0, "Runtime.evaluate");
        session
            .route(Request::NewPage(2, "about:blank".into()), &shared)
            .unwrap();
        assert_ne!(last_sent(&session).0, "Runtime.evaluate");
        attach(&mut session, &shared, 2);
        assert_eq!(
            last_sent(&session),
            ("Runtime.evaluate".into(), "S2".into())
        );
        assert!(wait.try_recv().is_err(), "not answered yet");
        // Made for a page closed since: refused, sent nowhere.
        session.route(Request::ClosePage(0), &shared).unwrap();
        let (call, wait) = call_for(0, "DOM.focus");
        session.call(call).unwrap();
        assert_eq!(wait.try_recv().unwrap(), Err(DevToolsError::PageClosed));
        assert_ne!(last_sent(&session).0, "DOM.focus");
    }

    #[test]
    fn a_refused_screencast_is_started_again() {
        // Chrome takes the stop and refuses the start that follows when a
        // navigation swaps the renderer between the two: without another
        // start no frame ever comes, and the view stays as it was.
        let (mut session, shared, _wanted) = scripted();
        let starts = |session: &Session| {
            let Transport::Script(sent) = &session.transport else {
                panic!("a scripted session");
            };
            let is_start = |text: &&String| text.contains("Page.startScreencast");
            sent.iter().filter(is_start).count()
        };
        let refuse = |session: &mut Session, id: u64| {
            let error = json!({"code": -32000, "message": "Not attached to an active page"});
            session
                .message(&json!({"id": id, "error": error}).to_string(), &shared)
                .unwrap();
        };
        let later = |ms: u64| Instant::now() + Duration::from_millis(ms);
        let first = session.start;
        session.apply(Request::ScreencastScale(0.5)).unwrap();
        let sent = starts(&session);
        // An earlier start's refusal does not matter: another was sent.
        refuse(&mut session, first);
        session.retry_screencast(later(10_000)).unwrap();
        assert_eq!(starts(&session), sent);
        // The last one's is retried, but not at once.
        let last = session.start;
        refuse(&mut session, last);
        session.retry_screencast(Instant::now()).unwrap();
        assert_eq!(starts(&session), sent);
        session.retry_screencast(later(60)).unwrap();
        assert_eq!(starts(&session), sent + 1);
        // Once: it waits for the answer.
        session.retry_screencast(later(10_000)).unwrap();
        assert_eq!(starts(&session), sent + 1);
        // Refused again it waits longer; a crashed page's waits for it.
        let last = session.start;
        refuse(&mut session, last);
        session.retry_screencast(later(60)).unwrap();
        assert_eq!(starts(&session), sent + 1);
        session.crashed = true;
        session.retry_screencast(later(10_000)).unwrap();
        assert_eq!(starts(&session), sent + 1);
        session.crashed = false;
        session.retry_screencast(later(110)).unwrap();
        assert_eq!(starts(&session), sent + 2);
        // Taken, nothing more is sent for now.
        let last = session.start;
        session
            .message(&json!({"id": last, "result": {}}).to_string(), &shared)
            .unwrap();
        session.retry_screencast(later(500)).unwrap();
        assert_eq!(starts(&session), sent + 2);
        // A page left behind is not retried for.
        session.apply(Request::ScreencastScale(1.0)).unwrap();
        let last = session.start;
        refuse(&mut session, last);
        session.park(&shared).unwrap();
        assert!(session.retry.is_none());
        // Nor is a screencast the app has turned off.
        let (mut session, shared, _wanted) = scripted();
        let last = session.start;
        session.apply(Request::Screencast(false)).unwrap();
        let error = json!({"id": last, "error": {"code": -32000, "message": "no"}});
        session.message(&error.to_string(), &shared).unwrap();
        assert!(session.retry.is_none());
    }

    #[test]
    fn a_screencast_that_sends_no_frame_is_started_again() {
        let (mut session, shared, _wanted) = scripted();
        let starts = |session: &Session| {
            let Transport::Script(sent) = &session.transport else {
                panic!("a scripted session");
            };
            let is_start = |text: &&String| text.contains("Page.startScreencast");
            sent.iter().filter(is_start).count()
        };
        let took = |session: &mut Session| {
            let answer = json!({"id": session.start, "result": {}}).to_string();
            session.message(&answer, &shared).unwrap();
        };
        let page = session.session.clone();
        let event = |session: &mut Session, method: &str, params: Value| {
            let text = json!({"method": method, "params": params, "sessionId": page});
            session.message(&text.to_string(), &shared).unwrap();
        };
        let frame = |session: &mut Session, width: u32| {
            let (w, h) = session.frame_limit();
            let data = encode(&jpeg(w, h, [0, 255, 0]));
            let (_, height) = viewport(session.size.0, session.size.1, session.cell);
            let meta = json!({"deviceWidth": width, "deviceHeight": height});
            let params = json!({"data": data, "metadata": meta, "sessionId": 1});
            event(session, "Page.screencastFrame", params);
        };
        let later = |ms: u64| Instant::now() + Duration::from_millis(ms);
        let (width, _) = viewport(session.size.0, session.size.1, session.cell);
        lock(&shared).expected_viewport =
            Some(viewport(session.size.0, session.size.1, session.cell));

        // Taken, and silent: another start after a second, not before.
        session.screencast().unwrap();
        took(&mut session);
        let sent = starts(&session);
        session.retry_screencast(later(900)).unwrap();
        assert_eq!(starts(&session), sent);
        // A frame that is dropped, of another viewport, is no frame.
        frame(&mut session, width + 1);
        session.retry_screencast(later(1_100)).unwrap();
        assert_eq!(starts(&session), sent + 1);
        // Then after two seconds, and so on, but not for ever.
        took(&mut session);
        session.retry_screencast(later(1_900)).unwrap();
        assert_eq!(starts(&session), sent + 1);
        for _ in 0..9 {
            session.retry_screencast(later(60_000)).unwrap();
            took(&mut session);
        }
        assert_eq!(starts(&session), sent + SILENT_STARTS as usize);

        // A navigation throws away what came before it: a frame is due.
        let navigated = json!({"frame": {"id": "main", "url": "https://a.example/"}});
        event(&mut session, "Page.frameNavigated", navigated);
        let sent = starts(&session);
        session.retry_screencast(later(1_100)).unwrap();
        assert_eq!(starts(&session), sent + 1);
        // It comes: a page that does not change is left alone.
        took(&mut session);
        frame(&mut session, width);
        assert!(lock(&shared).frame.is_some());
        session.retry_screencast(later(60_000)).unwrap();
        assert_eq!(starts(&session), sent + 1);
        // Nothing is due from a page left, or with the screencast off.
        session.screencast().unwrap();
        took(&mut session);
        session.apply(Request::Screencast(false)).unwrap();
        assert!(session.retry.is_none());
        took(&mut session);
        assert!(session.retry.is_none());
    }

    #[test]
    fn a_viewport_answer_of_the_page_left_is_not_the_new_fronts() {
        // The engine has asked for another page in front and cleared the
        // applied viewport; the page left then answers a viewport change
        // it was sent before. That answer must not make the viewport
        // read as applied: a reading begun on it would be taken for the
        // page that is coming.
        let (mut session, shared, wanted) = scripted();
        let viewport = |session: &Session| {
            session
                .pending
                .iter()
                .find(|(_, p)| matches!(p, Pending::Viewport(_)))
                .map(|(id, _)| *id)
                .expect("a viewport change is waiting")
        };
        let revision = lock(&shared).viewport_revision;
        let id = viewport(&session);
        // The engine's thread: another page is wanted in front.
        wanted.store(1, Ordering::SeqCst);
        lock(&shared).applied_viewport = None;
        session
            .message(&json!({"id": id, "result": {}}).to_string(), &shared)
            .unwrap();
        assert_eq!(lock(&shared).applied_viewport, None);
        // The change taken here, the new front's own answer applies it.
        session
            .route(Request::NewPage(1, "about:blank".into()), &shared)
            .unwrap();
        attach(&mut session, &shared, 1);
        let id = viewport(&session);
        session
            .message(&json!({"id": id, "result": {}}).to_string(), &shared)
            .unwrap();
        assert_eq!(lock(&shared).applied_viewport, Some(revision));
    }

    #[test]
    fn what_the_page_left_says_before_it_is_parked_is_not_the_new_fronts() {
        // The engine has asked for another page in front, and put away
        // the frame and the state it had. Until this thread takes the
        // change, the page left still sends a frame and a navigation:
        // neither is kept, and no listener hears them. The same two, with
        // no change of page asked for, are kept and heard.
        for leaving in [true, false] {
            let (mut session, shared, wanted) = scripted();
            session.on_demand = true;
            let heard = {
                let (send, heard) = mpsc::sync_channel(8);
                session
                    .listeners
                    .listeners
                    .lock()
                    .unwrap()
                    .push((vec!["Page.frameNavigated".into()], send));
                heard
            };
            if leaving {
                wanted.store(1, Ordering::SeqCst);
            }
            let meta = json!({"deviceWidth": 640, "deviceHeight": 432, "pageScaleFactor": 1,
                              "offsetTop": 0, "scrollOffsetX": 0, "scrollOffsetY": 0});
            {
                let mut state = lock(&shared);
                state.raw = None;
                state.expected_viewport = None;
                state.state.url = String::new();
            }
            session
                .message(
                    &json!({"sessionId": "S0", "method": "Page.frameNavigated",
                            "params": {"frame": {"id": "main", "url": "https://left.test/"}}})
                    .to_string(),
                    &shared,
                )
                .unwrap();
            session
                .message(
                    &json!({"sessionId": "S0", "method": "Page.screencastFrame",
                            "params": {"data": encode(&jpeg(1, 1, [255, 0, 0])),
                                       "sessionId": 7, "metadata": meta}})
                    .to_string(),
                    &shared,
                )
                .unwrap();
            let state = lock(&shared);
            assert_eq!(state.raw.is_none(), leaving, "the frame");
            assert_eq!(heard.try_recv().is_err(), leaving, "the listener");
            // The frame is acknowledged either way: Chrome sends no more
            // until it is.
            let Transport::Script(sent) = &session.transport else {
                unreachable!()
            };
            assert!(
                sent.iter().any(|m| m.contains("Page.screencastFrameAck")),
                "{sent:#?}"
            );
        }
    }

    #[cfg(unix)]
    fn pending_session() -> (ChromeEngine, Session, io::PipeReader, Receiver<Request>) {
        let (read, write) = io::pipe().unwrap();
        let mut engine = ChromeEngine::new().screencast_on_demand(true);
        let (send, requests) = mpsc::channel();
        engine.commands = Some(send);
        let mut session = Session {
            transport: Transport::Pipe {
                write,
                read: mpsc::channel().1,
                stderr: mpsc::channel().1,
            },
            next: 0,
            pending: Vec::new(),
            session: Some("ours".into()),
            target: Some("main".into()),
            history: Vec::new(),
            urls: Vec::new(),
            current: 0,
            older: Vec::new(),
            newer: Vec::new(),
            crossing: None,
            reset: 0,
            crashed: false,
            size: (80, 24),
            viewport_revision: 0,
            cell: (10, 20),
            waiting: Vec::new(),
            calls: Vec::new(),
            listeners: engine.listeners.clone(),
            screencast: true,
            on_demand: true,
            scale: 1.0,
            lossless: false,
            device_scale: 1.0,
            area: None,
            restarts: 0,
            restarting: None,
            start: 0,
            retry: None,
            retry_wait: RETRY,
            silent_starts: 0,
            silent: false,
            popup_until: None,
            parked: Vec::new(),
            front: 0,
            wanted: Arc::clone(&engine.wanted),
            newest: 0,
        };
        session.screencast().unwrap();
        session
            .message(&json!({"id":1, "result":{}}).to_string(), &engine.shared)
            .unwrap();
        (engine, session, read, requests)
    }

    #[cfg(unix)]
    fn send_test_frame(session: &mut Session, shared: &Mutex<Shared>, id: i64, rgb: [u8; 3]) {
        send_test_frame_with_meta(session, shared, id, rgb, json!({}));
    }

    #[cfg(unix)]
    fn send_test_frame_with_meta(
        session: &mut Session,
        shared: &Mutex<Shared>,
        id: i64,
        rgb: [u8; 3],
        meta: Value,
    ) {
        send_test_frame_sized(session, shared, id, rgb, meta, (1, 1));
    }

    /// A frame whose image is `width` x `height` pixels, as Chrome sends an
    /// area's (its image the area's size at a scale of one).
    #[cfg(unix)]
    fn send_test_frame_sized(
        session: &mut Session,
        shared: &Mutex<Shared>,
        id: i64,
        rgb: [u8; 3],
        meta: Value,
        (width, height): (u32, u32),
    ) {
        let png = jpeg(width, height, rgb);
        session
            .message(
                &json!({
                    "sessionId": "ours", "method": "Page.screencastFrame",
                    "params": {"data": encode(&png), "sessionId": id, "metadata": meta}
                })
                .to_string(),
                shared,
            )
            .unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn main_navigation_discards_pending_frames_and_acknowledges_once() {
        use std::io::Read;
        for count in [1, 2] {
            let (mut engine, mut session, mut output, requests) = pending_session();
            for id in 1..=count {
                send_test_frame(&mut session, &engine.shared, id, [255, 0, 0]);
            }
            // Also discard the decoded fallback, not only the raw slot.
            lock(&engine.shared).frame = Some(RgbFrame::new(1, 1, vec![255, 0, 0]).unwrap());
            session
                .message(
                    &json!({"sessionId":"ours", "method":"Page.frameNavigated",
                "params":{"frame":{"id":"main", "url":"https://b.test"}}})
                    .to_string(),
                    &engine.shared,
                )
                .unwrap();
            assert!(
                engine.take_screencast().is_none(),
                "pre-navigation A must not escape into B"
            );
            assert!(
                requests.try_recv().is_err(),
                "discard ACK belongs to the session boundary"
            );
            send_test_frame(&mut session, &engine.shared, 3, [0, 0, 255]);
            assert!(near(
                engine.take_screencast().unwrap().pixels.rgb(),
                [0, 0, 255]
            ));
            drop(session);
            let mut wire = String::new();
            output.read_to_string(&mut wire).unwrap();
            let acks: Vec<_> = wire
                .split('\0')
                .filter_map(|m| serde_json::from_str::<Value>(m).ok())
                .filter(|m| m["method"] == "Page.screencastFrameAck")
                .map(|m| m["params"]["sessionId"].as_i64().unwrap())
                .collect();
            assert_eq!(
                acks,
                if count == 1 {
                    vec![1, 3]
                } else {
                    vec![1, 2, 3]
                }
            );
        }
    }

    #[test]
    fn an_area_is_whole_pixels_and_the_visible_area_override() {
        let area = ScreencastArea::around(16.4, 1072.0, 501.2, 281.5).unwrap();
        assert_eq!(
            area,
            ScreencastArea {
                x: 16,
                y: 1072,
                width: 502,
                height: 282
            }
        );
        // The page's own size stays; the visible area is the box.
        let params = device_metrics(960, 648, Some(area), 1.0);
        assert_eq!(
            (params["width"].as_u64(), params["height"].as_u64()),
            (Some(960), Some(648))
        );
        assert_eq!(
            params["viewport"],
            json!({"x": 16, "y": 1072, "width": 502, "height": 282, "scale": 1})
        );
        assert!(
            device_metrics(960, 648, None, 1.0)
                .get("viewport")
                .is_none()
        );
        // Device pixels per CSS pixel: one unless asked, then as asked.
        assert_eq!(device_metrics(960, 648, None, 1.0)["deviceScaleFactor"], 1);
        assert_eq!(
            device_metrics(960, 648, None, 1.25)["deviceScaleFactor"],
            1.25
        );
        assert_eq!(ScreencastArea::around(0.0, 0.0, 0.0, 10.0), None);
        assert_eq!(ScreencastArea::around(-50.0, 0.0, 40.0, 10.0), None);
        assert_eq!(ScreencastArea::around(f64::NAN, 0.0, 40.0, 10.0), None);
        // Chrome says the page's scroll position (1000 here) and the area's
        // size: the frame is placed at the area's top left, so the box is
        // the whole frame.
        let chrome = FrameMeta::of(&json!({"scrollOffsetY": 1000, "pageScaleFactor": 1,
            "deviceWidth": 502, "deviceHeight": 282}));
        let frame = ScreencastFrame {
            pixels: RgbFrame::new(251, 141, vec![0; 251 * 141 * 3]).unwrap(),
            meta: placed(chrome, Some(area)),
        };
        let cut = frame.crop(16.4, 1072.0, 501.2, 281.5).unwrap();
        assert_eq!((cut.width(), cut.height()), (251, 141));
        assert_eq!(placed(chrome, None), chrome);
    }

    #[cfg(unix)]
    #[test]
    fn frames_painted_before_a_scale_change_are_dropped() {
        let (mut engine, mut session, _output, requests) = pending_session();
        let viewport = json!({"deviceWidth": 800, "deviceHeight": 480, "pageScaleFactor": 1});
        session.apply(Request::ScreencastScale(0.5)).unwrap();
        let start = session.next;
        session
            .message(
                &json!({"id": start, "result": {}}).to_string(),
                &engine.shared,
            )
            .unwrap();
        send_test_frame_with_meta(
            &mut session,
            &engine.shared,
            1,
            [255, 0, 0],
            viewport.clone(),
        );
        assert!(engine.take_screencast().is_some());
        // The scale goes to 1: a frame Chrome painted at half scale has the
        // viewport's size in CSS pixels too, and is dropped until Chrome
        // answers the restart.
        session.apply(Request::ScreencastScale(1.0)).unwrap();
        let restart = session.next;
        send_test_frame_with_meta(
            &mut session,
            &engine.shared,
            2,
            [0, 255, 0],
            viewport.clone(),
        );
        assert!(
            engine.take_screencast().is_none(),
            "a half-scale frame came through"
        );
        session
            .message(
                &json!({"id": restart, "result": {}}).to_string(),
                &engine.shared,
            )
            .unwrap();
        send_test_frame_with_meta(
            &mut session,
            &engine.shared,
            3,
            [0, 0, 255],
            viewport.clone(),
        );
        assert!(near(
            engine.take_screencast().unwrap().pixels.rgb(),
            [0, 0, 255]
        ));
        // The app asking for another scale drops the frame waiting to be taken.
        send_test_frame_with_meta(&mut session, &engine.shared, 4, [1, 2, 3], viewport);
        engine.scale = 1.0;
        engine.set_screencast_scale(0.25).unwrap();
        assert!(engine.take_screencast().is_none());
        let asked: Vec<_> = requests.try_iter().collect();
        assert_eq!(asked, [Request::ScreencastScale(0.25)]);
    }

    #[cfg(unix)]
    #[test]
    fn a_frame_between_the_ask_and_the_engines_thread_seeing_it_is_dropped() {
        // The app asks for an area; before the engine's thread has taken
        // the request, Chrome sends a frame painted at the old viewport and
        // scale. It matches the old viewport, but it is from before the
        // change, so it is dropped until Chrome answers the restart.
        let (mut engine, mut session, _output, requests) = pending_session();
        let viewport = json!({"deviceWidth": 800, "deviceHeight": 480, "pageScaleFactor": 1});
        let area = ScreencastArea {
            x: 8,
            y: 113,
            width: 320,
            height: 181,
        };
        engine.set_screencast_area(Some(area)).unwrap();
        send_test_frame_with_meta(&mut session, &engine.shared, 1, [255, 0, 0], viewport);
        assert!(
            engine.take_screencast().is_none(),
            "an old-viewport frame came through"
        );
        let asked: Vec<_> = requests.try_iter().collect();
        assert_eq!(asked, [Request::ScreencastArea(Some(area))]);
        session.apply(Request::ScreencastArea(Some(area))).unwrap();
        let restart = session.next;
        session
            .message(
                &json!({"id": restart, "result": {}}).to_string(),
                &engine.shared,
            )
            .unwrap();
        let sized = json!({"deviceWidth": 320, "deviceHeight": 181, "pageScaleFactor": 1});
        send_test_frame_sized(
            &mut session,
            &engine.shared,
            2,
            [0, 0, 255],
            sized,
            (320, 181),
        );
        let taken = engine.take_screencast().unwrap();
        assert_eq!((taken.meta.scroll_x, taken.meta.scroll_y), (8.0, 113.0));
    }

    #[cfg(unix)]
    #[test]
    fn a_refused_restart_does_not_drop_every_later_frame() {
        // Chrome refuses the restart's `Page.startScreencast` (a page busy
        // swapping its renderer): its frames after that still come through.
        let (mut engine, mut session, _output, _requests) = pending_session();
        let area = ScreencastArea {
            x: 8,
            y: 113,
            width: 320,
            height: 181,
        };
        engine.set_screencast_area(Some(area)).unwrap();
        session.apply(Request::ScreencastArea(Some(area))).unwrap();
        let restart = session.next;
        session
            .message(
                &json!({"id": restart, "error": {"code": -32000, "message": "busy"}}).to_string(),
                &engine.shared,
            )
            .unwrap();
        let sized = json!({"deviceWidth": 320, "deviceHeight": 181, "pageScaleFactor": 1});
        send_test_frame_sized(
            &mut session,
            &engine.shared,
            1,
            [0, 0, 255],
            sized,
            (320, 181),
        );
        assert!(
            engine.take_screencast().is_some(),
            "frames dropped after a refused restart"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_partly_painted_area_frame_is_dropped() {
        // Just after the area changes, Chrome can send a frame that says
        // the area's size but holds only part of its pixels (201 of 320
        // wide): cut as the area, the region would come out narrow.
        let (mut engine, mut session, _output, _requests) = pending_session();
        let area = ScreencastArea {
            x: 8,
            y: 113,
            width: 320,
            height: 181,
        };
        session.apply(Request::ScreencastArea(Some(area))).unwrap();
        let start = session.next;
        session
            .message(
                &json!({"id": start, "result": {}}).to_string(),
                &engine.shared,
            )
            .unwrap();
        let sized = json!({"deviceWidth": 320, "deviceHeight": 181, "pageScaleFactor": 1});
        send_test_frame_sized(
            &mut session,
            &engine.shared,
            1,
            [255, 0, 0],
            sized.clone(),
            (201, 181),
        );
        assert!(
            engine.take_screencast().is_none(),
            "a partly painted frame came through"
        );
        send_test_frame_sized(
            &mut session,
            &engine.shared,
            2,
            [0, 0, 255],
            sized,
            (320, 181),
        );
        let taken = engine.take_screencast().unwrap();
        assert_eq!((taken.pixels.width(), taken.pixels.height()), (320, 181));
    }

    #[cfg(unix)]
    #[test]
    fn frames_painted_before_an_area_change_are_dropped_whatever_their_size() {
        use std::io::Read;
        let (mut engine, mut session, mut output, requests) = pending_session();
        let area = |x| ScreencastArea {
            x,
            y: 40,
            width: 30,
            height: 20,
        };
        let sized = json!({"deviceWidth": 30, "deviceHeight": 20, "pageScaleFactor": 1});
        // An area at x 10 is cast, and Chrome answered its restart.
        session
            .apply(Request::ScreencastArea(Some(area(10))))
            .unwrap();
        let start = session.next;
        session
            .message(
                &json!({"id": start, "result": {}}).to_string(),
                &engine.shared,
            )
            .unwrap();
        send_test_frame_sized(
            &mut session,
            &engine.shared,
            1,
            [255, 0, 0],
            sized.clone(),
            (30, 20),
        );
        let taken = engine.take_screencast().unwrap();
        assert_eq!((taken.meta.scroll_x, taken.meta.scroll_y), (10.0, 40.0));
        // The area moves to x 50, the same size. Frames that come before
        // Chrome answers the restart were painted at x 10: placed at x 50
        // they would be cut wrong, so they are dropped (and acknowledged).
        session
            .apply(Request::ScreencastArea(Some(area(50))))
            .unwrap();
        let restart = session.next;
        send_test_frame_sized(
            &mut session,
            &engine.shared,
            2,
            [0, 255, 0],
            sized.clone(),
            (30, 20),
        );
        assert!(
            engine.take_screencast().is_none(),
            "a stale frame came through"
        );
        session
            .message(
                &json!({"id": restart, "result": {}}).to_string(),
                &engine.shared,
            )
            .unwrap();
        send_test_frame_sized(
            &mut session,
            &engine.shared,
            3,
            [0, 0, 255],
            sized,
            (30, 20),
        );
        let taken = engine.take_screencast().unwrap();
        assert!(near(&taken.pixels.rgb()[..3], [0, 0, 255]));
        assert_eq!((taken.meta.scroll_x, taken.meta.scroll_y), (50.0, 40.0));
        // A frame of another size than the area's is not the area's.
        let viewport = json!({"deviceWidth": 800, "deviceHeight": 480, "pageScaleFactor": 1});
        send_test_frame_with_meta(&mut session, &engine.shared, 4, [9, 9, 9], viewport);
        assert!(engine.take_screencast().is_none());
        // The app asking for another area drops the frame waiting to be
        // taken, and acknowledges it so Chrome sends the next: the first
        // of two was acknowledged as it came, the second waits with its id.
        engine.area = Some(area(50));
        let small = json!({"deviceWidth": 30, "deviceHeight": 20});
        send_test_frame_with_meta(&mut session, &engine.shared, 5, [1, 2, 3], small.clone());
        send_test_frame_with_meta(&mut session, &engine.shared, 6, [1, 2, 3], small);
        engine.set_screencast_area(None).unwrap();
        assert!(engine.take_screencast().is_none());
        let asked: Vec<_> = requests.try_iter().collect();
        assert_eq!(asked, [Request::Ack(6), Request::ScreencastArea(None)]);
        drop(session);
        let mut wire = String::new();
        output.read_to_string(&mut wire).unwrap();
        let sent: Vec<Value> = wire
            .split('\0')
            .filter_map(|m| serde_json::from_str(m).ok())
            .collect();
        let metrics: Vec<_> = sent
            .iter()
            .filter(|m| m["method"] == "Emulation.setDeviceMetricsOverride")
            .map(|m| m["params"]["viewport"]["x"].clone())
            .collect();
        assert_eq!(metrics, [Value::Null, json!(10), json!(50)]);
        let acks: Vec<_> = sent
            .iter()
            .filter(|m| m["method"] == "Page.screencastFrameAck")
            .map(|m| m["params"]["sessionId"].as_i64().unwrap())
            .collect();
        assert_eq!(acks, [1, 2, 3, 4, 5]);
    }

    #[cfg(unix)]
    #[test]
    fn a_model_read_cannot_take_a_later_document_frame() {
        let (mut engine, mut session, _output, _requests) = pending_session();
        let scope = engine.screencast_scope().unwrap();
        // A model read began in A. Navigation and a genuine sole B frame
        // arrive before the model consumer asks for its frame.
        session
            .message(
                &json!({"sessionId":"ours", "method":"Page.frameNavigated",
            "params":{"frame":{"id":"main", "url":"https://b.test"}}})
                .to_string(),
                &engine.shared,
            )
            .unwrap();
        send_test_frame(&mut session, &engine.shared, 1, [0, 0, 255]);
        assert!(
            engine.take_screencast_for(&scope).is_none(),
            "A model must not consume sole fresh B"
        );
        assert!(near(
            engine.take_screencast().unwrap().pixels.rgb(),
            [0, 0, 255]
        ));
    }

    #[cfg(unix)]
    #[test]
    fn requested_resize_discards_pending_old_viewport_before_take() {
        let (mut engine, mut session, _output, requests) = pending_session();
        send_test_frame(&mut session, &engine.shared, 1, [255, 0, 0]);
        send_test_frame(&mut session, &engine.shared, 2, [255, 0, 0]);
        engine.resize(40, 24).unwrap();
        assert!(
            engine.take_screencast().is_none(),
            "80-column source frame escaped into 40-column viewport"
        );
        let mut acks = 0;
        while let Ok(request) = requests.try_recv() {
            if matches!(request, Request::Ack(2)) {
                acks += 1;
            }
        }
        assert_eq!(acks, 1);
    }

    #[cfg(unix)]
    #[test]
    fn navigation_retries_viewport_metrics_refused_during_renderer_swap() {
        let (mut engine, mut session, _output, requests) = pending_session();
        engine.resize(40, 24).unwrap();
        while let Ok(request) = requests.try_recv() {
            session.apply(request).unwrap();
        }
        let refused = session
            .pending
            .iter()
            .find_map(|(id, p)| matches!(p, Pending::Viewport(1)).then_some(*id))
            .unwrap();
        session
            .message(
                &json!({"id":refused,"error":{"message":"Not attached to an active page"}})
                    .to_string(),
                &engine.shared,
            )
            .unwrap();
        session.message(&json!({"sessionId":"ours", "method":"Page.frameNavigated", "params":{"frame":{"url":"https://b.test"}}}).to_string(), &engine.shared).unwrap();
        let retried = session
            .pending
            .iter()
            .find_map(|(id, p)| matches!(p, Pending::Viewport(1)).then_some(*id));
        assert!(
            retried.is_some(),
            "a refused viewport must not leave all future model reads blocked"
        );
        session
            .message(
                &json!({"id":retried.unwrap(),"result":{}}).to_string(),
                &engine.shared,
            )
            .unwrap();
        assert!(engine.screencast_scope().is_some());
    }

    #[cfg(unix)]
    #[test]
    fn viewport_scope_waits_for_matching_applied_metrics_and_preserves_fresh_frame() {
        use std::io::Read;
        let (mut engine, mut session, mut output, requests) = pending_session();
        let old = engine.screencast_scope().unwrap();
        engine.resize(40, 24).unwrap();
        assert!(
            engine.screencast_scope().is_none(),
            "request alone is not application"
        );
        while let Ok(request) = requests.try_recv() {
            session.apply(request).unwrap();
        }
        let apply = session
            .pending
            .iter()
            .find_map(|(id, pending)| matches!(pending, Pending::Viewport(1)).then_some(*id))
            .unwrap();
        send_test_frame_with_meta(
            &mut session,
            &engine.shared,
            10,
            [255, 0, 0],
            json!({"deviceWidth":800,"deviceHeight":480}),
        );
        assert!(
            engine.take_screencast().is_none(),
            "queued old-width event must not become current"
        );
        send_test_frame_with_meta(
            &mut session,
            &engine.shared,
            11,
            [0, 0, 255],
            json!({"deviceWidth":400,"deviceHeight":480}),
        );
        assert!(engine.take_screencast_for(&old).is_none());
        assert!(engine.screencast_scope().is_none());
        session
            .message(&json!({"id":apply,"result":{}}).to_string(), &engine.shared)
            .unwrap();
        let current = engine.screencast_scope().unwrap();
        assert!(near(
            engine.take_screencast_for(&current).unwrap().pixels.rgb(),
            [0, 0, 255]
        ));
        // A repeated request for the same source geometry keeps the valid scope.
        engine.resize(40, 24).unwrap();
        assert!(engine.screencast_scope_is_current(&current));
        // A different engine can never use this token.
        assert!(!ChromeEngine::new().screencast_scope_is_current(&current));
        drop(session);
        let mut wire = String::new();
        output.read_to_string(&mut wire).unwrap();
        for ack in [10, 11] {
            assert_eq!(
                wire.split('\0')
                    .filter_map(|m| serde_json::from_str::<Value>(m).ok())
                    .filter(|m| m["method"] == "Page.screencastFrameAck"
                        && m["params"]["sessionId"] == ack)
                    .count(),
                1
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn other_navigation_boundaries_preserve_pending_frame() {
        for event in [
            json!({"sessionId":"ours", "method":"Page.frameNavigated", "params":{"frame":{"parentId":"main", "url":"https://child.test"}}}),
            json!({"sessionId":"ours", "method":"Page.navigatedWithinDocument", "params":{"url":"https://a.test/#hash"}}),
            json!({"sessionId":"foreign", "method":"Page.frameNavigated", "params":{"frame":{"url":"https://other.test"}}}),
        ] {
            let (mut engine, mut session, _output, requests) = pending_session();
            send_test_frame(&mut session, &engine.shared, 1, [255, 0, 0]);
            send_test_frame(&mut session, &engine.shared, 2, [255, 0, 0]);
            session.message(&event.to_string(), &engine.shared).unwrap();
            assert!(near(
                engine.take_screencast().unwrap().pixels.rgb(),
                [255, 0, 0]
            ));
            assert!(matches!(requests.try_recv(), Ok(Request::Ack(2))));
            assert!(requests.try_recv().is_err());
        }
    }

    #[test]
    fn on_demand_frames_stay_at_most_one_ahead() {
        let meta = FrameMeta::default();
        let mut waiting = None;
        // The first comes with nothing waiting: acknowledged at once, so
        // Chrome paints the next while it waits.
        assert_eq!(keep_frame(&mut waiting, "a".into(), meta, 1), Some(1));
        // The next comes before the first was taken: it takes its place,
        // and waits unacknowledged (Chrome sends no more meanwhile).
        assert_eq!(keep_frame(&mut waiting, "b".into(), meta, 2), None);
        let (data, _, ack) = waiting.take().unwrap();
        assert_eq!((data.as_str(), ack), ("b", Some(2)));
        // Taken (and acknowledged then): the one after comes to an empty
        // slot, and is acknowledged as it comes.
        assert_eq!(keep_frame(&mut waiting, "c".into(), meta, 3), Some(3));
        assert_eq!(waiting.unwrap().2, None);
    }

    #[test]
    fn a_scaled_screencast_asks_for_fewer_pixels() {
        assert_eq!(scaled((800, 720), 1.0), (800, 720));
        assert_eq!(scaled((800, 720), 0.125), (100, 90));
        assert_eq!(scaled((800, 720), 0.001), (1, 1));
        // A frame at an eighth of the device is cut where a full one is.
        let frame = ScreencastFrame {
            pixels: RgbFrame::new(100, 90, vec![0; 100 * 90 * 3]).unwrap(),
            meta: FrameMeta {
                page_scale: 1.0,
                device_width: 800.0,
                device_height: 720.0,
                ..FrameMeta::default()
            },
        };
        let cut = frame.crop(80.0, 160.0, 480.0, 270.0).unwrap();
        assert_eq!((cut.width(), cut.height()), (60, 34));
    }

    #[test]
    fn every_spelling_of_a_sandbox_switch_is_dropped() {
        for arg in [
            "--no-sandbox",
            "-no-sandbox",
            "---no-sandbox",
            "--No-Sandbox",
            "--no-sandbox=1",
            "--disable-setuid-sandbox",
            "--disable-namespace-sandbox",
            "-disable-seccomp-filter-sandbox",
            "--disable-gpu-sandbox",
            "--no-zygote-sandbox",
            "--no-sandbox-and-elevated",
            "--single-process",
            "--no-zygote",
        ] {
            assert!(turns_sandbox_off(arg), "{arg}");
        }
        assert_eq!(turns_sandbox_off("/no-sandbox"), cfg!(windows));
        for arg in [
            "--lang=en",
            "--enable-sandbox",
            "https://no-sandbox.example",
            "--",
        ] {
            assert!(!turns_sandbox_off(arg), "{arg}");
        }
        let extra: Vec<String> = ["-no-sandbox", "--Disable-Setuid-Sandbox", "--lang=en"]
            .map(String::from)
            .to_vec();
        let args = launch_args(
            Path::new("/tmp/profile"),
            &extra,
            80,
            24,
            (10, 20),
            Wire::DEFAULT,
            false,
        );
        assert!(
            !args
                .iter()
                .any(|arg| arg.to_ascii_lowercase().contains("sandbox"))
        );
        let engine = ChromeEngine::new().args(extra);
        assert_eq!(engine.args, ["--lang=en"]);
    }

    #[cfg(unix)]
    #[test]
    fn the_profile_is_this_users_only() {
        use std::os::unix::fs::PermissionsExt;

        let _starts = STARTS.lock().unwrap_or_else(|e| e.into_inner());
        let profile = temporary_profile().unwrap();
        let mode = std::fs::metadata(&profile).unwrap().permissions().mode();
        std::fs::remove_dir(&profile).unwrap();
        assert_eq!(mode & 0o777, 0o700, "{mode:o}");
    }

    #[test]
    fn the_devtools_address_is_read_from_standard_error() {
        assert_eq!(
            devtools_url("DevTools listening on ws://127.0.0.1:41235/devtools/browser/ab-cd"),
            Some("ws://127.0.0.1:41235/devtools/browser/ab-cd".to_string())
        );
        assert_eq!(devtools_url("[1:2:ERROR] something else"), None);
    }

    #[test]
    fn screencast_frames_crop_by_their_scroll_and_scale() {
        // A 4 x 4 frame of a device 8 CSS pixels wide: half scale. Each
        // pixel's red is its index.
        let rgb = (0..16u8).flat_map(|i| [i, 0, 0]).collect();
        let frame = ScreencastFrame {
            pixels: RgbFrame::new(4, 4, rgb).unwrap(),
            meta: FrameMeta {
                scroll_y: 100.0,
                page_scale: 1.0,
                device_width: 8.0,
                device_height: 8.0,
                ..FrameMeta::default()
            },
        };
        // The document's (2, 102) to (6, 106) is the frame's (1, 1) to (3, 3).
        let part = frame.crop(2.0, 102.0, 4.0, 4.0).unwrap();
        assert_eq!((part.width(), part.height()), (2, 2));
        assert_eq!(part.rgb(), [5, 0, 0, 6, 0, 0, 9, 0, 0, 10, 0, 0]);
        // Above the scroll position: out of the frame.
        assert!(frame.crop(0.0, 0.0, 8.0, 50.0).is_none());
        // Partly in: clipped.
        assert_eq!(frame.crop(0.0, 98.0, 8.0, 4.0).unwrap().height(), 1);
        let meta = FrameMeta::of(&json!({"scrollOffsetY": 7.5, "pageScaleFactor": 2,
            "deviceWidth": 800, "timestamp": 1.5}));
        assert_eq!(
            (meta.scroll_y, meta.page_scale, meta.timestamp),
            (7.5, 2.0, Some(1.5))
        );
    }

    #[test]
    fn frames_decode_from_base64() {
        assert_eq!(base64_decode("aGk=").unwrap(), b"hi");
        assert_eq!(base64_decode("aGVsbG8gd29ybGQ=").unwrap(), b"hello world");
        assert_eq!(base64_decode("not base64!"), None);
        // A 1 x 1 JPEG, red.
        let encoded = encode(&jpeg(1, 1, [255, 0, 0]));
        let pixels = decode_frame(&encoded, (64, 64), false).unwrap();
        assert_eq!((pixels.width(), pixels.height()), (1, 1));
        assert!(near(pixels.rgb(), [255, 0, 0]), "{:?}", pixels.rgb());
    }

    #[test]
    fn frames_are_jpeg_within_the_size_asked_for() {
        // Larger than asked: not decoded at all.
        let big = encode(&jpeg(40, 30, [0, 0, 255]));
        assert!(decode_frame(&big, (40, 30), false).is_some());
        assert!(decode_frame(&big, (20, 30), false).is_none());
        assert!(decode_frame(&big, (40, 10), false).is_none());
        // Another format: refused, unless PNG frames were asked for.
        let mut png = Vec::new();
        image::RgbImage::from_pixel(8, 6, image::Rgb([255, 0, 0]))
            .write_to(&mut io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        assert!(decode_frame(&encode(&png), (64, 64), false).is_none());
        let pixels = decode_frame(&encode(&png), (64, 64), true).unwrap();
        assert_eq!((pixels.width(), pixels.height()), (8, 6));
        assert_eq!(&pixels.rgb()[..3], [255, 0, 0]);
        // Within the size asked for, as a JPEG is; and a JPEG still decodes.
        assert!(decode_frame(&encode(&png), (2, 2), true).is_none());
        assert!(decode_frame(&big, (40, 30), true).is_some());
        assert!(decode_frame(&encode(b"\xff\xd8\xff garbage"), (64, 64), false).is_none());
        assert!(decode_frame(&encode(b"\x89PNG garbage"), (64, 64), true).is_none());
    }

    /// A `width` x `height` JPEG of one colour, at the best quality.
    fn jpeg(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 100)
            .encode_image(&image::RgbImage::from_pixel(width, height, image::Rgb(rgb)))
            .unwrap();
        out
    }

    /// Whether `got` is `want`, within what JPEG changes of a colour.
    fn near(got: &[u8], want: [u8; 3]) -> bool {
        got.len() == 3 && got.iter().zip(want).all(|(g, w)| g.abs_diff(w) <= 3)
    }

    /// Base64 for the test above.
    fn encode(bytes: &[u8]) -> String {
        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::new();
        for chunk in bytes.chunks(3) {
            let n = chunk.iter().fold(0u32, |n, &b| n << 8 | b as u32) << (8 * (3 - chunk.len()));
            for i in 0..=chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            }
            for _ in chunk.len()..3 {
                out.push('=');
            }
        }
        out
    }

    #[test]
    fn the_browser_is_muted_unless_audio_is_asked_for() {
        let muted = launch_args(Path::new("/p"), &[], 80, 24, (10, 20), Wire::DEFAULT, false);
        assert!(muted.contains(&"--mute-audio".to_string()));
        let loud = launch_args(Path::new("/p"), &[], 80, 24, (10, 20), Wire::DEFAULT, true);
        assert!(!loud.iter().any(|arg| arg.contains("mute")), "{loud:?}");
        assert!(!ChromeEngine::new().audio);
        assert!(ChromeEngine::new().audio(true).audio);
    }

    #[test]
    fn downloads_are_denied_unless_a_quarantine_is_given() {
        assert_eq!(ChromeEngine::new().downloads, Downloads::Deny);
        assert_eq!(
            download_behavior(&Downloads::Deny),
            json!({"behavior": "deny"})
        );
        let kept = download_behavior(&Downloads::Quarantine(PathBuf::from("/q")));
        // Named by the download's id: the page chooses neither name nor place.
        assert_eq!(kept["behavior"], "allowAndName");
        assert_eq!(kept["downloadPath"], "/q");
        assert_eq!(kept["eventsEnabled"], true);
    }

    #[test]
    fn listeners_get_only_the_methods_they_asked_for() {
        let listeners: Listeners = Arc::default();
        let devtools = DevTools {
            calls: Arc::default(),
            listeners: Arc::clone(&listeners),
            front: Arc::default(),
        };
        let pings = devtools.listen(&["Runtime.bindingCalled"]);
        let gone = devtools.listen(&["Runtime.bindingCalled"]);
        drop(gone);
        deliver(&listeners, "Page.loadEventFired", &json!({}));
        deliver(&listeners, "Runtime.bindingCalled", &json!({"name": "x"}));
        assert_eq!(
            pings.try_recv().unwrap(),
            DevToolsEvent {
                method: "Runtime.bindingCalled".into(),
                params: json!({"name": "x"})
            }
        );
        assert!(pings.try_recv().is_err());
        // The dropped receiver was forgotten.
        assert_eq!(listeners.listeners.lock().unwrap().len(), 1);
    }

    #[test]
    fn a_kept_profile_is_made_private_and_never_removed() {
        let _starts = STARTS.lock().unwrap_or_else(|e| e.into_inner());
        let dir = std::env::temp_dir().join(format!("rich-embed-kept-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut engine = ChromeEngine::new()
            .binary("/nonexistent/rich-embed-chrome")
            .profile(&dir);
        assert!(engine.start().is_err());
        drop(engine);
        assert!(dir.is_dir(), "a kept profile stays");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&dir).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o700, "{mode:o}");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A download a page starts, from the browser `RICH_EMBED_CHROME`
    /// names (skipped without one): with a quarantine it is announced and
    /// lands there under its id; denied, it never begins.
    fn download_with(downloads: Downloads) -> Option<(DevToolsEvent, DevToolsEvent)> {
        let binary = std::env::var_os("RICH_EMBED_CHROME")?;
        let _starts = STARTS.lock().unwrap_or_else(|e| e.into_inner());
        let mut engine = ChromeEngine::new().binary(binary).downloads(downloads);
        engine.resize(20, 10).unwrap();
        let devtools = engine.devtools().unwrap();
        let begun = devtools.listen(&["Browser.downloadWillBegin", "Browser.downloadProgress"]);
        engine
            .open("data:text/html,<a id=d download=evil.sh href='data:text/plain,hi'>x</a>")
            .unwrap();
        let start = Instant::now();
        while start.elapsed() < Duration::from_secs(30) {
            let clicked = devtools.call(
                "Runtime.evaluate",
                json!({"expression": "document.getElementById('d') && (d.click(), 1)"}),
                Duration::from_secs(10),
            );
            if clicked.is_ok_and(|r| r["result"]["value"] == 1) {
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
        let first = begun.recv_timeout(Duration::from_secs(5)).ok()?;
        // The engine (and the browser) must outlive the download.
        while let Ok(event) = begun.recv_timeout(Duration::from_secs(10)) {
            if event.params["state"] == "completed" {
                return Some((first, event));
            }
        }
        let unfinished = DevToolsEvent {
            method: String::new(),
            params: json!({}),
        };
        Some((first, unfinished))
    }

    #[test]
    fn a_quarantined_download_is_announced_and_kept_under_its_id() {
        if std::env::var_os("RICH_EMBED_CHROME").is_none() {
            eprintln!("skipped: set RICH_EMBED_CHROME to a Chrome or Chromium binary to run");
            return;
        }
        let dir = std::env::temp_dir().join(format!("rich-embed-q-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (event, done) = download_with(Downloads::Quarantine(dir.clone())).expect("no download");
        assert_eq!(event.method, "Browser.downloadWillBegin");
        assert_eq!(event.params["suggestedFilename"], "evil.sh");
        let guid = event.params["guid"].as_str().unwrap();
        assert_eq!(done.params["state"], "completed", "{done:?}");
        assert!(dir.join(guid).is_file(), "not kept under its id");
        assert!(!dir.join("evil.sh").exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_denied_download_never_begins() {
        if std::env::var_os("RICH_EMBED_CHROME").is_none() {
            eprintln!("skipped: set RICH_EMBED_CHROME to a Chrome or Chromium binary to run");
            return;
        }
        assert!(download_with(Downloads::Deny).is_none());
    }

    /// Every message a scripted session sent with `method`.
    fn sent_as(session: &Session, method: &str) -> Vec<Value> {
        let Transport::Script(sent) = &session.transport else {
            panic!("a scripted session");
        };
        sent.iter()
            .map(|text| serde_json::from_str::<Value>(text).unwrap())
            .filter(|message| message["method"] == method)
            .collect()
    }

    /// The listeners of a scripted session, as its app has them.
    fn devtools_of(session: &Session) -> DevTools {
        DevTools {
            calls: Arc::default(),
            listeners: Arc::clone(&session.listeners),
            front: Arc::default(),
        }
    }

    #[test]
    fn a_script_dialog_is_dismissed_unless_the_app_answers_it() {
        let (mut session, shared, _) = scripted();
        let devtools = devtools_of(&session);
        let answered = devtools.listen(&["RichEmbed.dialogAnswered"]);
        let open = |session: &mut Session, page: &str, kind: &str| {
            session
                .message(
                    &json!({"sessionId": page, "method": "Page.javascriptDialogOpening",
                            "params": {"type": kind, "message": "Hello"}})
                    .to_string(),
                    &shared,
                )
                .unwrap();
        };
        open(&mut session, "S0", "alert");
        // One in the background, and the question before leaving a page.
        open(&mut session, "S9", "confirm");
        open(&mut session, "S0", "beforeunload");
        let sent = sent_as(&session, "Page.handleJavaScriptDialog");
        let of: Vec<(&Value, &Value)> = sent
            .iter()
            .map(|m| (&m["sessionId"], &m["params"]["accept"]))
            .collect();
        assert_eq!(
            of,
            [
                (&json!("S0"), &json!(false)),
                (&json!("S9"), &json!(false)),
                (&json!("S0"), &json!(true)),
            ]
        );
        let told: Vec<Value> = answered.try_iter().map(|event| event.params).collect();
        assert_eq!(told.len(), 3);
        assert_eq!(
            told[0],
            json!({"type": "alert", "message": "Hello", "accepted": false, "front": true})
        );
        assert_eq!(told[1]["front"], false);
        // An app that listens for them answers the front page's itself;
        // those of the background, which it does not hear of, still go.
        let own = devtools.listen(&["Page.javascriptDialogOpening"]);
        open(&mut session, "S0", "alert");
        open(&mut session, "S9", "alert");
        assert_eq!(sent_as(&session, "Page.handleJavaScriptDialog").len(), 4);
        assert_eq!(own.try_iter().count(), 1);
        // One whose channel is full does not hear of it, so it is dismissed.
        for _ in 0..LISTEN_CAPACITY {
            deliver(
                &devtools.listeners,
                "Page.javascriptDialogOpening",
                &json!({}),
            );
        }
        open(&mut session, "S0", "alert");
        assert_eq!(sent_as(&session, "Page.handleJavaScriptDialog").len(), 5);
        // As it is once the app has stopped listening.
        drop(own);
        open(&mut session, "S0", "alert");
        assert_eq!(sent_as(&session, "Page.handleJavaScriptDialog").len(), 6);
    }

    #[test]
    fn a_window_a_page_opens_is_closed_and_the_engines_own_pages_are_not() {
        let (mut session, shared, _) = scripted();
        assert_eq!(sent_as(&session, "Target.setDiscoverTargets").len(), 1);
        let created = |session: &mut Session, id: &str| {
            session
                .message(
                    &json!({"method": "Target.targetCreated",
                            "params": {"targetInfo": {"targetId": id, "type": "page"}}})
                    .to_string(),
                    &shared,
                )
                .unwrap();
        };
        // Pages there when none was asked for are left alone.
        created(&mut session, "other");
        assert!(sent_as(&session, "Target.closeTarget").is_empty());
        session
            .message(
                &json!({"sessionId": "S0", "method": "Page.windowOpen",
                        "params": {"url": "https://x.example/"}})
                .to_string(),
                &shared,
            )
            .unwrap();
        created(&mut session, "T0");
        assert!(sent_as(&session, "Target.closeTarget").is_empty());
        created(&mut session, "window");
        let closed = sent_as(&session, "Target.closeTarget");
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0]["params"]["targetId"], "window");
        // An app that looks after the targets keeps them.
        let own = devtools_of(&session).listen(&["Target.targetCreated"]);
        created(&mut session, "kept");
        assert_eq!(sent_as(&session, "Target.closeTarget").len(), 1);
        assert_eq!(own.try_iter().count(), 1);
        // Until it stops listening.
        drop(own);
        created(&mut session, "after");
        assert_eq!(sent_as(&session, "Target.closeTarget").len(), 2);
    }

    /// Through a real Chrome: a page that opens an alert goes on, and a
    /// window it opens does not stay.
    #[test]
    fn chrome_goes_on_after_an_alert_and_keeps_no_window() {
        if std::env::var_os("RICH_EMBED_CHROME").is_none() {
            eprintln!("skipped: set RICH_EMBED_CHROME to a Chrome or Chromium binary to run");
            return;
        }
        let mut engine = ChromeEngine::new();
        engine.open("data:text/html,<p>page</p>").unwrap();
        let devtools = engine.devtools().unwrap();
        let events = devtools.listen(&["Page.windowOpen", "RichEmbed.dialogAnswered"]);
        let wait = Duration::from_secs(20);
        let run = |script: &str| {
            devtools
                .call(
                    "Runtime.evaluate",
                    json!({"expression": script, "userGesture": true, "returnByValue": true}),
                    wait,
                )
                .unwrap()["result"]["value"]
                .clone()
        };
        assert_eq!(run("alert('one'); confirm('two')"), false);
        for text in ["one", "two"] {
            assert_eq!(events.recv_timeout(wait).unwrap().params["message"], text);
        }
        run("open('about:blank'), 0");
        assert_eq!(events.recv_timeout(wait).unwrap().method, "Page.windowOpen");
        let end = Instant::now() + wait;
        loop {
            let targets = devtools.call("Target.getTargets", json!({}), wait).unwrap();
            // Chrome's own first page and the engine's.
            let windows = targets["targetInfos"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|t| t["type"] == "page" && !t["openerId"].is_null())
                .count();
            if windows == 0 {
                break;
            }
            assert!(Instant::now() < end, "the window stayed: {targets}");
            thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(run("1"), 1);
    }

    /// One message from the browser to `session`, as JSON.
    #[cfg(unix)]
    fn receive(session: &mut Session, shared: &Mutex<Shared>, message: Value) -> io::Result<()> {
        session.message(&message.to_string(), shared)
    }

    #[test]
    fn a_retired_browsers_thread_ending_late_leaves_the_next_one_alone() {
        let shared = Arc::new(Mutex::new(Shared::default()));
        lock(&shared).generation = 2;
        // The thread of the browser started as generation 1, retired since.
        thread_ended(&shared, 1, "the browser closed: killed");
        {
            let state = lock(&shared);
            assert!(!state.ended);
            assert_eq!(state.state.error, None);
        }
        // The current browser's thread ending does end the engine.
        thread_ended(&shared, 2, "the browser closed: killed");
        let state = lock(&shared);
        assert!(state.ended);
        assert!(
            state
                .state
                .error
                .as_deref()
                .unwrap()
                .starts_with("Chrome: ")
        );
    }

    #[cfg(unix)]
    #[test]
    fn only_the_pages_own_detach_ends_the_engine() {
        let (engine, mut session, _output, _requests) = pending_session();
        // Another target's, as the browser sends it: no session id on the
        // message, the target's in its parameters.
        for other in [
            json!({"method": "Target.detachedFromTarget",
                   "params": {"sessionId": "theirs", "targetId": "worker"}}),
            json!({"method": "Target.detachedFromTarget", "params": {"targetId": "worker"}}),
            json!({"sessionId": "theirs", "method": "Inspector.detached",
                   "params": {"reason": "target_closed"}}),
        ] {
            assert!(receive(&mut session, &engine.shared, other).is_ok());
        }
        for own in [
            json!({"method": "Target.detachedFromTarget", "params": {"sessionId": "ours"}}),
            json!({"method": "Target.detachedFromTarget", "params": {"targetId": "main"}}),
            json!({"sessionId": "ours", "method": "Inspector.detached",
                   "params": {"reason": "target_closed"}}),
        ] {
            let error = receive(&mut session, &engine.shared, own).unwrap_err();
            assert_eq!(error.to_string(), "the page was closed");
        }
    }

    #[cfg(unix)]
    fn call(session: &mut Session, method: &str) -> Receiver<Answer> {
        let (answer, wait) = mpsc::channel();
        session
            .call(Call {
                method: method.into(),
                params: json!({}),
                page: session.front,
                answer,
            })
            .unwrap();
        wait
    }

    #[cfg(unix)]
    #[test]
    fn a_crashed_page_fails_its_calls_at_once_until_it_is_reloaded() {
        let (engine, mut session, _output, _requests) = pending_session();
        let waiting = call(&mut session, "Runtime.evaluate");
        assert!(waiting.try_recv().is_err(), "answered before the crash");
        let crash = json!({"sessionId": "ours", "method": "Inspector.targetCrashed", "params": {}});
        receive(&mut session, &engine.shared, crash).unwrap();
        let error = waiting.try_recv().expect("still waiting").unwrap_err();
        assert_eq!(error.to_string(), "the page crashed");
        assert!(engine.state().crashed);
        assert_eq!(engine.state().error, None, "the browser lives");
        // A call made now fails at once; a reload is sent.
        let later = call(&mut session, "DOMSnapshot.captureSnapshot");
        assert!(later.try_recv().unwrap().is_err());
        let reload = call(&mut session, "Page.reload");
        assert!(reload.try_recv().is_err(), "a reload goes to the page");
        let reloaded = json!({"sessionId": "ours",
                              "method": "Inspector.targetReloadedAfterCrash", "params": {}});
        receive(&mut session, &engine.shared, reloaded).unwrap();
        assert!(!engine.state().crashed);
        let again = call(&mut session, "Runtime.evaluate");
        assert!(again.try_recv().is_err(), "sent to the page again");
    }

    /// What `session` wrote to the browser so far, as messages.
    #[cfg(unix)]
    fn sent(session: Session, mut output: io::PipeReader) -> Vec<Value> {
        use std::io::Read;
        drop(session);
        let mut wire = String::new();
        output.read_to_string(&mut wire).unwrap();
        wire.split('\0')
            .filter_map(|m| serde_json::from_str(m).ok())
            .collect()
    }

    #[cfg(unix)]
    #[test]
    fn a_page_in_the_background_keeps_its_target_and_only_the_front_one_is_cast() {
        let (mut engine, mut session, output, requests) = pending_session();
        let shared = Arc::clone(&engine.shared);
        let shared = &*shared;
        assert_eq!(engine.pages(), vec![engine.page()]);
        let first = engine.page();
        // The first page is somewhere, and scrolled events are its own.
        let listened = engine.devtools().unwrap().listen(&["Page.loadEventFired"]);
        session.history().unwrap();
        let history = |session: &mut Session, id: u64, url: &str| {
            let answer = json!({"id": id, "result": {"currentIndex": 0,
                "entries": [{"id": 1, "url": url, "title": "T"}]}});
            session.message(&answer.to_string(), shared).unwrap();
        };
        let asked = session.next;
        history(&mut session, asked, "https://one.test/");
        assert_eq!(lock(shared).state.url, "https://one.test/");
        // Another page, in front: a target of its own. The first one's
        // screencast stops; its target is not closed.
        let second = engine.new_page("https://two.test/").unwrap();
        assert_ne!(first, second);
        assert_eq!(
            (engine.page(), engine.pages()),
            (second, vec![first, second])
        );
        session.route(requests.try_recv().unwrap(), shared).unwrap();
        assert!(session.session.is_none(), "waiting for the new target");
        assert_eq!(
            lock(shared).state.url,
            "",
            "the old page's address is not the new one's"
        );
        let create = session.next;
        session
            .message(
                &json!({"id": create, "result": {"targetId": "second"}}).to_string(),
                shared,
            )
            .unwrap();
        let attach = session.next;
        session
            .message(
                &json!({"id": attach, "result": {"sessionId": "theirs"}}).to_string(),
                shared,
            )
            .unwrap();
        assert_eq!(session.session.as_deref(), Some("theirs"));
        // The background page's events reach no listener and move no state.
        session
            .message(
                &json!({"sessionId": "ours", "method": "Page.loadEventFired", "params": {}})
                    .to_string(),
                shared,
            )
            .unwrap();
        assert!(listened.try_recv().is_err());
        session
            .message(
                &json!({"sessionId": "theirs", "method": "Page.loadEventFired", "params": {}})
                    .to_string(),
                shared,
            )
            .unwrap();
        assert!(listened.try_recv().is_ok());
        // The front page cannot be closed; an unknown one is not found.
        assert_eq!(
            engine.close_page(second).unwrap_err().kind(),
            ErrorKind::InvalidInput
        );
        assert_eq!(
            engine.activate_page(PageId(99)).unwrap_err().kind(),
            ErrorKind::NotFound
        );
        // A reading begun before a change of page is not the new front
        // page's, from the moment the change is asked for: its scope is
        // no longer current, and none is given until the page that comes
        // in front has its viewport applied. (Else a reading that began
        // just before the engine's thread took the request would be
        // dropped as stale, and a page that sits still never read again.)
        {
            let mut state = lock(shared);
            state.applied_viewport = Some(state.viewport_revision);
        }
        let before = engine.screencast_scope().expect("a scope");
        assert!(engine.screencast_scope_is_current(&before));
        // Back to the first: activated, cast again, its history asked for.
        engine.activate_page(first).unwrap();
        assert!(!engine.screencast_scope_is_current(&before));
        assert!(engine.screencast_scope().is_none());
        session.route(requests.try_recv().unwrap(), shared).unwrap();
        assert_eq!(session.session.as_deref(), Some("ours"));
        assert_eq!(lock(shared).state.url, "https://one.test/");
        // The second, now in the background, is closed.
        engine.close_page(second).unwrap();
        assert_eq!(engine.pages(), vec![first]);
        session.route(requests.try_recv().unwrap(), shared).unwrap();
        let wire = sent(session, output);
        let of = |method: &str| -> Vec<&Value> {
            wire.iter().filter(|m| m["method"] == method).collect()
        };
        assert_eq!(of("Target.createTarget").len(), 1);
        assert_eq!(
            of("Target.createTarget")[0]["params"]["url"],
            "https://two.test/"
        );
        assert_eq!(of("Target.activateTarget")[0]["params"]["targetId"], "main");
        let closed = of("Target.closeTarget");
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0]["params"]["targetId"], "second");
        // Each page's screencast was stopped as it left the front, in its
        // own session, and started in the session that came in front.
        let stops: Vec<&str> = of("Page.stopScreencast")
            .iter()
            .filter_map(|m| m["sessionId"].as_str())
            .collect();
        assert!(
            stops.contains(&"ours") && stops.contains(&"theirs"),
            "{stops:?}"
        );
        let last_start = of("Page.startScreencast").last().unwrap()["sessionId"].clone();
        assert_eq!(last_start, "ours");
    }

    #[cfg(unix)]
    #[test]
    fn a_browser_started_again_numbers_its_page_as_the_engine_does() {
        // The engine's front page keeps its id across a restart: the new
        // browser's thread must know its one page by that id, or a page
        // opened after it would park it under another, and coming back to
        // it would find nothing.
        let (mut engine, session, _output, requests) = pending_session();
        drop(session);
        let second = engine.new_page("https://two.test/").unwrap();
        let _ = requests.try_recv();
        assert_eq!(engine.page(), second);
        // The browser goes and another starts: its session, as `run`
        // makes it.
        let (read, write) = io::pipe().unwrap();
        let transport = Transport::Pipe {
            write,
            read: mpsc::channel().1,
            stderr: mpsc::channel().1,
        };
        let mut session = Session::new(transport, engine.cell, &engine.wiring());
        assert_eq!(PageId(session.front), second);
        // A browser that starts has that one page.
        engine.pages = vec![engine.front];
        session.session = Some("new".into());
        session.target = Some("new-target".into());
        let shared = Arc::clone(&engine.shared);
        // A third page, then back to the one kept: found, and activated.
        let third = engine.new_page("https://three.test/").unwrap();
        session
            .route(requests.try_recv().unwrap(), &shared)
            .unwrap();
        let create = session.next;
        session
            .message(
                &json!({"id": create, "result": {"targetId": "third"}}).to_string(),
                &shared,
            )
            .unwrap();
        let attach = session.next;
        session
            .message(
                &json!({"id": attach, "result": {"sessionId": "third-session"}}).to_string(),
                &shared,
            )
            .unwrap();
        assert_eq!(engine.pages(), vec![second, third]);
        engine.activate_page(second).unwrap();
        session
            .route(requests.try_recv().unwrap(), &shared)
            .unwrap();
        assert_eq!(session.session.as_deref(), Some("new"));
        assert_eq!(PageId(session.front), second);
        let wire = sent(session, read);
        let activated: Vec<&Value> = wire
            .iter()
            .filter(|m| m["method"] == "Target.activateTarget")
            .collect();
        assert_eq!(activated.len(), 1);
        assert_eq!(activated[0]["params"]["targetId"], "new-target");
    }

    #[cfg(unix)]
    #[test]
    fn a_restarted_browser_goes_back_and_forward_through_the_old_history() {
        let (engine, mut session, output, _requests) = pending_session();
        let shared = &engine.shared;
        let older = vec!["https://a.test/".to_string(), "https://b.test/".to_string()];
        session
            .apply(Request::Inherit(older, vec!["https://d.test/".into()]))
            .unwrap();
        session
            .apply(Request::Open("https://c.test/".into()))
            .unwrap();
        let history = |session: &mut Session, url: &str| {
            session.history().unwrap();
            let id = session.next;
            let answer = json!({"id": id, "result": {"currentIndex": 0,
                                "entries": [{"id": 7, "url": url, "title": ""}]}});
            receive(session, shared, answer).unwrap();
        };
        let navigated = |session: &mut Session, url: &str| {
            let event = json!({"sessionId": "ours", "method": "Page.frameNavigated",
                               "params": {"frame": {"id": "main", "url": url}}});
            receive(session, shared, event).unwrap();
        };
        navigated(&mut session, "https://c.test/");
        history(&mut session, "https://c.test/");
        let state = engine.state();
        assert!(state.can_go_back && state.can_go_forward, "{state:?}");
        assert_eq!(
            lock(shared).kept,
            (
                ["a", "b", "c", "d"]
                    .map(|h| format!("https://{h}.test/"))
                    .to_vec(),
                2
            )
        );
        // Back, past Chrome's first entry: to b, and Chrome forgets c once
        // b lands.
        session.apply(Request::Back).unwrap();
        navigated(&mut session, "https://b.test/");
        history(&mut session, "https://b.test/");
        assert_eq!(
            lock(shared).kept,
            (
                ["a", "b", "c", "d"]
                    .map(|h| format!("https://{h}.test/"))
                    .to_vec(),
                1
            )
        );
        // Forward, to c again.
        session.apply(Request::Forward).unwrap();
        let wire = sent(session, output);
        let navigations: Vec<_> = wire
            .iter()
            .filter(|m| m["method"] == "Page.navigate")
            .map(|m| m["params"]["url"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(
            navigations,
            ["https://c.test/", "https://b.test/", "https://c.test/"]
        );
        // Once the reopened page landed, and once b did.
        let resets = wire
            .iter()
            .filter(|m| m["method"] == "Page.resetNavigationHistory")
            .count();
        assert_eq!(resets, 2);
    }

    /// A stand-in browser that never says a word on DevTools.
    #[cfg(unix)]
    fn silent_browser() -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = std::env::temp_dir().join(format!("rich-embed-silent-{}", std::process::id()));
        std::fs::write(&path, "#!/bin/sh\nexec sleep 600\n").unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_browser_that_opens_no_page_in_time_is_ended() {
        let _starts = STARTS.lock().unwrap_or_else(|e| e.into_inner());
        let binary = silent_browser();
        let mut engine = ChromeEngine::new().binary(&binary);
        engine.start_timeout = Duration::from_millis(300);
        engine.resize(20, 10).unwrap();
        let pid = lock(&engine.shared).child.as_ref().map(Child::id).unwrap();
        let start = Instant::now();
        while !engine.ended() && start.elapsed() < Duration::from_secs(10) {
            thread::sleep(Duration::from_millis(20));
        }
        assert!(engine.ended(), "the engine is still waiting");
        let error = engine.state().error.unwrap();
        assert!(error.contains("did not open a page in time"), "{error}");
        // Ended and reaped: no process of that id is left, not even a
        // zombie.
        assert!(
            !Path::new(&format!("/proc/{pid}")).exists(),
            "the browser {pid} is still running"
        );
        // A request other than a navigation fails; a navigation starts
        // another browser.
        assert!(engine.input(WebInput::Paste("x".into())).is_err());
        engine.open("about:blank").unwrap();
        assert!(!engine.ended());
        let again = lock(&engine.shared).child.as_ref().map(Child::id).unwrap();
        assert_ne!(again, pid);
        drop(engine);
        assert!(!Path::new(&format!("/proc/{again}")).exists());
        std::fs::remove_file(binary).ok();
    }

    #[test]
    fn a_missing_browser_is_an_error_not_a_hang() {
        let _starts = STARTS.lock().unwrap_or_else(|e| e.into_inner());
        let mut engine = ChromeEngine::new().binary("/nonexistent/chrome-for-a-test");
        assert!(engine.resize(80, 24).is_err());
    }
}
