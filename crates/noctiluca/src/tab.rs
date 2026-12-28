//! A tab: an [`Engine`] on a thread of its own, which keeps the page model
//! up to date and runs actions with their guards.
//!
//! - **Reading again**: the isolated world's ping (an
//!   [`EngineEvent::Changed`]) starts a [`DEBOUNCE`]; more pings within it
//!   fold into one new snapshot. A navigation, the end of a load and an
//!   action of ours read again at once. So a page that changes every frame
//!   costs one snapshot per debounce, not one per frame.
//! - **Guarded actions**: an action carries its [`Binding`]. Before it
//!   runs, the tab takes a fresh snapshot and checks the document, the node
//!   and its meaning revision ([`Page::check`]); a disabled control, and a
//!   value the page changed under a draft (a commit's base), refuse it.
//!   Nothing is sent to the page then.
//! - **Live logs**: a page's live logs (`role=log`, `aria-live`, a scroll
//!   box it appends to) are followed through the live ping
//!   ([`EngineEvent::Live`]): only their new and changed entries are read
//!   ([`Engine::read_live`]), never the whole page, and the page is
//!   published again with them.
//! - **Pictures**: each image's bytes are read after its page is
//!   published, so text never waits for pictures: the original file the
//!   page loaded (`Page.getResourceContent`, or a `data:` address's own
//!   bytes), else a still of Chrome's pixels. A decoder thread makes them
//!   [`Picture`]s (an animated GIF keeps its frames), and the page is
//!   published again with them. The files are read while the page is
//!   changing too (a page that never rests would get none otherwise);
//!   Chrome's pixels are taken only of a model nothing outdates, the
//!   boxes of one band of the page cut from one capture
//!   ([`SHOT_BAND`]).
//! - **Frames**: while a video plays in a region the view shows, the
//!   screencast runs and each playing region's frames are cut from it
//!   ([`crate::video`]), at most thirty a second, or as the app's pacing
//!   asks ([`Command::Regions`]), each when its slot comes, at the scale
//!   the regions are drawn in. A video's still is its poster.
//! - **Live regions**: a drawing the page changes is drawn again. An
//!   inline `<svg>`'s still is kept by its content's revision
//!   ([`Media::revision`](crate::model::Media::revision)), so a reading
//!   that sees it changed captures it again; already accepted SVG pixels
//!   remain visible while the same drawing's new revision decodes. Late
//!   old-revision completions cannot supply that fallback. A `<canvas>` changes
//!   no DOM: while the view shows it, it is captured at a low rate ([`CANVAS_POLL`], [`CANVAS_IDLE`]
//!   once it holds still), and each capture that changed goes out as a
//!   frame, paced within the byte budget as a video's are. At most
//!   [`MAX_LIVE_CANVASES`] are watched at once, nearest the view; one
//!   that changes at every capture for [`CANVAS_BUSY`] and is bigger than
//!   a quarter of the viewport is cut from the screencast, as a playing
//!   video is. Off screen, or frozen, none is captured.
//! - **Failed navigations**: Chrome shows its own error page at
//!   [`ERROR_PAGE`]'s address. The tab keeps the address that was asked
//!   for in the page and its state instead, and puts a notice over
//!   Chrome's text saying what failed, where, and how to try again
//!   ([`ERROR_NOTICE`] is its node).

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use rich_embed::PageState;

use crate::engine::{
    Engine, EngineEvent, Format, HistoryStep, MediaOp, Metrics, NodeId, PageAction, PageReader,
    Playback, Rect, TabId,
};
use crate::model::{
    Binding, Block, BlockKind, Control, Entry, Media, MediaKind, Page, Revisions, Role, Run,
    SourcePage, build_source_with, build_with, live_runs,
};
use crate::video::{Frames, Region, VideoFrame};
use rich_intuituive::Picture;

/// How long after the first change ping the page is read again.
pub const DEBOUNCE: Duration = Duration::from_millis(100);
/// How long after a new document's reading it is read again, to see
/// whether its layout has settled (web fonts, a sticky header put in
/// place, a script's rendering move boxes without changing the DOM).
pub const SETTLE_STEP: Duration = Duration::from_millis(250);
/// How long a new document is watched for its layout to settle.
pub const SETTLE_MAX: Duration = Duration::from_secs(3);
/// How long a new document is watched at least: a quiet step sooner does
/// not settle it, since a script's first move can come after one.
pub const SETTLE_MIN: Duration = Duration::from_secs(1);
/// A reading the page pinged for waits this many times the last
/// reading's cost after it ended, so pinged readings take at most a
/// quarter of the tab's time however large the page is (a large page's
/// snapshot costs hundreds of milliseconds), up to a cost of two thirds
/// of a second ([`READ_GAP_MAX`]). A reading for an action of ours, a
/// navigation or a load never waits.
pub const READ_DUTY: u32 = 3;
/// While the screencast runs for a video, a reading the page pinged for
/// waits at least this long after the last: a player's clock and progress
/// bar change the page several times a second.
pub const READ_WHILE_PLAYING: Duration = Duration::from_secs(1);

/// The longest a reading the page pinged for waits for the cost of the
/// one before it: a reading taken while the page loads costs seconds
/// (the browser is busy, not the page large), and what the page shows
/// next (its video) would wait three times that.
pub const READ_GAP_MAX: Duration = Duration::from_secs(2);

/// How long after a reading that cost `cost` a reading the page pinged
/// for may run: [`DEBOUNCE`], [`READ_DUTY`] times the cost up to
/// [`READ_GAP_MAX`], and [`READ_WHILE_PLAYING`] while a video plays,
/// whichever is longest.
pub fn ping_read_gap(cost: Duration, playing: bool) -> Duration {
    let gap = DEBOUNCE.max((cost * READ_DUTY).min(READ_GAP_MAX));
    if playing {
        gap.max(READ_WHILE_PLAYING)
    } else {
        gap
    }
}

/// How often the tab looks for the page the reader's thread read, while
/// one is out.
const READ_POLL: Duration = Duration::from_millis(5);
/// How often the tab looks at its engine when nothing happens.
const TICK: Duration = Duration::from_millis(25);
/// How long an action waits for a reading the engine refuses for a moment
/// (the viewport's metrics being applied), and how often it tries again.
const ACTION_READ_WAIT: Duration = Duration::from_secs(1);
const ACTION_READ_RETRY: Duration = Duration::from_millis(25);
/// At most this many stills are started in one turn of the tab, and at
/// most this many are out at the decoder at once.
const STILLS_PER_READ: usize = 8;
/// A turn with no video cast starts no still after this long on stills,
/// so keys and scrolls wait no longer than this for them.
const STILLS_TURN_IDLE: Duration = Duration::from_millis(400);
/// While a video is cast, a turn of the tab starts no still after this
/// long on stills: about a frame's slot.
const STILLS_TURN: Duration = Duration::from_millis(40);
/// How often a playing video's or audio's time is read again.
const PLAYBACK: Duration = Duration::from_millis(500);
/// How long without a screencast frame before playing regions are
/// captured on their own.
const QUIET: Duration = Duration::from_millis(400);
/// How long a region playing on screen goes without a frame before the
/// screencast is started again, of the whole viewport: a page that keeps
/// laying itself out can leave a cast with no frames (#890).
const STALL: Duration = Duration::from_secs(2);
/// After a stall, the viewport is cast this long before a region's area
/// is tried again.
const STALL_HOLD: Duration = Duration::from_secs(5);
/// How often the tab looks for the browser's next frame while one is due
/// and has not come.
const FRAME_POLL: Duration = Duration::from_millis(3);
/// The pixel view's frames are looked for this often (30 a second at
/// most; the app's byte budget drops what the terminal cannot take).
const SCREEN_EVERY: Duration = Duration::from_millis(33);
/// A live canvas on screen is captured this often while it changes, or
/// as the app's pacing asks when that is slower.
pub const CANVAS_POLL: Duration = Duration::from_millis(500);
/// A live canvas that held still for [`CANVAS_QUIET`] captures in a row
/// is captured this often, until it changes again.
pub const CANVAS_IDLE: Duration = Duration::from_secs(2);
/// How many unchanged captures in a row slow a canvas to [`CANVAS_IDLE`].
pub const CANVAS_QUIET: u32 = 10;
/// A canvas that changed at every capture this long, and is bigger than a
/// quarter of the viewport, is cut from the screencast, as a playing video
/// is, rather than captured on its own.
pub const CANVAS_BUSY: Duration = Duration::from_secs(2);
/// At most this many canvases are live at once: those the view shows,
/// nearest Chrome's view (a page of animated adverts costs no more).
pub const MAX_LIVE_CANVASES: usize = 4;

/// How long one turn of the tab may spend starting stills: while a video
/// is cast ([`STILLS_TURN`]) and while none is ([`STILLS_TURN_IDLE`]).
/// `None` is no limit. A turn always starts one still, whatever the
/// time, so stills arrive however slow the machine or the browser is; a
/// test sets the times (none, or no limit) so that what a turn starts
/// does not depend on the clock.
#[derive(Clone, Copy, Debug)]
struct StillsTurn {
    cast: Option<Duration>,
    idle: Option<Duration>,
}

impl Default for StillsTurn {
    fn default() -> StillsTurn {
        StillsTurn {
            cast: Some(STILLS_TURN),
            idle: Some(STILLS_TURN_IDLE),
        }
    }
}

/// What an action does to its control.
#[derive(Clone, Debug, PartialEq)]
pub enum Intent {
    /// Click it: a button, a link, a check box, a radio.
    Click,
    /// Give it the page's focus.
    Focus,
    /// Replace a field's value. `base` is the value the edit started from;
    /// if the page's value is no longer that, the commit is a conflict.
    SetValue {
        /// The new value.
        value: String,
        /// The value the edit started from, if known.
        base: Option<String>,
    },
    /// Choose an option, by its key.
    Select {
        /// The option's node.
        option: NodeId,
    },
    /// Set a range input's value.
    SetRange(f64),
}

/// The most tabs whose pages stay loaded, the one in front among them:
/// each is a renderer of its own in the browser.
pub const MAX_LIVE_TABS: usize = 8;

/// What the tab is asked to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Open an address.
    Open(String),
    /// Go back, forward, or reload.
    History(HistoryStep),
    /// An action on a control, guarded by its binding.
    Act {
        /// What the action is on, checked before it runs.
        binding: Binding,
        /// What it does.
        intent: Intent,
    },
    /// Activate the `nth` control (from 0) with this role and accessible
    /// name, looked up now: a site key's target.
    Activate {
        /// The control's role (`button`, `link`).
        role: String,
        /// Its accessible name.
        name: String,
        /// Which of the controls with this role and name, from 0.
        nth: usize,
    },
    /// Scroll the page so this many CSS pixels are above its viewport: a
    /// jump. `f64::MAX` is the bottom.
    Scroll(f64),
    /// Turn the wheel by this many CSS pixels: the page sees the user
    /// scroll, so its lazy loading and infinite feeds go on.
    Wheel(f64),
    /// The reader is near the end of what was read: scroll the page to its
    /// bottom, so an infinite feed loads more. The page is read again on
    /// its change ping, as always.
    LoadMore,
    /// Play, pause, mute or set the volume of the video or audio element
    /// `node` of the document `document`.
    Media {
        /// The document the element is in.
        document: u64,
        /// The element's node.
        node: NodeId,
        /// What to do to it.
        op: MediaOp,
    },
    /// Click the media box `node` (a picture, a canvas, a frame) of the
    /// document `document` at `x`, `y` CSS pixels from its top left
    /// corner ([`PageAction::ClickAt`]).
    ClickAt {
        /// The document the box is in.
        document: u64,
        /// The box's node.
        node: NodeId,
        /// CSS pixels from the box's left edge.
        x: f64,
        /// CSS pixels from the box's top edge.
        y: f64,
    },
    /// Scroll the box `node` of the document `document` sideways by `by`
    /// CSS pixels ([`PageAction::ScrollBox`]): a shelf paged. The page is
    /// read again, as a sideways scroll changes no DOM.
    ScrollBox {
        /// The document the box is in.
        document: u64,
        /// The box's node.
        node: NodeId,
        /// CSS pixels to scroll it by; negative scrolls left.
        by: f64,
    },
    /// The view is now this many columns and rows.
    Resize(u16, u16),
    /// Read the page again now.
    Refresh,
    /// Show tab `tab` (the app's id for it), which is at `url`; `from` is
    /// the tab in front until now. A tab whose page is loaded comes back
    /// as it was left; one that has none (new, restored from a session,
    /// or suspended) gets a page of its own at `url`. The page that was
    /// in front stays loaded behind it.
    TabShow {
        /// The tab in front until now.
        from: u64,
        /// The tab to show.
        tab: u64,
        /// Its address, for a tab with no page.
        url: String,
    },
    /// Tab `tab` was closed: its page, if it has one in the background,
    /// ends.
    TabClose(u64),
    /// The pixel view (#818) is shown, or left: while it is, the
    /// screencast runs at full scale and every frame comes as an
    /// [`Update::Screen`] (the video regions get none, as none are drawn).
    Pixels(bool),
    /// Theatre mode: the pixel view shows only this box of the document
    /// (a video's), which then fills the page area; `None` leaves it.
    Theatre(Option<Rect>),
    /// The pixel view's frames as this fraction of the viewport's size: 1
    /// for a graphics protocol; a half for block characters, which show
    /// four pixels a cell across.
    PixelScale(f64),
    /// Paint the page in this many device pixels a CSS pixel: the
    /// terminal's cell is that much wider than the page's
    /// ([`crate::cdp::CELL`]), so its pictures and the pixel view are
    /// drawn in the terminal's own pixels, not stretched to them.
    Density(f64),
    /// Find this text in the page as the browser laid it out, for the
    /// pixel view: answered with [`Update::Found`].
    FindText(String),
    /// A left click at `x`, `y` CSS pixels of the viewport
    /// ([`PageAction::ClickPoint`]): the pixel view's pointer.
    Point {
        /// CSS pixels from the viewport's left edge.
        x: f64,
        /// CSS pixels from the viewport's top edge.
        y: f64,
    },
    /// A key pressed in the page ([`PageAction::Key`]).
    Key(rich_intuituive::interact::Key),
    /// Text typed into what has the page's focus
    /// ([`PageAction::InsertText`]).
    Type(String),
    /// The pictures the view shows, or will a screen further down, that
    /// have none yet (`<img>`s with no pixels, or one flat colour): the
    /// browser is shown their places, so a page that loads a picture only
    /// near the browser's viewport loads them ([`Engine::peek`]). Empty
    /// when every picture in view has its pixels, and always while
    /// pictures are off.
    Pictures(Vec<NodeId>),
    /// The media regions the view shows now, how long the app's pacing
    /// wants between two frames of each (none: [`crate::video::MAX_FPS`]),
    /// and the screencast's scale: the fraction of the page's pixels the
    /// regions are drawn in (character art needs two pixels a cell).
    Regions {
        /// The media regions the view shows.
        on_screen: Vec<NodeId>,
        /// How long the pacing wants between two frames of each.
        intervals: Vec<(NodeId, Duration)>,
        /// The screencast's scale, from 0 to 1.
        scale: f64,
    },
}

/// Why an action did not run, or failed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The target went, changed meaning, or the document changed.
    Stale(String),
    /// The control is disabled, read-only, or not on the page.
    Unavailable(String),
    /// The page changed the value under the edit: this is its value now.
    Conflict {
        /// The page's value.
        remote: String,
    },
    /// The page or the engine refused it.
    Failed(String),
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Refusal::Stale(why) | Refusal::Unavailable(why) | Refusal::Failed(why) => {
                f.write_str(why)
            }
            Refusal::Conflict { remote } => write!(
                f,
                "Edit conflict: the page changed this value to {:?}. Reload it before applying.",
                crate::clean::truncate(remote, 60)
            ),
        }
    }
}

/// What the tab tells its owner.
#[derive(Clone, Debug)]
pub enum Update {
    /// A new reading of the page.
    Page(Arc<Page>),
    /// The address, title, loading state or history moved.
    State(PageState),
    /// The command with this id finished.
    Done(u64, Result<(), Refusal>),
    /// The tabs whose pages are loaded (the app's ids), the one in front
    /// last: every other tab is an address, opened again when shown.
    Tabs(Vec<u64>),
    /// Where the page is scrolled and how tall it is, read after a scroll.
    Metrics(Metrics),
    /// A download began, and waits in the quarantine.
    Download {
        /// The download's id.
        guid: String,
        /// The name the page gave the file.
        name: String,
        /// Where it comes from.
        url: String,
    },
    /// A download finished.
    DownloadDone {
        /// The download's id.
        guid: String,
        /// Where the file was saved, in the quarantine.
        path: String,
    },
    /// What the page asked for outside itself and did not get (a script
    /// dialog, a window), as the status bar says it: plain text.
    Notice(String),
    /// A new frame of a playing region.
    Frame(Arc<VideoFrame>),
    /// The region stopped moving: paused, ended, gone or off screen.
    Still(NodeId),
    /// Where the text asked for with [`Command::FindText`] is, as the
    /// browser laid it out. Not sent when the engine cannot say.
    Found {
        /// The text asked for.
        query: String,
        /// Each place's box in the document, and the words there.
        places: Vec<(Rect, String)>,
    },
    /// A frame of the whole viewport, for the pixel view.
    Screen(Arc<rich_embed::ScreencastFrame>),
    /// The about page was asked for ([`crate::about::ADDRESS`]): the
    /// browser's answers to `canPlayType` for each of
    /// [`crate::about::CODECS`], in order, and its name and version.
    About {
        /// The browser's answer for each codec, in order.
        answers: Vec<String>,
        /// The browser's name and version.
        product: String,
    },
}

/// The most characters of a dialog's text, or of a window's address, in
/// an [`Update::Notice`].
const NOTICE_TEXT: usize = 100;

/// What is said of a script dialog that was dismissed.
fn dialog_notice(kind: &str, text: &str, front: bool) -> String {
    let who = if front {
        "The page"
    } else {
        "A page in the background"
    };
    let text = crate::clean::clean(text);
    let text = if text.is_empty() {
        "(nothing)".to_string()
    } else {
        format!(
            "\u{201c}{}\u{201d}",
            crate::clean::truncate(&text, NOTICE_TEXT)
        )
    };
    match kind {
        "alert" => format!("{who} says: {text}"),
        _ => format!("{who} asks (dismissed): {text}"),
    }
}

/// What is said of a window that was not opened.
fn window_notice(url: &str) -> String {
    let url = crate::clean::clean(url);
    if url.is_empty() {
        return "The page tried to open a window: not opened".into();
    }
    format!(
        "The page tried to open a window: not opened · {}",
        crate::clean::truncate(&url, NOTICE_TEXT)
    )
}

/// The owner's end of a tab.
#[derive(Clone, Debug)]
pub struct Tab {
    commands: Sender<(u64, Command)>,
    next: Arc<std::sync::atomic::AtomicU64>,
}

/// A tab's thread, as [`stop_all`] stops it: a flag it reads, and a
/// channel that closes when the thread has ended and its engine is gone.
struct Running {
    stop: Arc<AtomicBool>,
    ended: Receiver<()>,
}

/// Every tab spawned and not yet stopped. A tab whose thread has ended is
/// pruned when the next one is spawned, so the list holds live tabs only.
static RUNNING: Mutex<Vec<Running>> = Mutex::new(Vec::new());

/// Drop the entries whose thread has ended: their channel is closed.
fn prune(running: &mut Vec<Running>) {
    running.retain(|r| !matches!(r.ended.try_recv(), Err(TryRecvError::Disconnected)));
}

/// Stop every tab's thread and wait, up to `timeout` in all, until each
/// has ended. Ending drops its engine: a browser it started stops, and its
/// temporary profile is removed. The thread does not wait for its owner to
/// let go of the [`Tab`], since an app's state may live until the process
/// exits, when no thread's `Drop` runs. Call it before the process exits,
/// on every way out.
pub fn stop_all(timeout: Duration) {
    let all = std::mem::take(&mut *RUNNING.lock().unwrap_or_else(|e| e.into_inner()));
    for running in &all {
        running.stop.store(true, Ordering::SeqCst);
    }
    let deadline = Instant::now() + timeout;
    for running in all {
        let left = deadline.saturating_duration_since(Instant::now());
        // A message never comes: the channel closes when the thread ends.
        let _ = running.ended.recv_timeout(left);
    }
}

impl Tab {
    /// Run `engine` on a thread of its own. `update` is called on that
    /// thread with each [`Update`]. The thread ends, dropping the engine,
    /// when every [`Tab`] is dropped or [`stop_all`] is called.
    pub fn spawn(engine: Box<dyn Engine>, update: impl Fn(Update) + Send + 'static) -> Tab {
        Self::spawn_with_source(engine, move |event, _| update(event))
    }

    /// Run the same worker, retaining source relationships. Every Page update
    /// carries Some whose page is the exact same Arc; other updates carry None.
    pub fn spawn_with_source(
        engine: Box<dyn Engine>,
        update: impl Fn(Update, Option<SourcePage>) + Send + 'static,
    ) -> Tab {
        Self::spawn_turned(engine, StillsTurn::default(), update)
    }

    /// [`spawn`](Self::spawn), with `cast` as a turn's time for stills
    /// while a video is cast instead of [`STILLS_TURN`]: for the live
    /// tests, which give it zero so a turn starts one still whatever the
    /// machine's speed.
    #[doc(hidden)]
    pub fn spawn_with_stills_time(
        engine: Box<dyn Engine>,
        cast: Duration,
        update: impl Fn(Update) + Send + 'static,
    ) -> Tab {
        let turn = StillsTurn {
            cast: Some(cast),
            ..StillsTurn::default()
        };
        Self::spawn_turned(engine, turn, move |event, _| update(event))
    }

    fn spawn_turned(
        engine: Box<dyn Engine>,
        turn: StillsTurn,
        update: impl Fn(Update, Option<SourcePage>) + Send + 'static,
    ) -> Tab {
        let (commands, receive) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (ended, done) = mpsc::channel::<()>();
        {
            let mut running = RUNNING.lock().unwrap_or_else(|e| e.into_inner());
            prune(&mut running);
            running.push(Running {
                stop: stop.clone(),
                ended: done,
            });
        }
        thread::spawn(move || {
            // Dropped last, after the engine, even when the thread panics.
            let _ended = ended;
            run_with_source(
                engine,
                receive,
                &stop,
                &|event| update(event, None),
                Some(&update),
                turn,
            );
        });
        Tab {
            commands,
            next: Arc::default(),
        }
    }

    /// Send `command`; its id comes back in [`Update::Done`].
    pub fn send(&self, command: Command) -> u64 {
        let id = self.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let _ = self.commands.send((id, command));
        id
    }
}

/// Whether a refusal comes from `control` as it is: disabled, read-only,
/// or a value the page moved under an edit.
fn guard(control: &Control, intent: &Intent) -> Result<(), Refusal> {
    if control.disabled {
        return Err(Refusal::Unavailable(format!(
            "{} is disabled.",
            describe(control)
        )));
    }
    match intent {
        Intent::SetValue { base, .. } => {
            if control.readonly {
                return Err(Refusal::Unavailable(format!(
                    "{} is read-only.",
                    describe(control)
                )));
            }
            // A password's value is never read, so it cannot be checked:
            // it is replaced as typed.
            if let (Some(base), Some(now)) = (base, &control.value)
                && base != now
            {
                return Err(Refusal::Conflict {
                    remote: now.clone(),
                });
            }
        }
        Intent::Select { option } => {
            let choice = control
                .options
                .iter()
                .find(|o| o.key == *option)
                .ok_or_else(|| Refusal::Stale("Unknown or stale option key.".into()))?;
            if choice.disabled {
                return Err(Refusal::Unavailable("That option is disabled.".into()));
            }
        }
        _ => {}
    }
    Ok(())
}

/// A control as a reason says it: `The "Send" button`.
pub fn describe(control: &Control) -> String {
    let role = match control.role {
        Role::Password => "password field",
        Role::TextBox | Role::SearchBox => "field",
        Role::CheckBox => "check box",
        Role::ComboBox => "select",
        ref other => other.name(),
    };
    if control.name.is_empty() {
        format!("This {role}")
    } else {
        format!("The {:?} {role}", crate::clean::truncate(&control.name, 40))
    }
}

/// The page action for an intent on `control`.
fn action(control: &Control, intent: &Intent) -> PageAction {
    match intent {
        Intent::Click => PageAction::Click(control.node),
        Intent::Focus => PageAction::Focus(control.node),
        Intent::SetValue { value, .. } => PageAction::SetValue {
            node: control.node,
            value: value.clone(),
        },
        Intent::Select { option } => PageAction::SelectOption {
            select: control.node,
            option: *option,
        },
        Intent::SetRange(value) => PageAction::SetRange {
            node: control.node,
            value: *value,
        },
    }
}

struct Worker<'a> {
    engine: Box<dyn Engine>,
    update: &'a dyn Fn(Update),
    source_update: Option<&'a dyn Fn(Update, Option<SourcePage>)>,
    source: Option<SourcePage>,
    revisions: Revisions,
    page: Option<Arc<Page>>,
    state: PageState,
    /// When the first change ping since the last reading came.
    dirty: Option<Instant>,
    /// When the last reading ended and what it cost: a pinged reading
    /// waits [`ping_read_gap`] after it.
    last_read: Option<(Instant, Duration)>,
    /// The last reading was refused (a navigation swapping the page's
    /// process): no frame is cut with the old model until one succeeds.
    refused: bool,
    stills: HashMap<StillKey, Arc<[u8]>>,
    /// The pictures decoded from the stills.
    pictures: HashMap<StillKey, Picture>,
    /// Stills to decode, to the decoder thread.
    decode: Sender<Job>,
    /// Pictures decoded, from the decoder thread.
    decoded: Receiver<StillCompletion>,
    /// Bounded to live keys; transport IDs remain until stale jobs complete.
    recovery: HashMap<StillKey, StillRecovery>,
    /// Already accepted SVG pixels, with their original owner, during revisions.
    svg_accepted: HashMap<NodeId, AcceptedSvg>,
    outstanding: HashSet<u64>,
    next_attempt: u64,
    /// The small pictures in lines, decoded by source, and those asked for.
    inline: HashMap<String, Picture>,
    inline_asked: HashSet<String>,
    inline_loader: Option<crate::inline_resources::InlineResources>,
    decode_inline: ToDecode<(u64, String)>,
    decoded_inline: Receiver<((u64, String), Picture)>,
    /// Where Chrome's view was last seen: images near it are captured
    /// first.
    metrics: Option<Metrics>,
    frames: Frames,
    /// The regions the view shows, and the pacing's intervals.
    on_screen: HashSet<NodeId>,
    intervals: HashMap<NodeId, Duration>,
    /// When the last screencast frame came.
    last_frame: Option<Instant>,
    /// A frame was due and the browser had none yet: look again soon.
    starved: bool,
    /// The screencast's scale the app asks for, and the one the engine
    /// was last given.
    scale: f64,
    scale_given: f64,
    /// The part of the document the engine was last asked to screencast
    /// (`None`: the viewport), and Chrome's viewport's width in CSS pixels
    /// (from the pane's size).
    area_given: Option<Rect>,
    view_width: Option<f64>,
    /// When Chrome's view was last looked at while only an area is cast:
    /// a page that scrolls itself moves its viewport off the area.
    view_at: Option<Instant>,
    /// A paused region's time when its frame was last taken: a seek while
    /// paused takes one more.
    shown_time: HashMap<NodeId, f64>,
    /// Each live log's entries as read, by log and entry key.
    live: HashMap<NodeId, HashMap<u64, Vec<Run>>>,
    /// The scroll boxes the page appends to, as the engine last said.
    appended: HashSet<NodeId>,
    /// A new document whose layout may still move: when to read it
    /// again, when to stop looking, and its last layout's key.
    settle: Option<(Instant, Instant, u64)>,
    /// Pictures are still waiting for their stills: more were ready than
    /// one batch takes, or Chrome's view moved. The next tick takes the
    /// next batch, with no new reading.
    stills_pending: bool,
    /// Some of the stills that wait are read from the files the page
    /// loaded: those are started while the page is changing too.
    originals_pending: bool,
    /// The `<img>`s whose put-off fetch was asked for, so each is asked
    /// once ([`Engine::wake_image`]).
    woken: HashSet<NodeId>,
    /// When Chrome's pixels were last taken outside its viewport.
    shot_outside: Option<Instant>,
    /// The readings finished, counted.
    readings: u64,
    /// Where Chrome's scroll was last seen before a still's capture, and
    /// since when it has been there.
    scroll_seen: Option<(f64, Instant)>,
    /// When the page was last sent a scroll of ours.
    scrolled_at: Option<Instant>,
    /// The pictures in view with none yet, and the browser's looks at them.
    peek: Peeks,
    /// How long a turn may spend starting stills.
    turn: StillsTurn,
    /// The pixel view's frames as a fraction of the viewport's size.
    pixel_scale: f64,
    /// Theatre mode's box of the document, while it is on.
    theatre: Option<Rect>,
    /// The pixel view's last frame of the document open now.
    screen_last: Option<Arc<rich_embed::ScreencastFrame>>,
    /// The pixel view is shown: the whole viewport's frames go to the
    /// app, and whether the screencast was started for it.
    pixels: bool,
    pixels_cast: bool,
    /// When the pixel view's last frame was looked for.
    screen_at: Option<Instant>,
    /// The canvases watched as live regions, by node.
    canvases: HashMap<NodeId, Watch>,
    /// The address last opened, until a page other than Chrome's error
    /// page is read: what the address bar keeps when it fails.
    asked: Option<String>,
    /// The tabs with a page of their own in the browser: the app's id and
    /// the engine's, the one in front last, the one longest in the
    /// background first.
    tab_pages: Vec<(u64, u64)>,
    /// When the screencast last started, and the viewport-only hold after
    /// a stall.
    cast: CastWatch,
    /// Readings on the reader's thread.
    aside: Aside,
}

/// The pictures the view shows that have none yet, and the looks the
/// browser was given at them ([`Worker::peek_pictures`]).
#[derive(Debug, Default)]
struct Peeks {
    /// The pictures the view shows, or is about to, that have none yet,
    /// as the app last said ([`Command::Pictures`]).
    wanted: HashSet<NodeId>,
    /// How many times the browser was shown each picture's place, and
    /// when last.
    tried: HashMap<NodeId, (u8, Instant)>,
    /// No peek before this: the view rests first, and two peeks are a
    /// moment apart.
    rest: Option<Instant>,
    /// Where the browser's scroll was when a peek was last considered.
    steady: Option<f64>,
}

/// The most times the browser is shown one picture's place: a picture
/// that has none after these is left as it is (its box, or its name).
const PEEKS: u8 = 2;
/// How long the view rests before the browser is shown a place, and how
/// long after one peek the next comes.
const PEEK_REST: Duration = Duration::from_millis(300);
/// How long after a picture's place was shown it is shown again, when it
/// still has no picture: the page may not have been watching yet.
const PEEK_AGAIN: Duration = Duration::from_secs(3);
/// At most this many pictures are asked about (two calls each) for one
/// peek.
const PEEK_CHECKS: usize = 8;

/// The screencast's watch for stalls ([`STALL`]).
#[derive(Clone, Copy, Debug, Default)]
struct CastWatch {
    since: Option<Instant>,
    viewport_until: Option<Instant>,
}

/// A canvas watched while the view shows it.
#[derive(Clone, Copy, Debug, Default)]
struct Watch {
    /// Its pixels' hash at the last capture.
    hash: Option<u64>,
    /// When it is captured next.
    due: Option<Instant>,
    /// Captures in a row that found it unchanged.
    unchanged: u32,
    /// Since when every capture found it changed.
    changing_since: Option<Instant>,
    /// It changes at every capture and is big: the screencast cuts it.
    busy: bool,
    /// It was sent frames since it last stopped.
    moving: bool,
}

/// The page built from a snapshot: its model, and the source's model too
/// when `source` (the tab's owner keeps source relationships).
fn build_read(
    snapshot: &crate::engine::PageSnapshot,
    revisions: &mut Revisions,
    appended: &HashSet<NodeId>,
    source: bool,
) -> (Page, Option<SourcePage>) {
    let source = source.then(|| build_source_with(snapshot, revisions, appended));
    let page = match &source {
        Some(source) => source.page().as_ref().clone(),
        None => build_with(snapshot, revisions, appended),
    };
    (page, source)
}

/// Readings on the reader's thread ([`Worker::read_aside`]): its thread,
/// whether the engine has none, the reading out there, whether a playback
/// read is out, whether the reader reads no playback, and the turn of a
/// look at a video that has not started.
#[derive(Default)]
struct Aside {
    reader: Option<ReaderThread>,
    none: bool,
    out: Option<Out>,
    playback_out: bool,
    no_playback: bool,
    /// The last look at a video that waits to start was skipped: every
    /// other one is ([`Worker::follow_playback`]).
    skipped_waiting: bool,
    /// The reading out there was begun on a page that has since left the
    /// front: it is not used, whatever the engine says of it.
    left: bool,
    /// Another page came in front: the next reading is another document,
    /// whatever its address and its root node are.
    another: bool,
}

/// A reading out on the reader's thread: when it began, and the change
/// ping it answers (given back if it fails).
struct Out {
    began: Instant,
    dirty: Option<Instant>,
}

/// What the tab asks of the reader's thread.
enum Ask {
    /// A reading: its number from [`Engine::begin_read`], the model's
    /// revisions (lent while it builds), the scroll boxes the page appends
    /// to, and whether to build the source's model too.
    Read {
        ticket: u64,
        revisions: Revisions,
        appended: HashSet<NodeId>,
        source: bool,
    },
    /// The playback of these media elements.
    Playback(Vec<NodeId>),
}

/// What the reader's thread answers.
enum Answer {
    /// A reading: the revisions back, and the page built, `None` when the
    /// snapshot failed.
    Read {
        ticket: u64,
        revisions: Revisions,
        read: Option<Box<Built>>,
    },
    /// Each element's playback; `None` when the reader reads none.
    Playback(Option<Vec<(NodeId, Option<Playback>)>>),
}

/// A page the reader's thread built, with what its reading cost, and its
/// media's playback when the reader reads it.
struct Built {
    page: Page,
    source: Option<SourcePage>,
    snapshot_ms: f64,
    build_ms: f64,
    playback: Option<Vec<(NodeId, Option<Playback>)>>,
}

/// Each of `nodes`' playback through `reader`; `None` when it reads none.
fn read_playback(
    reader: &mut dyn PageReader,
    nodes: &[NodeId],
) -> Option<Vec<(NodeId, Option<Playback>)>> {
    let mut all = Vec::new();
    for &node in nodes {
        let answer = reader.playback(node);
        if answer
            .as_ref()
            .is_err_and(|e| e.kind() == std::io::ErrorKind::Unsupported)
        {
            return None;
        }
        all.push((node, answer.ok()));
    }
    Some(all)
}

/// The media elements whose playback a reading reads.
fn media_nodes(page: &Page) -> Vec<NodeId> {
    page.media
        .iter()
        .filter(|m| matches!(m.kind, MediaKind::Video | MediaKind::Audio))
        .map(|m| m.node)
        .collect()
}

/// Each media element of `page` gets its playback from `read` (`None`
/// where it was not read), as [`Worker::probe`] reads it.
fn set_playback(page: &mut Page, read: &[(NodeId, Option<Playback>)]) {
    for media in &mut page.media {
        if matches!(media.kind, MediaKind::Video | MediaKind::Audio) {
            media.playback = read
                .iter()
                .find(|(node, _)| *node == media.node)
                .and_then(|(_, p)| *p);
        }
    }
}

/// The reader's thread: it takes each asked snapshot through the engine's
/// [`PageReader`] and builds its model, and reads media elements'
/// playback, one ask at a time. It ends when the tab drops its end.
struct ReaderThread {
    asks: Sender<Ask>,
    answers: Receiver<Answer>,
}

impl ReaderThread {
    fn spawn(mut reader: Box<dyn PageReader>) -> ReaderThread {
        let (asks, asked) = mpsc::channel::<Ask>();
        let (done, answers) = mpsc::channel();
        thread::spawn(move || {
            for ask in asked {
                let answer = match ask {
                    Ask::Read {
                        ticket,
                        mut revisions,
                        appended,
                        source,
                    } => {
                        let at = crate::trace::start();
                        let read = reader.snapshot().ok().map(|snapshot| {
                            let snapshot_ms = crate::trace::ms(at);
                            let built = crate::trace::start();
                            let (page, source) =
                                build_read(&snapshot, &mut revisions, &appended, source);
                            let build_ms = crate::trace::ms(built);
                            let playback = read_playback(&mut *reader, &media_nodes(&page));
                            Box::new(Built {
                                page,
                                source,
                                snapshot_ms,
                                build_ms,
                                playback,
                            })
                        });
                        Answer::Read {
                            ticket,
                            revisions,
                            read,
                        }
                    }
                    Ask::Playback(nodes) => Answer::Playback(read_playback(&mut *reader, &nodes)),
                };
                if done.send(answer).is_err() {
                    return;
                }
            }
        });
        ReaderThread { asks, answers }
    }
}

/// The start of the address Chrome gives its own error page, the page it
/// shows when a navigation fails (`chrome-error://chromewebdata/`).
pub const ERROR_PAGE: &str = "chrome-error://";

/// The node of the notice the tab puts over Chrome's error page: no node
/// of the page's (the snapshot's are never negative).
pub const ERROR_NOTICE: NodeId = -1;

/// The error code on Chrome's error page (`ERR_NAME_NOT_RESOLVED`), if
/// its text has one.
fn error_code(page: &Page) -> Option<String> {
    page.blocks.iter().find_map(|block| {
        block.text().split_whitespace().find_map(|word| {
            let word = word.trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != '_');
            let code = word.strip_prefix("ERR_")?;
            (!code.is_empty() && code.chars().all(|c| c.is_ascii_uppercase() || c == '_'))
                .then(|| word.to_string())
        })
    })
}

/// A key of where the page's boxes are: it changes when its layout moves.
fn layout_key(page: &Page) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let rect = |r: &Rect| [r.x, r.y, r.width, r.height].map(|v| v.round() as i64);
    for block in &page.blocks {
        std::hash::Hash::hash(&(block.node, rect(&block.rect)), &mut hasher);
    }
    for media in &page.media {
        std::hash::Hash::hash(&(media.node, rect(&media.rect)), &mut hasher);
    }
    std::hash::Hash::hash(&(page.height.round() as i64), &mut hasher);
    std::hash::Hasher::finish(&hasher)
}

impl Worker<'_> {
    fn poll_events(&mut self, read_now: &mut bool, live_due: &mut bool) {
        for event in self.engine.events() {
            match event {
                EngineEvent::Changed => {
                    self.dirty.get_or_insert_with(Instant::now);
                }
                EngineEvent::Live => *live_due = true,
                EngineEvent::Navigated(_) => {
                    // The frame kept is of the document that was left.
                    self.screen_last = None;
                    *read_now = true;
                }
                EngineEvent::Loaded => *read_now = true,
                EngineEvent::DownloadBegan { guid, name, url } => {
                    (self.update)(Update::Download { guid, name, url })
                }
                EngineEvent::DownloadDone { guid, path } => {
                    (self.update)(Update::DownloadDone { guid, path })
                }
                EngineEvent::Dialog { kind, text, front } => {
                    (self.update)(Update::Notice(dialog_notice(&kind, &text, front)))
                }
                EngineEvent::Window(url) => (self.update)(Update::Notice(window_notice(&url))),
            }
        }
    }

    /// Every Page leaves through this helper, with the exact immutable pair.
    fn publish(&mut self, page: Arc<Page>, source: Option<SourcePage>) -> Arc<Page> {
        let mut source = source
            .or_else(|| self.source.clone())
            .map(|s| s.republish(page.clone()));
        if let (Some(next), Some(previous)) = (&mut source, &self.source) {
            next.reuse_relations(previous);
        }
        let same_source = match (&self.source, &source) {
            (Some(old), Some(new)) => old.same_relations(new),
            (None, None) => true,
            _ => false,
        };
        let changed = self.page.as_deref() != Some(page.as_ref()) || !same_source;
        self.page = Some(page.clone());
        self.source = source.clone();
        if changed {
            if let Some(update) = self.source_update {
                update(Update::Page(page.clone()), source);
            } else {
                (self.update)(Update::Page(page.clone()));
            }
        }
        page
    }

    /// Read the page and publish it; `None` if the engine refused (a
    /// navigation swapping the page's process, say).
    /// A reading for an action the user or a script asked for: the engine
    /// can refuse one for a moment (the viewport's metrics not applied yet,
    /// or the document or viewport changing during the read), so it is
    /// tried again for up to [`ACTION_READ_WAIT`] before the action is
    /// refused as not ready.
    fn read_for_action(&mut self) -> Option<Arc<Page>> {
        let until = Instant::now() + ACTION_READ_WAIT;
        loop {
            if let Some(page) = self.read() {
                return Some(page);
            }
            if Instant::now() >= until {
                return None;
            }
            std::thread::sleep(ACTION_READ_RETRY);
        }
    }

    fn read(&mut self) -> Option<Arc<Page>> {
        // A reading still out on the reader's thread is older than this
        // one: its revisions come back, its page is not used.
        self.settle_aside();
        self.another_document();
        if crate::trace::on() {
            crate::trace::media(r#"{"stage":"model_snapshot_attempt"}"#);
        }
        let at = crate::trace::start();
        let snapshot = self.engine.snapshot(TabId(0)).ok()?;
        let snapshot_ms = crate::trace::ms(at);
        if crate::trace::on() {
            crate::trace::media(r#"{"stage":"model_read"}"#);
        }
        if let Ok(boxes) = self.engine.appended(TabId(0)) {
            self.appended = boxes.into_iter().collect();
        }
        let built = crate::trace::start();
        let (page, source) = build_read(
            &snapshot,
            &mut self.revisions,
            &self.appended,
            self.source_update.is_some(),
        );
        let build_ms = crate::trace::ms(built);
        let page = self.finish_read(page, source, snapshot_ms, build_ms, at, false);
        self.dirty = None;
        Some(page)
    }

    /// Another page came in front since the last reading: the model's
    /// revisions (here, not lent to the reader's thread) forget their
    /// document, so the reading that follows is a new one even when the
    /// two pages have one address and one root node.
    fn another_document(&mut self) {
        if std::mem::take(&mut self.aside.another) {
            self.revisions.forget();
        }
    }

    /// Start a reading on the reader's thread, when the engine has one, so
    /// the tab's thread goes on taking video frames while the browser
    /// reads and the model is built: [`take_aside`](Self::take_aside)
    /// adopts it. `false` when the engine has none (read on this thread).
    /// A reading refused at its start counts as refused.
    fn read_aside(&mut self) -> bool {
        if self.aside.out.is_some() {
            return true;
        }
        if !self.has_reader() {
            return false;
        }
        let now = Instant::now();
        let Ok(ticket) = self.engine.begin_read(TabId(0)) else {
            self.last_read = Some((now, Duration::ZERO));
            self.refused = true;
            // While a reading is refused no video frame runs (#890).
            if crate::trace::on() {
                crate::trace::media(r#"{"stage":"read_refused","why":"begin"}"#);
            }
            return true;
        };
        if let Ok(boxes) = self.engine.appended(TabId(0)) {
            self.appended = boxes.into_iter().collect();
        }
        self.another_document();
        let ask = Ask::Read {
            ticket,
            revisions: std::mem::replace(&mut self.revisions, Revisions::new()),
            appended: self.appended.clone(),
            source: self.source_update.is_some(),
        };
        let reader = self.aside.reader.as_ref().expect("spawned above");
        if let Err(mpsc::SendError(ask)) = reader.asks.send(ask) {
            // Its thread ended: read on this one from now on.
            if let Ask::Read { revisions, .. } = ask {
                self.revisions = revisions;
            }
            self.aside.reader = None;
            self.aside.none = true;
            return false;
        }
        // The reading covers what changed until now; a ping from here on
        // asks for the next.
        self.aside.out = Some(Out {
            began: now,
            dirty: self.dirty.take(),
        });
        true
    }

    /// Adopt the reading the reader's thread finished, if it did: its page
    /// is checked against the engine's capture scope and published.
    /// `Some(true)` for a page published, `Some(false)` for a reading
    /// refused (its scope changed, or its snapshot failed), `None` while
    /// none came back.
    fn take_aside(&mut self) -> Option<bool> {
        let mut adopted = None;
        loop {
            let answer = self.aside.reader.as_ref()?.answers.try_recv();
            match answer {
                Ok(Answer::Read {
                    ticket,
                    revisions,
                    read,
                }) => adopted = Some(self.adopt(ticket, revisions, read)),
                Ok(Answer::Playback(read)) => self.playback_read(read),
                Err(TryRecvError::Empty) => return adopted,
                Err(TryRecvError::Disconnected) => {
                    self.aside.reader = None;
                    self.aside.none = true;
                    self.aside.playback_out = false;
                    self.aside.left = false;
                    let out = self.aside.out.take()?;
                    self.dirty = out.dirty.or(Some(out.began));
                    return Some(false);
                }
            }
        }
    }

    /// The reader's thread, started at the first ask: `false` when the
    /// engine has none (the tab reads on its own thread).
    fn has_reader(&mut self) -> bool {
        if self.aside.reader.is_none() && !self.aside.none {
            match self.engine.reader(TabId(0)) {
                Some(reader) => self.aside.reader = Some(ReaderThread::spawn(reader)),
                None => self.aside.none = true,
            }
        }
        self.aside.reader.is_some()
    }

    /// Ask the reader's thread for `nodes`' playback, as
    /// [`follow_playback`](Self::follow_playback) reads it on this thread.
    /// `false` when it cannot.
    fn probe_aside(&mut self, nodes: Vec<NodeId>) -> bool {
        if self.aside.no_playback || !self.has_reader() {
            return false;
        }
        if self.aside.playback_out {
            return true;
        }
        let sent = self
            .aside
            .reader
            .as_ref()
            .is_some_and(|r| r.asks.send(Ask::Playback(nodes)).is_ok());
        self.aside.playback_out = sent;
        sent
    }

    /// The playback the reader's thread read: published when it moved, if
    /// it is of the page's media as they are now.
    fn playback_read(&mut self, read: Option<Vec<(NodeId, Option<Playback>)>>) {
        self.aside.playback_out = false;
        let Some(read) = read else {
            // It reads none: this thread does.
            self.aside.no_playback = true;
            return;
        };
        let Some(page) = self.page.clone() else {
            return;
        };
        if media_nodes(&page) != read.iter().map(|r| r.0).collect::<Vec<_>>() {
            return;
        }
        let mut next = (*page).clone();
        set_playback(&mut next, &read);
        if next != *page {
            self.publish(Arc::new(next), None);
        }
    }

    /// Wait for the reading out on the reader's thread, if any, and take
    /// back its revisions without using its page: a reading on this thread
    /// follows it.
    fn settle_aside(&mut self) {
        if self.aside.out.is_none() {
            return;
        }
        let deadline = Instant::now() + crate::cdp::READING * 3;
        let out = self.aside.out.take();
        self.aside.left = false;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let answer = self
                .aside
                .reader
                .as_ref()
                .and_then(|r| r.answers.recv_timeout(left).ok());
            match answer {
                Some(Answer::Read { revisions, .. }) => {
                    self.revisions = revisions;
                    // Its pings are this reading's to cover.
                    if let Some(dirty) = out.and_then(|o| o.dirty) {
                        self.dirty.get_or_insert(dirty);
                    }
                    return;
                }
                Some(Answer::Playback(read)) => self.playback_read(read),
                None => {
                    self.aside.reader = None;
                    self.aside.none = true;
                    self.aside.playback_out = false;
                    return;
                }
            }
        }
    }

    /// A reading from the reader's thread: adopted when its scope is still
    /// current (see [`take_aside`](Self::take_aside)).
    fn adopt(&mut self, ticket: u64, revisions: Revisions, read: Option<Box<Built>>) -> bool {
        self.revisions = revisions;
        let Some(out) = self.aside.out.take() else {
            return false;
        };
        self.last_read = Some((Instant::now(), out.began.elapsed()));
        // The engine is asked either way (it closes its reading); a
        // reading begun on the page that left the front is not this
        // page's.
        let current = self.engine.adopt_read(TabId(0), ticket);
        let left = std::mem::take(&mut self.aside.left);
        let adopted = read.filter(|_| current && !left);
        let Some(read) = adopted else {
            self.refused = true;
            self.dirty = out.dirty.or(Some(out.began));
            if crate::trace::on() {
                crate::trace::media(r#"{"stage":"read_refused","why":"not_adopted"}"#);
            }
            return false;
        };
        self.refused = false;
        let mut page = read.page;
        if let Some(playback) = &read.playback {
            set_playback(&mut page, playback);
        }
        self.finish_read(
            page,
            read.source,
            read.snapshot_ms,
            read.build_ms,
            Some(out.began),
            read.playback.is_some(),
        );
        true
    }

    /// Hand the stills of `<img>`s that are gone to the new ones like
    /// them: the same source at the same size, under another node. A page
    /// that renders a list again (a shelf rebuilt when its window is
    /// resized) replaces each picture's element with a twin, and the twin
    /// shows the same picture: it keeps the pixels, and what was tried
    /// for them, and nothing is read or captured again.
    ///
    /// It also ends a loop. A capture of Chrome's pixels outside its
    /// viewport resizes the page for a moment, and a page that rebuilds
    /// its shelf on a resize then replaced the element just captured:
    /// taken as a new picture, the twin was captured in turn, the shelf
    /// rebuilt again, and so on, every picture a grey box for ever. With
    /// the first one's state the twin is captured at most as often as one
    /// element would be ([`BLANK_AGAIN`]).
    fn adopt_stills(&mut self, live: &HashMap<StillKey, MediaKind>, now: Instant) {
        let like = |key: &StillKey| (key.1.clone(), key.2, key.3);
        let mut gone: HashMap<(String, u64, u64), Vec<StillKey>> = HashMap::new();
        for (key, state) in &self.recovery {
            if state.kind == MediaKind::Image && !key.1.is_empty() && !live.contains_key(key) {
                gone.entry(like(key)).or_default().push(key.clone());
            }
        }
        if gone.is_empty() {
            return;
        }
        for (key, kind) in live {
            if *kind != MediaKind::Image || key.1.is_empty() || self.recovery.contains_key(key) {
                continue;
            }
            let Some(old) = gone.get_mut(&like(key)).and_then(Vec::pop) else {
                continue;
            };
            let Some(mut state) = self.recovery.remove(&old) else {
                continue;
            };
            // What was at the decoder comes back under the old key, and
            // is dropped: the file is read again; Chrome's pixels are
            // taken again as after a blank capture, or no more.
            match state.pending.take() {
                Some((_, StillOrigin::Original, _)) => {
                    state.started = false;
                    // Due at once: a state that is kept is started again
                    // only when one of its times has come.
                    state.original_due = Some(now);
                    self.stills_pending = true;
                }
                Some((_, StillOrigin::Screenshot, _)) if state.blanks < BLANK_AGAIN.len() => {
                    state.screenshot_due = Some(now + BLANK_AGAIN[state.blanks]);
                    state.blanks += 1;
                }
                Some(_) => state.empty = true,
                None => {}
            }
            if let Some(picture) = self.pictures.remove(&old) {
                self.pictures.insert(key.clone(), picture);
                if let Some(bytes) = self.stills.remove(&old) {
                    self.stills.insert(key.clone(), bytes);
                }
            } else {
                self.stills.remove(&old);
            }
            self.recovery.insert(key.clone(), state);
        }
    }

    /// Take Chrome's pixels again of each `<img>` whose box, in this
    /// reading, is not where it was when they were taken from the reading
    /// before. The page was moving: the pixels may be of the layout it
    /// had before or after, and a box's old place may by then have held
    /// something else (while a page loads, the white of its first paint
    /// and a line of text). The picture shown stays until the new one is
    /// decoded. [`RETAKES`] times a picture at most.
    fn retake_moved(&mut self, page: &Page, now: Instant) {
        for media in &page.media {
            if media.kind != MediaKind::Image {
                continue;
            }
            let Some(state) = self.recovery.get_mut(&key_of(media)) else {
                continue;
            };
            let Some((rect, reading)) = state.shot else {
                continue;
            };
            if reading + 1 != self.readings {
                continue;
            }
            let place = media.painted_rect();
            let moved = (place.x - rect.x).abs() > 1.0 || (place.y - rect.y).abs() > 1.0;
            if moved && state.retakes < RETAKES {
                state.retakes += 1;
                state.shot = None;
                state.screenshot_due = Some(now);
                self.stills_pending = true;
                crate::trace::event(
                    "still_moved",
                    serde_json::json!({"node": media.node, "again": state.retakes}),
                );
            }
        }
    }

    /// What a reading does once its page is built, on the tab's thread:
    /// the page dressed (Chrome's error page, live logs, pictures, media
    /// state, unless the reader's thread read it: `aside`), its document's
    /// state kept or dropped, and the page published.
    fn finish_read(
        &mut self,
        mut page: Page,
        source: Option<SourcePage>,
        snapshot_ms: f64,
        build_ms: f64,
        at: Option<Instant>,
        aside: bool,
    ) -> Arc<Page> {
        let finish = crate::trace::start();
        self.dress_error(&mut page);
        if self.page.as_ref().map(|p| p.document) != Some(page.document) {
            self.live.clear();
            self.stills.clear();
            self.pictures.clear();
            self.recovery.clear();
            self.woken.clear();
            self.peek.tried.clear();
            self.svg_accepted.clear();
            self.inline.clear();
            self.inline_asked.clear();
            self.canvases.clear();
        }
        let live: HashMap<_, _> = page.media.iter().map(|m| (key_of(m), m.kind)).collect();
        self.adopt_stills(&live, Instant::now());
        self.readings += 1;
        self.retake_moved(&page, Instant::now());
        self.recovery
            .retain(|key, state| live.get(key) == Some(&state.kind));
        self.stills.retain(|key, _| self.recovery.contains_key(key));
        self.pictures
            .retain(|key, _| self.recovery.contains_key(key));
        let drawings: HashMap<_, _> = page
            .media
            .iter()
            .filter(|m| m.kind == MediaKind::Svg)
            .map(|m| (m.node, key_of(m)))
            .collect();
        self.svg_accepted.retain(|node, accepted| {
            drawings
                .get(node)
                .is_some_and(|key| same_svg_identity(&accepted.owner.1, key))
        });
        self.follow_logs(&mut page);
        self.dress_inline(&mut page);
        for media in &mut page.media {
            let (still, picture) = self.shown(media);
            media.still = still;
            media.picture = picture;
            media.empty = self.ended_empty(media);
            media.captured = media.picture.is_some() && self.captured(media);
        }
        if !aside {
            self.probe(&mut page);
        }
        // A new document is read again until its layout holds still: the
        // first reading can come from a layout still moving, and nothing
        // in the DOM may say when it stops.
        let now = Instant::now();
        let key = layout_key(&page);
        let new_document = self.page.as_ref().map(|p| p.document) != Some(page.document);
        self.settle = match self.settle {
            _ if new_document => Some((now + SETTLE_STEP, now + SETTLE_MAX, key)),
            // It moved: look again a step later.
            Some((_, end, last)) if last != key && now < end => Some((now + SETTLE_STEP, end, key)),
            // Read early (a ping): the step still counts from the move.
            Some((next, end, last)) if now < next && now < end => Some((next, end, last)),
            // A step with no move, but too soon after the document came.
            Some((_, end, _)) if now + SETTLE_MAX < end + SETTLE_MIN => {
                Some((now + SETTLE_STEP, end, key))
            }
            // A step with no move: settled.
            _ => None,
        };
        let page = self.publish(Arc::new(page), source);
        if crate::trace::on() {
            crate::trace::event(
                "read",
                serde_json::json!({"snapshot_ms": snapshot_ms, "build_ms": build_ms,
                    "total_ms": crate::trace::ms(at), "blocks": page.blocks.len(),
                    "media": page.media.len(), "aside": aside,
                    "finish_ms": crate::trace::ms(finish)}),
            );
        }
        self.stills_pending = true;
        self.originals_pending = true;
        page
    }

    /// The address to show for `url` when it is Chrome's error page: the
    /// one last opened, else the address Chrome's history keeps for the
    /// entry; `None` when `url` is not the error page or nothing better
    /// is known.
    fn error_address(&self, url: &str) -> Option<String> {
        if !url.starts_with(ERROR_PAGE) {
            return None;
        }
        self.asked.clone().or_else(|| {
            let kept = self.engine.state(TabId(0)).url;
            (!kept.is_empty() && !kept.starts_with(ERROR_PAGE)).then_some(kept)
        })
    }

    /// A page read from Chrome's error page keeps the address that was
    /// asked for, and gets a notice above Chrome's own text: what could
    /// not be opened, the error code, and the key that tries again. A page
    /// that is not the error page ends the asking.
    fn dress_error(&mut self, page: &mut Page) {
        if !page.url.starts_with(ERROR_PAGE) {
            if self.page.as_ref().map(|p| p.document) != Some(page.document) {
                self.asked = None;
            }
            return;
        }
        let shown = self.error_address(&page.url);
        // Chrome's history keeps the address that failed: after a
        // redirect, not the one asked for.
        let failed = Some(self.engine.state(TabId(0)).url)
            .filter(|u| !u.is_empty() && !u.starts_with(ERROR_PAGE) && Some(u) != shown.as_ref());
        let address = shown.as_deref().unwrap_or("the page");
        let mut runs = vec![
            Run {
                text: "Could not open ".into(),
                bold: true,
                ..Run::default()
            },
            Run {
                text: crate::clean::clean(address),
                bold: true,
                ..Run::default()
            },
        ];
        let mut rest = String::new();
        if let Some(failed) = failed {
            rest.push_str(&format!(
                " (it went on to {})",
                crate::clean::clean(&failed)
            ));
        }
        if let Some(code) = error_code(page) {
            rest.push_str(&format!(": {code}"));
        }
        rest.push_str(". Reload (R) tries again.");
        runs.push(Run {
            text: rest,
            ..Run::default()
        });
        // Above Chrome's own text, at its left edge.
        let left = page
            .blocks
            .iter()
            .map(|b| b.rect.x)
            .fold(f64::NAN, f64::min);
        let left = if left.is_finite() { left } else { 8.0 };
        let top = page
            .blocks
            .iter()
            .map(|b| b.rect.y)
            .fold(f64::NAN, f64::min);
        let height = 32.0;
        let y = if top.is_finite() && top >= height + 8.0 {
            8.0
        } else {
            0.0
        };
        let rect = Rect::new(left, y, (page.width - 2.0 * left).max(320.0), height);
        page.blocks.insert(
            0,
            Block {
                kind: BlockKind::Paragraph,
                runs,
                quote: 0,
                rect,
                frame: rect,
                node: ERROR_NOTICE,
                region: None,
                stack: Default::default(),
            },
        );
        if let Some(address) = shown {
            page.url = address;
        }
    }

    /// Current-key pixels, or an already accepted SVG drawing while a new
    /// content revision decodes. The latter keeps its original ownership record.
    fn shown(&self, media: &Media) -> (Option<Arc<[u8]>>, Option<Picture>) {
        let key = key_of(media);
        if let Some(picture) = self.pictures.get(&key) {
            return (self.stills.get(&key).cloned(), Some(picture.clone()));
        }
        if media.kind == MediaKind::Svg
            && let Some(accepted) = self
                .svg_accepted
                .get(&media.node)
                .filter(|accepted| same_svg_identity(&accepted.owner.1, &key))
        {
            return (Some(accepted.bytes.clone()), Some(accepted.picture.clone()));
        }
        (self.stills.get(&key).cloned(), None)
    }

    /// Whether `media`'s load ended with nothing to show
    /// ([`Media::empty`]): the element said its picture failed, or the
    /// picture had is one flat colour.
    fn captured(&self, media: &Media) -> bool {
        self.recovery
            .get(&key_of(media))
            .is_some_and(|state| state.shown == Some(StillOrigin::Screenshot))
    }

    fn ended_empty(&self, media: &Media) -> bool {
        self.recovery
            .get(&key_of(media))
            .is_some_and(|state| state.empty)
    }

    /// Read the live logs' new and changed entries into `page`. An engine
    /// that cannot read them, or a log with controls, leaves the
    /// snapshot's entries, whose controls are bound. Whether a log with
    /// controls was seen: then only a snapshot reads it right.
    fn follow_logs(&mut self, page: &mut Page) -> bool {
        let base = page.url.clone();
        let mut controls = false;
        for log in &mut page.logs {
            // A read that failed may have been taken in the page all the
            // same, its entries marked as sent: the next read is a whole
            // one, or an entry changed in it would never come.
            let Ok(mut read) = self.engine.read_live(TabId(0), log.node, false) else {
                self.live.remove(&log.node);
                continue;
            };
            if read.interactive {
                self.live.remove(&log.node);
                controls = true;
                continue;
            }
            let cache = self.live.entry(log.node).or_default();
            let missing = |cache: &HashMap<u64, Vec<Run>>, read: &crate::engine::LiveRead| {
                read.order
                    .iter()
                    .any(|k| !cache.contains_key(k) && !read.fresh.iter().any(|(f, _)| f == k))
            };
            if missing(cache, &read) {
                // Out of step (a new reading of ours, say): all of it again.
                match self.engine.read_live(TabId(0), log.node, true) {
                    Ok(again) => read = again,
                    Err(_) => {
                        self.live.remove(&log.node);
                        continue;
                    }
                }
            }
            let cache = self.live.entry(log.node).or_default();
            for (key, runs) in &read.fresh {
                cache.insert(*key, live_runs(runs, &base));
            }
            let keep: HashSet<u64> = read.order.iter().copied().collect();
            cache.retain(|k, _| keep.contains(k));
            log.entries = read
                .order
                .iter()
                .filter_map(|k| {
                    let runs = cache.get(k)?;
                    (!runs.is_empty()).then(|| Entry {
                        key: *k,
                        runs: runs.clone(),
                    })
                })
                .collect();
            if log.entries.len() > crate::model::MAX_ENTRIES {
                log.entries
                    .drain(..log.entries.len() - crate::model::MAX_ENTRIES);
            }
            log.first_shown = read.first_shown;
        }
        // What the page dropped from a log's start since it was last
        // published stays (#892).
        if let Some(previous) = self.page.as_ref().filter(|p| p.document == page.document) {
            for log in &mut page.logs {
                if let Some(before) = previous.logs.iter().find(|l| l.node == log.node) {
                    crate::model::keep_scrollback(before, log);
                }
            }
        }
        controls
    }

    /// Only live logs changed: read their entries, not the page, and
    /// publish the page with them.
    fn read_live(&mut self) {
        let Some(page) = self.page.clone() else {
            return;
        };
        if page.logs.is_empty() {
            return;
        }
        let mut next = (*page).clone();
        if self.follow_logs(&mut next) {
            // A log with controls changed: a snapshot binds them. It is
            // read as a ping is, on the reader's thread when the engine
            // has one: read here, a busy chat's buttons held the frames
            // for its 0.6 to 1 s each time.
            self.dirty.get_or_insert_with(Instant::now);
            return;
        }
        self.dress_inline(&mut next);
        if next != *page {
            self.publish(Arc::new(next), None);
        }
    }

    /// Give `page` the small pictures of its lines that are decoded, and
    /// ask for those not yet asked for: each source's original bytes (or a
    /// `data:` address's), decoded once whatever number of lines show it.
    fn dress_inline(&mut self, page: &mut Page) {
        let mut sources: Vec<String> = Vec::new();
        let mut note = |run: &Run| {
            if let Some(picture) = run.picture.as_ref().filter(|p| !p.src.is_empty())
                && !sources.contains(&picture.src)
            {
                sources.push(picture.src.clone());
            }
        };
        for block in &page.blocks {
            block.runs.iter().for_each(&mut note);
        }
        for log in &page.logs {
            for entry in &log.entries {
                entry.runs.iter().for_each(&mut note);
            }
        }
        sources.truncate(MAX_INLINE);
        let needed: HashSet<_> = sources.iter().cloned().collect();
        self.inline.retain(|src, _| needed.contains(src));
        self.inline_asked.retain(|src| needed.contains(src));
        if let Some(loader) = &self.inline_loader {
            loader.retain(page.document, &needed);
        }
        page.inline_pictures.clear();
        for src in sources {
            if let Some(picture) = self.inline.get(&src) {
                page.inline_pictures.insert(src, picture.clone());
                continue;
            }
            if self.inline_asked.len() >= MAX_INLINE || self.inline_asked.contains(&src) {
                continue;
            }
            if let Some(loader) = &self.inline_loader {
                if loader.submit(page.document, src.clone()) {
                    self.inline_asked.insert(src);
                }
                continue;
            }
            self.inline_asked.insert(src.clone());
            let bytes = if let Some(data) = src.strip_prefix("data:") {
                data_bytes(data)
            } else {
                self.engine.resource(TabId(0), &src).ok()
            };
            if let Some(bytes) = bytes.filter(|b| decodable(b)) {
                let _ = self
                    .decode_inline
                    .send(((page.document, src), bytes.into()));
            }
        }
    }

    /// Read each video's and audio's playback from the element.
    fn probe(&mut self, page: &mut Page) {
        for media in &mut page.media {
            if matches!(media.kind, MediaKind::Video | MediaKind::Audio) {
                media.playback = self.engine.playback(TabId(0), media.node).ok();
            }
        }
    }

    /// While something plays, its time moves with no page change: read
    /// the playback again, and publish it if it moved. A video the view
    /// shows that does not play yet is looked at too, half as often: a
    /// player starts its video a moment after the page put it in, with no
    /// change a reading would be pinged for, and its frames would wait
    /// for the page's next reading.
    fn follow_playback(&mut self) {
        let Some(page) = self.page.clone() else {
            return;
        };
        let playing = page
            .media
            .iter()
            .any(|m| m.playback.is_some_and(|p| !p.paused));
        if !playing {
            let waiting = page.media.iter().any(|m| {
                m.kind == MediaKind::Video
                    && self.on_screen.contains(&m.node)
                    && m.playback.is_none_or(|p| p.paused)
            });
            self.aside.skipped_waiting = waiting && !self.aside.skipped_waiting;
            if !waiting || self.aside.skipped_waiting {
                return;
            }
        }
        if self.probe_aside(media_nodes(&page)) {
            return;
        }
        let mut next = (*page).clone();
        self.probe(&mut next);
        if next != *page {
            self.publish(Arc::new(next), None);
        }
    }

    /// Capture new or due sources after the current model's ownership checks.
    #[cfg(test)]
    fn capture_stills(&mut self) {
        self.capture_stills_at(Instant::now());
    }

    fn still_retry_due(&self, now: Instant) -> bool {
        self.recovery.values().any(|state| state.due(now))
    }

    #[cfg(test)]
    fn capture_stills_at(&mut self, now: Instant) {
        self.capture_stills_with(now, true);
    }

    /// Start the stills that are due, nearest the view first. Without
    /// `screenshots` (the page changed since it was read, so a box of the
    /// model may have moved) only the files the page loaded are read:
    /// those are a picture's own bytes wherever its box is now. What
    /// needs Chrome's pixels waits for the next reading.
    fn capture_stills_with(&mut self, now: Instant, screenshots: bool) {
        let Some(page) = self.page.clone() else {
            return;
        };
        let view = self.metrics.map_or(0.0, |m| m.scroll_y);
        let mut candidates: Vec<_> = page
            .media
            .iter()
            .filter(|m| {
                matches!(
                    m.kind,
                    MediaKind::Image | MediaKind::Video | MediaKind::Svg | MediaKind::Canvas
                ) && m.rect.width >= 4.0
                    && m.rect.height >= 4.0
                    && self
                        .recovery
                        .get(&key_of(m))
                        .is_none_or(|state| state.due(now))
            })
            .collect();
        candidates.sort_by(|a, b| (a.rect.y - view).abs().total_cmp(&(b.rect.y - view).abs()));
        if screenshots {
            self.stills_pending = false;
        }
        self.originals_pending = false;
        let mut admitted = 0;
        // While a video is cast, each still's calls hold its frames (and
        // Chrome paints none until the one it sent is taken): a turn
        // spends at most a frame's slot on stills, the rest wait for the
        // next turn. On a busy page each call takes 50 to 400 ms, and
        // eight stills a turn stopped the frames for 1 to 2.5 s.
        // When this turn's time for stills ends, if it does.
        let until = if self.frames.on {
            self.turn.cast
        } else {
            self.turn.idle
        }
        .and_then(|budget| Instant::now().checked_add(budget));
        let over = |until: Option<Instant>| until.is_some_and(|until| Instant::now() >= until);
        let most = STILLS_PER_READ;
        let mut tried = 0;
        // Whether a file the page loaded was read this turn.
        let mut read_file = false;
        let mut shots: Vec<(StillKey, StillRecovery, Rect)> = Vec::new();
        for media in candidates {
            // Whether the file the page loaded is what would be read.
            let from_file = self.recovery.get(&key_of(media)).is_none_or(|state| {
                !state.started || state.original_due.is_some_and(|due| due <= now)
            }) && !picture_source(media).is_empty();
            if !screenshots && !from_file {
                continue;
            }
            if admitted == most || self.outstanding.len() >= most {
                self.stills_pending = true;
                self.originals_pending |= from_file;
                break;
            }
            if tried > 0 && over(until) {
                self.stills_pending = true;
                self.originals_pending |= from_file;
                break;
            }
            tried += 1;
            // Only an `<img>` can be waiting for its file.
            if media.kind == MediaKind::Image
                && !self
                    .engine
                    .image_ready(TabId(0), media.node)
                    .unwrap_or(true)
            {
                // Not loading any more, and no picture: its load failed.
                // It is not asked again (a new source is a new key).
                if self
                    .engine
                    .image_failed(TabId(0), media.node)
                    .unwrap_or(false)
                {
                    let mut state = StillRecovery::new(media.kind);
                    state.empty = true;
                    self.recovery.insert(key_of(media), state);
                } else if ((media.painted_rect().y - view).abs() <= WAKE_WITHIN
                    || self.peek.wanted.contains(&media.node))
                    && self.woken.insert(media.node)
                {
                    // One near the view that the browser put off (it is not
                    // near the browser's own viewport) is fetched now: the
                    // view reaches further down the page than that viewport
                    // where pictures are capped. Its load says when it came.
                    let _ = self.engine.wake_image(TabId(0), media.node);
                }
                continue;
            }
            admitted += 1;
            let key = key_of(media);
            let mut state = self
                .recovery
                .remove(&key)
                .unwrap_or_else(|| StillRecovery::new(media.kind));
            let original = !state.started || state.original_due.is_some_and(|due| due <= now);
            state.started = true;
            // Chrome's pixels of it are wanted: taken after the loop, all
            // of one band of the page in one capture.
            let mut shot = false;
            let bytes = if original {
                state.original_due = None;
                let src = picture_source(media);
                let original = if let Some(data) = src.strip_prefix("data:") {
                    data_bytes(data)
                } else if src.is_empty() {
                    None
                } else {
                    read_file = true;
                    match self.engine.resource(TabId(0), src) {
                        Ok(bytes) => Some(bytes),
                        Err(error) => {
                            if error.kind() != std::io::ErrorKind::Unsupported {
                                state.original_due =
                                    Some(now + retry_delay(&mut state.original_failures));
                            }
                            None
                        }
                    }
                };
                match original.filter(|bytes| decodable(bytes)) {
                    Some(bytes) => Some((bytes, StillOrigin::Original)),
                    // A good screenshot need not be captured on each cache miss.
                    None if state.original_due.is_some() && self.pictures.contains_key(&key) => {
                        None
                    }
                    // Resource and screenshot failures have independent clocks.
                    // An earlier original retry cannot defeat fallback backoff.
                    None if state.screenshot_due.is_some_and(|due| due > now) => None,
                    // Chrome's pixels of it are taken at the next reading.
                    None if !screenshots => {
                        state.screenshot_due = Some(now);
                        self.stills_pending = true;
                        None
                    }
                    None => {
                        shot = true;
                        None
                    }
                }
            } else {
                shot = true;
                None
            };
            if shot {
                // Where Chrome paints it, not where the projection
                // draws it (a side column stacked under the page).
                let scroll = self.metrics.map_or(page.scroll_y, |m| m.scroll_y);
                state.shot = Some((media.painted_rect(), self.readings));
                shots.push((key, state, painted_now(&page, media, scroll)));
                continue;
            }
            if let Some((bytes, origin)) = bytes {
                self.submit_still(page.document, &key, &mut state, bytes, origin, now);
            }
            self.recovery.insert(key, state);
        }
        // The captures share the turn's time with the files read above:
        // after one was read, none is taken once `until` passed. (Not
        // after an image-ready check alone: a busy browser's check can
        // take the whole time, and the capture it was made for would
        // then never come.)
        for (key, mut state, bytes) in self.screenshots_of(shots, now, until, read_file) {
            if let Some(bytes) = bytes {
                self.submit_still(
                    page.document,
                    &key,
                    &mut state,
                    bytes,
                    StillOrigin::Screenshot,
                    now,
                );
            }
            self.recovery.insert(key, state);
        }
        if !screenshots && admitted == 0 {
            return;
        }
        let mut next = (*page).clone();
        for media in &mut next.media {
            let (still, picture) = self.shown(media);
            media.still = still;
            media.picture = picture;
            media.empty = self.ended_empty(media);
            media.captured = media.picture.is_some() && self.captured(media);
        }
        self.publish(Arc::new(next), None);
    }

    /// Whether a picture in view may be waiting for the browser to come
    /// near it, and the view has rested: [`Self::peek_pictures`] is due.
    fn peek_due(&self, now: Instant) -> bool {
        !self.peek.wanted.is_empty() && self.peek.rest.is_none_or(|rest| now >= rest)
    }

    /// Show the browser the place of a picture the view shows that the
    /// page has not loaded, then put its scroll back ([`Engine::peek`]).
    ///
    /// The projection packs more of the page into a screen than the
    /// browser's viewport holds, and a page that gives a picture its
    /// source only near that viewport (a script's lazy loading) leaves
    /// the ones further down with none: an empty box in view. Among the
    /// pictures the app says are in view with none
    /// ([`Command::Pictures`]), the first down the page that the element
    /// itself says has no pixels (and did not fail), and that the
    /// browser's viewport does not hold, is brought into it with the
    /// others that fit beside it. The page then loads them as after a
    /// scroll; its change is read and they are captured as any picture.
    ///
    /// Bounded: one peek a call, [`PEEK_REST`] apart; each picture's
    /// place is shown [`PEEKS`] times at most, so one that never loads
    /// ends as it does with no peek; at most [`PEEK_CHECKS`] pictures are
    /// asked about. Not while a video is cast or the pixel view is shown:
    /// their frames are of the browser's viewport. Whether it peeked.
    fn peek_pictures(&mut self, now: Instant) -> bool {
        if !self.peek_due(now) || self.frames.on || self.pixels || self.theatre.is_some() {
            return false;
        }
        self.peek.rest = Some(now + PEEK_REST);
        let Some(page) = self.page.clone() else {
            return false;
        };
        // Those with no pixels as far as the tab knows: never started (an
        // element not ready is not), or ended as one flat colour (a
        // placeholder the page swaps for the picture).
        let mut waiting: Vec<&Media> = page
            .media
            .iter()
            .filter(|m| {
                m.kind == MediaKind::Image
                    && self.peek.wanted.contains(&m.node)
                    && self
                        .peek
                        .tried
                        .get(&m.node)
                        .is_none_or(|(times, last)| *times < PEEKS && now >= *last + PEEK_AGAIN)
                    && self
                        .recovery
                        .get(&key_of(m))
                        .is_none_or(|state| state.empty && state.pending.is_none())
            })
            .collect();
        if waiting.is_empty() {
            return false;
        }
        let Ok(metrics) = self.engine.metrics(TabId(0)) else {
            return false;
        };
        let (top, height) = (metrics.scroll_y, metrics.viewport_height);
        if height <= 0.0 {
            return false;
        }
        // Only from a scroll at rest: a wheel turn is animated, and a
        // peek in the middle of one would put the page back half way,
        // short of where the view is. Seen in the same place twice, a
        // rest apart, it is at rest.
        if self.peek.steady != Some(top) {
            self.peek.steady = Some(top);
            return false;
        }
        let place = |m: &Media| painted_now(&page, m, top);
        // What the browser's viewport holds, the page has seen already.
        waiting.retain(|m| {
            let rect = place(m);
            rect.bottom() <= top || rect.y >= top + height
        });
        waiting.sort_by(|a, b| place(a).y.total_cmp(&place(b).y));
        // The first the element says is waiting: not one whose pixels the
        // tab has only not taken yet, nor one whose load failed.
        let mut first = None;
        for media in waiting.iter().take(PEEK_CHECKS) {
            let ready = self
                .engine
                .image_ready(TabId(0), media.node)
                .unwrap_or(true);
            let flat = self.recovery.get(&key_of(media)).is_some_and(|s| s.empty);
            let failed = (!ready || flat)
                && self
                    .engine
                    .image_failed(TabId(0), media.node)
                    .unwrap_or(false);
            if (!ready || flat) && !failed {
                first = Some(place(media));
                break;
            }
            // Ready, or failed: no peek helps it.
            self.peek.tried.insert(media.node, (PEEKS, now));
        }
        let Some(first) = first else {
            return false;
        };
        // A quarter of the viewport over it, within the document.
        let last = (metrics.content_height - height).max(0.0);
        let to = (first.y - height / 4.0).clamp(0.0, last);
        for media in &waiting {
            let rect = place(media);
            if rect.bottom() > to && rect.y < to + height {
                let tried = self.peek.tried.entry(media.node).or_insert((0, now));
                *tried = (tried.0.saturating_add(1), now);
            }
        }
        let at = crate::trace::start();
        let peeked = self.engine.peek(TabId(0), to);
        if crate::trace::on() {
            crate::trace::event(
                "peek",
                serde_json::json!({"from": top, "to": to, "ms": crate::trace::ms(at),
                    "ok": peeked.is_ok()}),
            );
        }
        if peeked.is_err() {
            return false;
        }
        // What loaded is captured when the page says it changed; what was
        // ready all along, now.
        self.stills_pending = true;
        true
    }

    /// Hand a still's bytes to the decoder.
    fn submit_still(
        &mut self,
        document: u64,
        key: &StillKey,
        state: &mut StillRecovery,
        bytes: Vec<u8>,
        origin: StillOrigin,
        now: Instant,
    ) {
        self.next_attempt += 1;
        let attempt = self.next_attempt;
        let bytes: Arc<[u8]> = bytes.into();
        let job = (document, key.clone(), attempt, origin);
        if self.decode.send((job, bytes.clone())).is_ok() {
            self.outstanding.insert(attempt);
            state.pending = Some((attempt, origin, bytes.clone()));
            // Retain the last successful bytes/picture until replacement
            // actually decodes. First bytes still publish asynchronously.
            if !self.pictures.contains_key(key) {
                self.stills.insert(key.clone(), bytes);
            }
        } else {
            state.screenshot_due = Some(now + retry_delay(&mut state.screenshot_failures));
        }
    }

    /// Chrome's pixels of each of `shots`' boxes, as PNG bytes. Boxes
    /// near each other down the page (within [`SHOT_BAND`]) are cut from
    /// one capture of the band they are in: a capture costs Chrome a
    /// whole paint whatever its size, so a row of icons costs one, not
    /// one each. One alone, or a band whose capture cannot be cut, is
    /// captured by its own box.
    ///
    /// The turn's time for stills ends at `until` (never, when `None`):
    /// the turn's first still is always taken (`started`: a file was read
    /// for one before these), and after `until` no capture starts: the
    /// boxes left get
    /// none, are due again at once and wait for another turn
    /// ([`Self::stills_pending`]),
    /// so a busy browser's slow captures do not hold the tab's commands
    /// and a video's frames for the sum of them.
    fn screenshots_of(
        &mut self,
        mut shots: Vec<(StillKey, StillRecovery, Rect)>,
        now: Instant,
        until: Option<Instant>,
        started: bool,
    ) -> Vec<(StillKey, StillRecovery, Option<Vec<u8>>)> {
        let over = || until.is_some_and(|until| Instant::now() >= until);
        let mut out = Vec::new();
        // Chrome captures nothing left of or above the page's origin: a
        // box wholly there (a carousel's card scrolled out of its box)
        // has no pixels to take now, and is asked again later; one partly
        // there is taken as far as it is on the page ([`on_page`]).
        shots.retain_mut(|(key, state, rect)| {
            if on_page(rect).is_some() {
                return true;
            }
            let mut state = std::mem::replace(state, StillRecovery::new(state.kind));
            state.screenshot_due = Some(now + retry_delay(&mut state.screenshot_failures));
            out.push((key.clone(), state, None));
            false
        });
        for (_, _, rect) in &mut shots {
            *rect = on_page(rect).unwrap_or(*rect);
        }
        // A fixed or sticky layer is painted where it is on screen: a box
        // under it, as Chrome is scrolled now, would be taken as the
        // layer's pixels (an advert's empty slot for a portrait). It is
        // asked again later, when the layer may have moved off it.
        if let Some(page) = self.page.clone() {
            let scroll = self.metrics.map_or(page.scroll_y, |m| m.scroll_y);
            shots.retain_mut(|(key, state, rect)| {
                if !under_a_layer(&page, scroll, key.0, rect) {
                    return true;
                }
                let mut state = std::mem::replace(state, StillRecovery::new(state.kind));
                state.screenshot_due = Some(now + retry_delay(&mut state.screenshot_failures));
                out.push((key.clone(), state, None));
                false
            });
        }
        shots.sort_by(|a, b| a.2.y.total_cmp(&b.2.y));
        let mut shots = shots.into_iter().peekable();
        // Whether a still was started this turn: then a capture waits for
        // another turn once the turn's time is over. A band's capture
        // and a box's own one alike: on a busy browser each costs
        // hundreds of milliseconds, and taken past the time a file's
        // read had spent, they held a video's frames for up to a second.
        let mut captured_any = started;
        // A box put off to another turn: no failure, due at once.
        let put_off = |out: &mut Vec<_>, (key, mut state, _): (StillKey, StillRecovery, Rect)| {
            state.screenshot_due = Some(now);
            out.push((key, state, None));
        };
        // Where Chrome is scrolled now, and how tall its viewport is: a
        // page not scrolled yet has not said, and a script can scroll it.
        if shots.peek().is_some()
            && let Ok(metrics) = self.engine.metrics(TabId(0))
        {
            self.metrics = Some(metrics);
        }
        // Chrome's viewport, when it is known: a capture outside it
        // resizes the page for a moment, and a page can lay itself out
        // again for that. The next such capture would then be of boxes
        // that have moved (a card's place, by then the white of the page
        // and a line of text), so it waits until the page has had time
        // to say it changed: one a turn, [`SHOT_SETTLE`] apart.
        let view = self
            .metrics
            .filter(|m| m.viewport_height > 0.0)
            .map(|m| (m.scroll_y, m.scroll_y + m.viewport_height));
        let outside =
            |rect: &Rect| view.is_some_and(|(top, end)| rect.y < top || rect.bottom() > end);
        let mut settled = self.shot_outside.is_none_or(|at| now >= at + SHOT_SETTLE);
        // Better still, no capture is outside the viewport: the page is
        // scrolled to the boxes for the capture and put back
        // ([`Engine::capture_shown`]), which changes no size, so the page
        // draws there what it drew when it was read. Not while frames of
        // the viewport are drawn (a video cast, the pixel view). The
        // boxes of one capture then fit in the viewport with room to
        // spare, for the bars a page keeps at its edges.
        let scrolls = self.metrics.filter(|m| {
            m.viewport_height > 0.0 && !self.frames.on && !self.pixels && self.theatre.is_none()
        });
        let band_most = scrolls.map_or(SHOT_BAND, |m| SHOT_BAND.min(0.7 * m.viewport_height));
        // Whether Chrome's scroll is at rest: no scroll of ours for a
        // rest, and the page seen in the same place for as long.
        let at_rest = scrolls.is_some_and(|m| {
            let since = match self.scroll_seen {
                Some((y, since)) if (y - m.scroll_y).abs() < 1.0 => since,
                _ => now,
            };
            self.scroll_seen = Some((m.scroll_y, since));
            now >= since + PEEK_REST && self.scrolled_at.is_none_or(|at| now >= at + PEEK_REST)
        });
        let page = self.page.clone();
        while let Some(first) = shots.next() {
            if captured_any && over() {
                self.stills_pending = true;
                put_off(&mut out, first);
                for rest in shots.by_ref() {
                    put_off(&mut out, rest);
                }
                break;
            }
            // The turn's first still: taken whatever the time.
            let turn_first = !captured_any;
            captured_any = true;
            let mut band = first.2;
            let mut group = vec![first];
            while let Some(next) = shots.peek() {
                let union = union_of(&band, &next.2);
                if union.height > band_most || union.width > 4000.0 {
                    break;
                }
                band = union;
                group.extend(shots.next());
            }
            // Where the page is scrolled for this capture, if it is.
            let shown = scrolls
                .and_then(|m| scroll_to_show(&m, &band))
                .filter(|to| {
                    // Scrolled, a fixed or sticky layer is painted
                    // elsewhere: over a box, or with the box in it.
                    let stays = scrolls.is_some_and(|m| (m.scroll_y - to).abs() < 1.0);
                    stays
                        || page.as_ref().is_some_and(|page| {
                            group.iter().all(|(key, _, rect)| {
                                !under_a_layer(page, *to, key.0, rect)
                                    && page.media.iter().find(|m| m.node == key.0).is_none_or(|m| {
                                        on_page(&painted_now(page, m, *to)) == Some(*rect)
                                    })
                            })
                        })
                });
            // A capture that scrolls the page waits for Chrome's own
            // scroll to be at rest: a wheel turn is animated, and the
            // capture would put the page back where the turn had got to,
            // short of where the view is.
            if let (Some(to), Some(m)) = (shown, scrolls)
                && (m.scroll_y - to).abs() >= 1.0
                && !at_rest
            {
                self.stills_pending = true;
                for (key, mut state, _) in group {
                    state.screenshot_due = Some(now + PEEK_REST);
                    out.push((key, state, None));
                }
                continue;
            }
            if shown.is_none() && outside(&band) {
                if !settled {
                    let last = self.shot_outside.unwrap_or(now);
                    for (key, mut state, _) in group {
                        state.screenshot_due = Some(last + SHOT_SETTLE);
                        out.push((key, state, None));
                    }
                    continue;
                }
                settled = false;
                self.shot_outside = Some(now);
            }
            if crate::trace::on() {
                crate::trace::event(
                    "still_shot",
                    serde_json::json!({"y": band.y, "height": band.height, "boxes": group.len(),
                        "scrolled_to": shown, "nodes": group.iter().map(|g| g.0.0).collect::<Vec<_>>()}),
                );
            }
            let captured = (group.len() > 1).then(|| self.capture_still(band, shown));
            let banded = captured.is_some();
            // A capture Chrome refused is tried again later, for each.
            if matches!(captured, Some(Err(_))) {
                for (key, mut state, _) in group {
                    state.screenshot_due = Some(now + retry_delay(&mut state.screenshot_failures));
                    out.push((key, state, None));
                }
                continue;
            }
            let cut = captured
                .and_then(Result::ok)
                .and_then(|frame| image::load_from_memory(&frame.bytes).ok())
                .map(|image| image.to_rgba8());
            let mut own = 0;
            for (key, mut state, rect) in group {
                let bytes = match &cut {
                    Some(image) => {
                        state.screenshot_due = None;
                        cut_png(image, &band, &rect)
                    }
                    None => None,
                };
                let bytes = match bytes {
                    Some(bytes) => Some(bytes),
                    // Captures by its own box, of a band that could not
                    // be cut, end with the turn's time too.
                    None if !(turn_first && own == 0 && !banded) && over() => {
                        self.stills_pending = true;
                        put_off(&mut out, (key, state, rect));
                        continue;
                    }
                    None => {
                        own += 1;
                        self.screenshot_bytes(rect, &mut state, now, shown)
                            .map(|(bytes, _)| bytes)
                    }
                };
                out.push((key, state, bytes));
            }
        }
        out
    }

    /// Chrome's pixels of `region` for a still: with the page scrolled to
    /// `shown` for the capture when it is given
    /// ([`Engine::capture_shown`]), else wherever the page is, which
    /// lays it out for a larger window when the viewport does not hold
    /// the region. A backend that cannot take it scrolled takes it so.
    fn capture_still(
        &mut self,
        region: Rect,
        shown: Option<f64>,
    ) -> std::io::Result<crate::engine::Frame> {
        let Some(to) = shown else {
            return self.engine.capture_model(TabId(0), region, Format::Png);
        };
        match self.engine.capture_shown(TabId(0), region, to, Format::Png) {
            Err(error) if error.kind() == std::io::ErrorKind::Unsupported => {
                self.engine.capture_model(TabId(0), region, Format::Png)
            }
            taken => taken,
        }
    }

    fn screenshot_bytes(
        &mut self,
        rect: Rect,
        state: &mut StillRecovery,
        now: Instant,
        shown: Option<f64>,
    ) -> Option<(Vec<u8>, StillOrigin)> {
        state.screenshot_due = None;
        let region = Rect::new(
            rect.x,
            rect.y,
            rect.width.min(4000.0),
            rect.height.min(4000.0),
        );
        match self.capture_still(region, shown) {
            Ok(frame) => Some((frame.bytes, StillOrigin::Screenshot)),
            Err(_) => {
                state.screenshot_due = Some(now + retry_delay(&mut state.screenshot_failures));
                None
            }
        }
    }

    /// Put the pictures decoded since the last look on the page, and
    /// publish it again.
    fn take_decoded(&mut self) {
        self.take_decoded_at(Instant::now());
    }

    fn take_decoded_at(&mut self, now: Instant) {
        let mut any = false;
        let mut inline_progress = false;
        while let Ok(((document, key, attempt, origin), picture)) = self.decoded.try_recv() {
            if !self.outstanding.remove(&attempt)
                || self.page.as_ref().map(|p| p.document) != Some(document)
            {
                continue;
            }
            let Some(state) = self.recovery.get_mut(&key) else {
                continue;
            };
            if state.pending.as_ref().map(|(id, source, _)| (*id, *source))
                != Some((attempt, origin))
            {
                continue;
            }
            let (_, _, bytes) = state.pending.take().unwrap();
            // One flat colour where an `<img>` that has its picture is:
            // Chrome had not painted the picture yet (one it has only
            // just loaded, outside its viewport, is decoded when it is
            // first painted). Its pixels are taken again, a few times,
            // before it is taken to show nothing.
            if origin == StillOrigin::Screenshot
                && state.kind == MediaKind::Image
                && state.blanks < BLANK_AGAIN.len()
                && !self.pictures.contains_key(&key)
                && picture.as_ref().is_some_and(flat)
            {
                state.screenshot_due = Some(now + BLANK_AGAIN[state.blanks]);
                state.blanks += 1;
                self.stills.remove(&key);
                any = true;
                crate::trace::event(
                    "still_blank",
                    serde_json::json!({"node": key.0, "again": state.blanks}),
                );
                continue;
            }
            if let Some(picture) = picture {
                if state.kind == MediaKind::Svg {
                    self.svg_accepted.insert(
                        key.0,
                        AcceptedSvg {
                            owner: (document, key.clone(), attempt, origin),
                            bytes: bytes.clone(),
                            picture: picture.clone(),
                        },
                    );
                }
                state.empty = flat(&picture);
                state.shown = Some(origin);
                self.stills.insert(key.clone(), bytes);
                state.screenshot_due = None;
                if origin == StillOrigin::Original {
                    state.original_due = None;
                }
                self.pictures.insert(key, picture);
                any = true;
            } else if origin == StillOrigin::Original {
                // Header recognition did not guarantee valid pixels. Use the
                // guarded screenshot once; this original is not polled again.
                state.original_due = None;
                state.screenshot_due = Some(now);
            } else {
                state.screenshot_due = Some(now + retry_delay(&mut state.screenshot_failures));
            }
        }
        loop {
            let decoded = self
                .inline_loader
                .as_ref()
                .and_then(|loader| loader.take())
                .or_else(|| {
                    self.decoded_inline
                        .try_recv()
                        .ok()
                        .map(|(key, picture)| (key, Some(picture)))
                });
            let Some(((document, src), picture)) = decoded else {
                break;
            };
            inline_progress = true;
            if self.page.as_ref().map(|p| p.document) != Some(document)
                || !self.inline_asked.contains(&src)
            {
                continue;
            }
            let Some(picture) = picture else {
                continue;
            };
            let used: usize = self
                .inline
                .values()
                .map(crate::inline_resources::retained_bytes)
                .sum();
            if used + crate::inline_resources::retained_bytes(&picture) > 32 << 20 {
                continue;
            }
            self.inline.insert(src, picture);
            any = true;
        }
        // Refill admission after every completed attempt, including failures,
        // stale results and pictures rejected by the cache budget. dress_inline
        // retains attempted URLs; progress never makes failures retry in a loop.
        let Some(page) = self.page.clone().filter(|_| any || inline_progress) else {
            return;
        };
        let mut next = (*page).clone();
        for media in &mut next.media {
            let (still, picture) = self.shown(media);
            media.still = still;
            media.picture = picture;
            media.empty = self.ended_empty(media);
            media.captured = media.picture.is_some() && self.captured(media);
        }
        self.dress_inline(&mut next);
        if next != *page {
            self.publish(Arc::new(next), None);
        }
    }

    /// Scroll the page, then say where it is. A document taller than the
    /// one read (a feed that loaded more without a ping yet) is read again
    /// soon.
    fn scroll(&mut self, action: PageAction) -> std::io::Result<()> {
        let action = match action {
            PageAction::Wheel(delta) => match self.keep_casting(delta) {
                Some(held) if held.abs() < 1.0 => None,
                Some(held) => Some(PageAction::Wheel(held)),
                None => Some(PageAction::Wheel(delta)),
            },
            other => Some(other),
        };
        if let Some(action) = action {
            self.engine.act(TabId(0), &action)?;
        }
        // Pictures near the new view, loaded already, are captured first.
        self.stills_pending = true;
        // And no place is shown while the scroll is on its way.
        self.peek.rest = Some(Instant::now() + PEEK_REST);
        self.peek.steady = None;
        self.scroll_seen = None;
        self.scrolled_at = Some(Instant::now());
        if let Ok(metrics) = self.engine.metrics(TabId(0)) {
            let read = self.page.as_ref().map_or(0.0, |p| p.height);
            if metrics.content_height > read + 1.0 {
                self.dirty.get_or_insert_with(Instant::now);
            }
            self.metrics = Some(metrics);
            (self.update)(Update::Metrics(metrics));
        }
        Ok(())
    }

    /// A wheel of `delta` held so the regions playing on screen stay
    /// wholly in Chrome's viewport, when they all fit in it: our view
    /// scrolls in rows, and Chrome's, taller than ours, can follow less
    /// far. A region only partly in Chrome's viewport is not screencast on
    /// its own, and its frames fall back to screenshots. `None`: nothing
    /// plays on screen, or the regions do not fit.
    fn keep_casting(&mut self, delta: f64) -> Option<f64> {
        if !self.frames.on || self.pixels {
            return None;
        }
        let moving: Vec<Rect> = self
            .regions()
            .iter()
            .filter(|r| r.moving())
            .map(|r| r.rect)
            .collect();
        if moving.is_empty() {
            return None;
        }
        let metrics = self.engine.metrics(TabId(0)).ok().or(self.metrics)?;
        let view = metrics.viewport_height;
        let low = moving
            .iter()
            .map(|r| (r.bottom() - view).ceil())
            .fold(f64::MIN, f64::max)
            .max(0.0);
        let high = moving
            .iter()
            .map(|r| r.y.floor())
            .fold(f64::MAX, f64::min)
            .max(0.0);
        if view <= 0.0 || low > high {
            return None;
        }
        let to = (metrics.scroll_y + delta).clamp(low, high);
        Some(to - metrics.scroll_y)
    }

    /// The video regions now, with the busy live canvases (cut from the
    /// screencast as a playing video is).
    fn regions(&self) -> Vec<Region> {
        let Some(page) = &self.page else {
            return Vec::new();
        };
        let live = self.live_canvases(page);
        page.media
            .iter()
            .filter(|m| {
                m.kind == MediaKind::Video
                    || m.kind == MediaKind::Canvas
                        && self.canvases.get(&m.node).is_some_and(|w| w.busy)
            })
            .map(|m| Region {
                node: m.node,
                rect: m.painted_rect(),
                playing: if m.kind == MediaKind::Video {
                    m.playback.is_some_and(|p| p.playing())
                } else {
                    live.iter().any(|(node, _)| *node == m.node)
                },
                on_screen: self.on_screen.contains(&m.node),
                interval: self.intervals.get(&m.node).copied(),
            })
            .collect()
    }

    /// The canvases live now: those the view shows, at most
    /// [`MAX_LIVE_CANVASES`], nearest Chrome's view first.
    fn live_canvases(&self, page: &Page) -> Vec<(NodeId, Rect)> {
        let view = self.metrics.map_or(0.0, |m| m.scroll_y);
        let mut live: Vec<(NodeId, Rect)> = page
            .media
            .iter()
            .filter(|m| m.kind == MediaKind::Canvas && self.on_screen.contains(&m.node))
            .filter(|m| m.rect.width >= 4.0 && m.rect.height >= 4.0)
            .map(|m| (m.node, m.painted_rect()))
            .collect();
        live.sort_by(|a, b| (a.1.y - view).abs().total_cmp(&(b.1.y - view).abs()));
        live.truncate(MAX_LIVE_CANVASES);
        live
    }

    /// Capture each live canvas whose time has come, and send its pixels
    /// as a frame when they changed. A canvas no longer live stops.
    fn poll_canvases(&mut self) {
        let Some(page) = self.page.clone() else {
            return;
        };
        let live = self.live_canvases(&page);
        let stopped: Vec<NodeId> = self
            .canvases
            .iter()
            .filter(|(node, _)| !live.iter().any(|(l, _)| l == *node))
            .map(|(node, _)| *node)
            .collect();
        for node in stopped {
            if let Some(watch) = self.canvases.remove(&node)
                && watch.moving
            {
                (self.update)(Update::Still(node));
            }
        }
        let now = Instant::now();
        for (node, rect) in live {
            let watch = self.canvases.entry(node).or_default();
            if watch.busy || watch.due.is_some_and(|due| now < due) {
                continue;
            }
            watch.due = Some(now + CANVAS_POLL);
            let Some(pixels) = self.capture_pixels(rect, Format::Png) else {
                continue;
            };
            if self.observe(node, rect, &pixels, now) {
                let seq = self.frames.number();
                (self.update)(Update::Frame(Arc::new(VideoFrame { node, pixels, seq })));
            }
        }
    }

    /// Note a capture of canvas `node` at `now`: whether its pixels
    /// changed since the last, and when it is captured next. One that
    /// changed at every capture for [`CANVAS_BUSY`] and is big turns busy;
    /// one that held still for [`CANVAS_QUIET`] captures slows down, and
    /// stops being busy.
    fn observe(
        &mut self,
        node: NodeId,
        rect: Rect,
        pixels: &rich_embed::RgbFrame,
        now: Instant,
    ) -> bool {
        let hash = {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            std::hash::Hash::hash(
                &(pixels.width(), pixels.height(), &pixels.rgb()),
                &mut hasher,
            );
            std::hash::Hasher::finish(&hasher)
        };
        let interval = self.intervals.get(&node).copied().unwrap_or_default();
        let watch = self.canvases.entry(node).or_default();
        let first = watch.hash.is_none();
        let changed = watch.hash != Some(hash);
        watch.hash = Some(hash);
        let mut busy = false;
        if changed && !first {
            watch.unchanged = 0;
            let since = *watch.changing_since.get_or_insert(now);
            busy = !watch.busy && now.duration_since(since) >= CANVAS_BUSY;
        } else if !changed {
            watch.unchanged = watch.unchanged.saturating_add(1);
            watch.changing_since = None;
            if watch.unchanged >= CANVAS_QUIET {
                watch.busy = false;
            }
        }
        let busy = busy && self.big(rect);
        let watch = self.canvases.entry(node).or_default();
        watch.busy |= busy;
        let every = if watch.unchanged >= CANVAS_QUIET {
            CANVAS_IDLE
        } else {
            CANVAS_POLL
        };
        watch.due = Some(now + every.max(interval));
        watch.moving |= changed;
        changed
    }

    /// Whether `rect` is bigger than a quarter of Chrome's viewport (read
    /// when it was not yet).
    fn big(&mut self, rect: Rect) -> bool {
        if self.metrics.is_none() {
            self.metrics = self.engine.metrics(TabId(0)).ok();
        }
        let width = self.page.as_ref().map_or(0.0, |p| p.width);
        let Some(height) = self.metrics.map(|m| m.viewport_height) else {
            return false;
        };
        rect.width * rect.height * 4.0 >= width * height
    }

    /// Hand a frame cut or captured for a region to the app: a canvas's
    /// only when its pixels changed.
    fn deliver(&mut self, video: VideoFrame, now: Instant) {
        let canvas = self.page.as_ref().and_then(|p| {
            p.media
                .iter()
                .find(|m| m.node == video.node && m.kind == MediaKind::Canvas)
                .map(|m| m.painted_rect())
        });
        if let Some(rect) = canvas
            && !self.observe(video.node, rect, &video.pixels, now)
        {
            return;
        }
        if crate::trace::on() {
            crate::trace::event(
                "frame",
                serde_json::json!({"node": video.node, "seq": video.seq,
                    "w": video.pixels.width(), "h": video.pixels.height()}),
            );
        }
        (self.update)(Update::Frame(Arc::new(video)));
    }

    /// Show or leave the pixel view: the screencast runs for it at full
    /// scale, or stops, and the video regions' pacing starts again.
    fn set_pixels(&mut self, on: bool) {
        if on == self.pixels {
            // Asked again while it shows: the view dropped its tiles (a
            // new document's first reading came after its first frame), and
            // a page that paints nothing more would stay blank. The frame
            // kept, which is of this document, is shown again.
            if on && let Some(frame) = self.screen_last.clone() {
                (self.update)(Update::Screen(frame));
            }
            return;
        }
        self.screen_last = None;
        self.pixels = on;
        if on {
            // The pixel view shows the whole viewport, or theatre mode's
            // box of it.
            self.set_area(self.theatre);
            let _ = self.engine.set_screencast_scale(TabId(0), self.pixel_scale);
            // Every pixel as painted: the view sends only the rows that
            // changed, and JPEG's blocks differ once the page scrolls.
            let _ = self.engine.set_screencast_lossless(TabId(0), true);
            self.pixels_cast = self.engine.set_screencast(TabId(0), true).is_ok();
            self.scale_given = self.pixel_scale;
            self.screen_at = None;
        } else {
            // The views that draw pictures from the model want their stills.
            self.stills_pending = true;
            let _ = self.engine.set_screencast_lossless(TabId(0), false);
            if self.pixels_cast {
                let _ = self.engine.set_screencast(TabId(0), false);
            }
            self.pixels_cast = false;
            // The regions' screencast is planned afresh.
            self.frames = Frames::default();
            self.last_frame = None;
        }
    }

    /// The pixel view's frame, when one is due and the browser has one.
    fn screen(&mut self) {
        let now = Instant::now();
        if self
            .screen_at
            .is_some_and(|at| now.duration_since(at) < SCREEN_EVERY)
        {
            return;
        }
        self.screen_at = Some(now);
        if let Some(frame) = self.engine.screencast_frame(TabId(0)) {
            let frame = Arc::new(frame);
            self.screen_last = Some(frame.clone());
            (self.update)(Update::Screen(frame));
        }
    }

    /// Run the screencast while a region plays on screen, and send each
    /// region's frames when they are due.
    fn video(&mut self) {
        let regions = self.regions();
        let now = Instant::now();
        let plan = self.frames.plan(&regions, now);
        // The scale and the area first, so the screencast starts at them.
        let casting = self.frames.on || plan.screencast == Some(true);
        if self.scale != self.scale_given && casting {
            self.scale_given = self.scale;
            let _ = self.engine.set_screencast_scale(TabId(0), self.scale);
        }
        if plan.screencast == Some(true) {
            self.cast.since = Some(now);
        }
        // Stalled: frames stopped while it plays. Cast the viewport again.
        let stalled = self.stalled(&regions, now);
        let held = self.cast.viewport_until.is_some_and(|until| now < until);
        let area = if casting && plan.screencast != Some(false) && !stalled && !held {
            crate::video::screencast_area(&regions, self.chrome_view(now))
        } else {
            None
        };
        self.set_area(area);
        if let Some(on) = plan.screencast {
            if crate::trace::on() {
                // Why the screencast starts or stops: each video region's
                // state (#890: frames that never start on a busy page).
                let why: Vec<_> = regions
                    .iter()
                    .map(|r| {
                        serde_json::json!({"node": r.node, "playing": r.playing,
                            "on_screen": r.on_screen, "empty": r.rect.is_empty()})
                    })
                    .collect();
                crate::trace::event("cast_on", serde_json::json!({"on": on, "regions": why}));
            }
            let _ = self.engine.set_screencast(TabId(0), on);
            self.last_frame = on.then_some(now);
        } else if stalled {
            if crate::trace::on() {
                crate::trace::event("stall", serde_json::json!({}));
            }
            let _ = self.engine.set_screencast(TabId(0), false);
            let _ = self.engine.set_screencast(TabId(0), true);
            self.cast.since = Some(now);
            self.cast.viewport_until = Some(now + STALL_HOLD);
            self.last_frame = Some(now);
        }
        for node in plan.stopped {
            (self.update)(Update::Still(node));
        }
        self.refresh_paused(&regions);
        if !plan.due {
            return;
        }
        let at = crate::trace::start();
        let frame = self.engine.screencast_frame(TabId(0));
        if frame.is_some() {
            self.last_frame = Some(now);
        }
        if let Some(f) = frame.as_ref().filter(|_| crate::trace::on()) {
            crate::trace::event(
                "cast",
                serde_json::json!({"take_ms": crate::trace::ms(at),
                    "w": f.pixels.width(), "h": f.pixels.height()}),
            );
        }
        // No new frame for a while: what Chrome's viewport does not hold
        // is not painted there, so it is captured on its own.
        let quiet = self
            .last_frame
            .is_none_or(|at| now.duration_since(at) >= QUIET);
        self.starved = frame.is_none() && !quiet;
        if self.starved {
            return;
        }
        let (cut, missing) = self.frames.cut(&regions, frame.as_ref(), now);
        for video in cut {
            self.shown_time.remove(&video.node);
            self.deliver(video, now);
        }
        // A fresh viewport frame can still hold only part of a region the
        // adapted view shows. Capture that whole region through the model's
        // guarded path; waiting for a quiet screencast would starve it forever.
        self.capture_regions(&missing, now);
    }

    /// Whether the frames stopped while a region plays on screen: none of
    /// them for [`STALL`] (or three of its intervals, when slower) since
    /// its last frame or since the screencast last started, whichever is
    /// later. A region whose element waits for data is not stalled.
    fn stalled(&self, regions: &[Region], now: Instant) -> bool {
        let Some(since) = self.cast.since.filter(|_| self.frames.on) else {
            return false;
        };
        let waiting = |node: NodeId| {
            self.page.as_ref().is_some_and(|p| {
                p.media
                    .iter()
                    .any(|m| m.node == node && m.playback.is_some_and(|p| p.ready < 3))
            })
        };
        regions
            .iter()
            .filter(|r| r.moving() && !waiting(r.node))
            .any(|r| {
                let last = self.frames.taken(r.node).map_or(since, |t| t.max(since));
                let limit = STALL.max(3 * r.interval.unwrap_or_default());
                now.duration_since(last) >= limit
            })
    }

    /// Chrome's viewport in the document's CSS pixels, if known. While the
    /// screencast runs it is looked at again every [`PLAYBACK`]: a page
    /// that scrolls itself moves Chrome's viewport off the area, or onto it.
    fn chrome_view(&mut self, now: Instant) -> Option<Rect> {
        let stale = self
            .view_at
            .is_none_or(|at| now.duration_since(at) >= PLAYBACK);
        if stale {
            self.view_at = Some(now);
            if let Ok(metrics) = self.engine.metrics(TabId(0)) {
                self.metrics = Some(metrics);
            }
        }
        let m = self.metrics?;
        let width = self
            .view_width
            .or_else(|| self.page.as_ref().map(|p| p.width))?;
        Some(Rect::new(0.0, m.scroll_y, width, m.viewport_height))
    }

    /// Ask the engine to screencast `area` (`None`: the viewport) when it
    /// is not what it was last asked; a box that moved less than a pixel
    /// keeps its area, so a reading's rounding never restarts the cast.
    fn set_area(&mut self, area: Option<Rect>) {
        let same = match (area, self.area_given) {
            (Some(a), Some(b)) => {
                (a.x - b.x).abs() < 1.0
                    && (a.y - b.y).abs() < 1.0
                    && (a.width - b.width).abs() < 1.0
                    && (a.height - b.height).abs() < 1.0
            }
            (a, b) => a.is_none() && b.is_none(),
        };
        if same {
            return;
        }
        if crate::trace::on() {
            crate::trace::event(
                "area",
                serde_json::json!({"area": area.map(|r| [r.x, r.y, r.width, r.height])}),
            );
        }
        self.area_given = area;
        let _ = self.engine.set_screencast_area(TabId(0), area);
    }

    /// Whether a reading the page pinged for may run now (see
    /// [`ping_read_gap`]).
    fn ping_due(&self, now: Instant) -> bool {
        let Some(since) = self.dirty else {
            return false;
        };
        let held = self
            .last_read
            .is_some_and(|(end, cost)| now < end + ping_read_gap(cost, self.frames.on));
        now.duration_since(since) >= DEBOUNCE && !held
    }

    /// Whether video frames may be cut and captured now: with a model of
    /// this document (none asked for or refused). A change the page pinged
    /// waits its turn ([`ping_read_gap`]) without stopping the frames: a
    /// player's own clock pings several times a second, and the frames
    /// would stop with it. The engine still checks each frame's document
    /// and viewport.
    fn video_may_run(&self, read_now: bool) -> bool {
        !read_now && !self.refused && self.page.is_some() && !self.pixels
    }

    /// How long the tab may wait for a command before it looks at its
    /// engine again: until the next video frame is due (so frames are
    /// taken on their slots, not on the tick after), a moment while a due
    /// frame has not come, else the tick.
    fn wait(&self) -> Duration {
        // A reading is out on the reader's thread: its page is taken soon
        // after it comes.
        let frames = self.wait_for_frames();
        if self.aside.out.is_some() {
            frames.min(READ_POLL)
        } else {
            frames
        }
    }

    /// How long until the frames want the tab again.
    fn wait_for_frames(&self) -> Duration {
        if self.pixels {
            return SCREEN_EVERY.min(TICK);
        }
        if !self.frames.on {
            return TICK;
        }
        if self.starved {
            return FRAME_POLL;
        }
        self.frames
            .next_due(&self.regions(), Instant::now())
            .map_or(TICK, |due| due.min(TICK))
    }

    /// Frames of regions taken with a capture of each.
    fn capture_regions(&mut self, regions: &[Region], now: Instant) {
        for region in regions {
            let at = crate::trace::start();
            let pixels = self.capture_pixels(region.rect, Format::Jpeg);
            if crate::trace::on() {
                crate::trace::event(
                    "capture",
                    serde_json::json!({"node": region.node, "ms": crate::trace::ms(at),
                        "ok": pixels.is_some()}),
                );
            }
            if let Some(pixels) = pixels {
                let video = self.frames.stamp(region.node, pixels, now);
                self.deliver(video, now);
            }
        }
    }

    /// Chrome's pixels of `rect`, as RGB: JPEG for a video's frame, PNG
    /// for a canvas's (its edges and text kept, and its bytes the same
    /// while its pixels are).
    fn capture_pixels(&mut self, rect: Rect, format: Format) -> Option<rich_embed::RgbFrame> {
        let region = Rect::new(
            rect.x,
            rect.y,
            rect.width.min(4000.0),
            rect.height.min(4000.0),
        );
        let frame = self.engine.capture_model(TabId(0), region, format).ok()?;
        let image = image::load_from_memory(&frame.bytes).ok()?.to_rgb8();
        rich_embed::RgbFrame::new(image.width(), image.height(), image.into_raw())
    }

    /// A paused region on screen whose time moved (a seek) gets one new
    /// frame, so the picture shows where it went.
    fn refresh_paused(&mut self, regions: &[Region]) {
        let Some(page) = self.page.clone() else {
            return;
        };
        for region in regions.iter().filter(|r| r.on_screen && !r.playing) {
            let Some(time) = page
                .media
                .iter()
                .find(|m| m.node == region.node)
                .and_then(|m| m.playback)
                .map(|p| p.time)
            else {
                continue;
            };
            let shown = *self.shown_time.entry(region.node).or_insert(time);
            if (shown - time).abs() > 0.01 {
                self.shown_time.insert(region.node, time);
                self.capture_regions(std::slice::from_ref(region), Instant::now());
            }
        }
    }

    /// A command that failed because the browser stopped, or its page
    /// crashed, says so, and what brings it back: not that the page is not
    /// ready, or what DevTools said.
    fn explain(&self, refusal: Refusal) -> Refusal {
        if let Refusal::Conflict { .. } = refusal {
            return refusal;
        }
        let state = self.engine.state(TabId(0));
        match state.error {
            Some(error) => Refusal::Failed(format!(
                "{} Reload restarts it.",
                crate::clean::stopped(&error)
            )),
            None if state.crashed => {
                Refusal::Failed(format!("{}. Reload brings it back.", crate::clean::CRASHED))
            }
            None => refusal,
        }
    }

    fn run_command(&mut self, command: Command) -> Result<(), Refusal> {
        let failed = |e: std::io::Error| Refusal::Failed(crate::clean::engine_error(&e));
        match command {
            Command::Open(url) if url == crate::about::ADDRESS => {
                // The about page, with the browser's own codec answers.
                let answers = self
                    .engine
                    .can_play(TabId(0), &crate::about::types())
                    .map_err(failed)?;
                let product = self.engine.product(TabId(0));
                (self.update)(Update::About { answers, product });
                Ok(())
            }
            Command::Open(url) => {
                self.asked = Some(url.clone());
                self.engine.open(TabId(0), &url).map_err(failed)
            }
            Command::History(step) => {
                // Back and forward go to entries Chrome keeps the address
                // of; a reload tries the same address again.
                if step != HistoryStep::Reload {
                    self.asked = None;
                }
                self.engine.history(TabId(0), step).map_err(failed)
            }
            Command::Resize(columns, rows) => {
                self.view_width = Some(f64::from(columns) * f64::from(crate::cdp::CELL.0));
                self.engine.resize(columns, rows).map_err(failed)
            }
            Command::Scroll(y) => self.scroll(PageAction::ScrollTo(y)).map_err(failed),
            Command::Wheel(delta) => self.scroll(PageAction::Wheel(delta)).map_err(failed),
            Command::LoadMore => self.scroll(PageAction::ScrollTo(f64::MAX)).map_err(failed),
            Command::Refresh => {
                self.read();
                Ok(())
            }
            Command::TabShow { from, tab, url } => {
                // The page in front is `from`'s, whatever tab had it.
                let front = self.engine.tab_front();
                self.tab_pages.retain(|(_, page)| *page != front);
                self.tab_pages.push((from, front));
                let known = self.tab_pages.iter().position(|(id, _)| *id == tab);
                let shown = match known {
                    Some(at) => {
                        let (id, page) = self.tab_pages.remove(at);
                        match self.engine.tab_switch(page) {
                            Ok(()) => {
                                self.tab_pages.push((id, page));
                                Ok(())
                            }
                            // Its page went (the browser restarted, and
                            // every background page with it): by its
                            // address, in a page of its own. The other
                            // tabs are addresses again too.
                            Err(_) => {
                                let front = self.engine.tab_front();
                                self.tab_pages.retain(|(_, page)| *page == front);
                                self.engine.tab_open(&url).map(|page| {
                                    self.tab_pages.push((tab, page));
                                })
                            }
                        }
                    }
                    None => self.engine.tab_open(&url).map(|page| {
                        self.tab_pages.push((tab, page));
                    }),
                };
                // Whatever page is in front now, it is not the one last
                // read: a reading still out is the page left's, the next
                // is another document, and it is published even when it
                // equals the last one (two tabs at one address).
                self.aside.left = self.aside.out.is_some();
                self.aside.another = true;
                self.page = None;
                self.source = None;
                // The pixel view's last frame was the page left's: it is
                // not shown again for this one. Theatre mode's box was of
                // that page too; the whole viewport is cast again.
                self.screen_last = None;
                self.screen_at = None;
                if self.theatre.take().is_some() && self.pixels {
                    self.set_area(None);
                }
                match shown {
                    Ok(()) => {
                        // The pages kept are bounded: the one longest in
                        // the background ends, and its tab is an address
                        // again.
                        while self.tab_pages.len() > MAX_LIVE_TABS {
                            let (_, page) = self.tab_pages.remove(0);
                            let _ = self.engine.tab_close(page);
                        }
                        (self.update)(Update::Tabs(
                            self.tab_pages.iter().map(|(id, _)| *id).collect(),
                        ));
                        // The page in front is another document: it is
                        // read as soon as the engine gives a reading (its
                        // viewport applied), and until then again and
                        // again, since a page that sits still sends no
                        // ping to ask for one. The tab does not wait here
                        // for a reading of the page left that is still
                        // under way: that one is dropped when it comes.
                        self.asked = None;
                        self.dirty = Some(
                            Instant::now()
                                .checked_sub(Duration::from_secs(1))
                                .unwrap_or_else(Instant::now),
                        );
                        Ok(())
                    }
                    // An engine with one page: the tab is gone to by its
                    // address.
                    Err(e) if e.kind() == std::io::ErrorKind::Unsupported => {
                        self.tab_pages.clear();
                        (self.update)(Update::Tabs(Vec::new()));
                        self.asked = Some(url.clone());
                        self.engine.open(TabId(0), &url).map_err(failed)
                    }
                    Err(e) => {
                        (self.update)(Update::Tabs(
                            self.tab_pages.iter().map(|(id, _)| *id).collect(),
                        ));
                        Err(failed(e))
                    }
                }
            }
            Command::TabClose(tab) => {
                let front = self.engine.tab_front();
                if let Some(at) = self
                    .tab_pages
                    .iter()
                    .position(|(id, page)| *id == tab && *page != front)
                {
                    let (_, page) = self.tab_pages.remove(at);
                    let _ = self.engine.tab_close(page);
                    (self.update)(Update::Tabs(
                        self.tab_pages.iter().map(|(id, _)| *id).collect(),
                    ));
                }
                Ok(())
            }
            Command::ScrollBox { document, node, by } => {
                let page = self
                    .read_for_action()
                    .ok_or_else(|| Refusal::Stale("The page is not ready.".into()))?;
                if page.document != document {
                    return Err(Refusal::Stale(
                        "Stale document: the tab went to another page.".into(),
                    ));
                }
                if !page.shelves.iter().any(|s| s.node == node) {
                    return Err(Refusal::Stale("That shelf is gone from the page.".into()));
                }
                self.engine
                    .act(TabId(0), &PageAction::ScrollBox { node, by })
                    .map_err(failed)?;
                // Its items moved, with no change to the DOM: read it
                // again, and capture the pictures that came into view.
                self.stills_pending = true;
                self.read();
                Ok(())
            }
            Command::Pixels(on) => {
                self.set_pixels(on);
                Ok(())
            }
            Command::Density(scale) => self
                .engine
                .set_device_scale(TabId(0), scale)
                .map_err(failed),
            Command::FindText(query) => {
                // An engine that cannot say leaves the model's estimate.
                if let Ok(places) = self.engine.find_text(TabId(0), &query) {
                    (self.update)(Update::Found { query, places });
                }
                Ok(())
            }
            Command::Theatre(area) => {
                self.theatre = area;
                if self.pixels {
                    self.set_area(area);
                    self.screen_last = None;
                }
                Ok(())
            }
            Command::PixelScale(scale) => {
                self.pixel_scale = scale.clamp(0.05, 1.0);
                if self.pixels {
                    let _ = self.engine.set_screencast_scale(TabId(0), self.pixel_scale);
                    self.scale_given = self.pixel_scale;
                }
                Ok(())
            }
            Command::Point { x, y } => self
                .engine
                .act(TabId(0), &PageAction::ClickPoint { x, y })
                .map_err(failed),
            Command::Key(key) => self
                .engine
                .act(TabId(0), &PageAction::Key(key))
                .map_err(failed),
            Command::Type(text) => self
                .engine
                .act(TabId(0), &PageAction::InsertText(text))
                .map_err(failed),
            Command::Pictures(waiting) => {
                self.peek.wanted = waiting.into_iter().collect();
                if crate::trace::on() {
                    let mut nodes: Vec<_> = self.peek.wanted.iter().copied().collect();
                    nodes.sort_unstable();
                    crate::trace::event("pictures_waiting", serde_json::json!({"nodes": nodes}));
                }
                // The view moved, or a picture came: it rests first.
                self.peek.rest = Some(Instant::now() + PEEK_REST);
                self.stills_pending |= !self.peek.wanted.is_empty();
                Ok(())
            }
            Command::Regions {
                on_screen,
                intervals,
                scale,
            } => {
                self.on_screen = on_screen.into_iter().collect();
                if crate::trace::on() {
                    let mut nodes: Vec<_> = self.on_screen.iter().copied().collect();
                    nodes.sort_unstable();
                    crate::trace::event("on_screen", serde_json::json!({"nodes": nodes}));
                }
                self.intervals = intervals.into_iter().collect();
                self.scale = scale;
                Ok(())
            }

            Command::Media { document, node, op } => {
                let page = self
                    .read_for_action()
                    .ok_or_else(|| Refusal::Stale("The page is not ready.".into()))?;
                if page.document != document {
                    return Err(Refusal::Stale(
                        "Stale document: the tab went to another page.".into(),
                    ));
                }
                if !page
                    .media
                    .iter()
                    .any(|m| m.node == node && m.playback.is_some())
                {
                    return Err(Refusal::Stale(
                        "That video or audio is gone from the page.".into(),
                    ));
                }
                self.engine
                    .act(TabId(0), &PageAction::Media { node, op })
                    .map_err(failed)
            }
            Command::ClickAt {
                document,
                node,
                x,
                y,
            } => {
                let page = self
                    .read_for_action()
                    .ok_or_else(|| Refusal::Stale("The page is not ready.".into()))?;
                if page.document != document {
                    return Err(Refusal::Stale(
                        "Stale document: the tab went to another page.".into(),
                    ));
                }
                if !page.media.iter().any(|m| m.node == node) {
                    return Err(Refusal::Stale("That picture is gone from the page.".into()));
                }
                self.engine
                    .act(TabId(0), &PageAction::ClickAt { node, x, y })
                    .map_err(failed)
            }
            Command::Act { binding, intent } => {
                let page = self
                    .read_for_action()
                    .ok_or_else(|| Refusal::Stale("The page is not ready.".into()))?;
                let control = page.check(&binding).map_err(Refusal::Stale)?;
                guard(control, &intent)?;
                self.engine
                    .act(TabId(0), &action(control, &intent))
                    .map_err(failed)
            }
            Command::Activate { role, name, nth } => {
                let page = self
                    .read_for_action()
                    .ok_or_else(|| Refusal::Stale("The page is not ready.".into()))?;
                let found = page.find(&role, &name);
                let control = found.get(nth).ok_or_else(|| {
                    Refusal::Unavailable(if found.is_empty() {
                        format!("No {role} named {name:?} on this page.")
                    } else {
                        format!("Only {} {role}s named {name:?} on this page.", found.len())
                    })
                })?;
                let intent = if control.role.is_text() {
                    Intent::Focus
                } else {
                    Intent::Click
                };
                guard(control, &intent)?;
                self.engine
                    .act(TabId(0), &action(control, &intent))
                    .map_err(failed)
            }
        }
    }
}

/// At most this many sources of small pictures in lines are read.
const MAX_INLINE: usize = 512;

/// What a still is kept by: the node, its address, its size and its
/// content's revision (a drawing's).
type StillKey = (NodeId, String, u64, u64, u64);
/// Bytes to decode, by what asks for them.
type ToDecode<K> = Sender<(K, Arc<[u8]>)>;
/// A still for the decoder thread.
type StillAttempt = (u64, StillKey, u64, StillOrigin);
type Job = (StillAttempt, Arc<[u8]>);
type StillCompletion = (StillAttempt, Option<Picture>);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StillOrigin {
    Original,
    Screenshot,
}

struct AcceptedSvg {
    owner: StillAttempt,
    bytes: Arc<[u8]>,
    picture: Picture,
}

fn same_svg_identity(a: &StillKey, b: &StillKey) -> bool {
    (a.0, &a.1, a.2, a.3) == (b.0, &b.1, b.2, b.3)
}

struct StillRecovery {
    kind: MediaKind,
    started: bool,
    pending: Option<(u64, StillOrigin, Arc<[u8]>)>,
    original_due: Option<Instant>,
    screenshot_due: Option<Instant>,
    original_failures: u8,
    screenshot_failures: u8,
    /// The captures of it that were one flat colour and were taken
    /// again ([`BLANK_AGAIN`]).
    blanks: usize,
    /// Where its box was when Chrome's pixels of it were last taken, and
    /// the reading the box was from.
    shot: Option<(Rect, u64)>,
    /// The times its pixels were taken again because its box had moved
    /// by the next reading ([`RETAKES`]).
    retakes: u8,
    /// Its load ended with nothing to show ([`Media::empty`]).
    empty: bool,
    /// Where the picture shown came from ([`Media::captured`]).
    shown: Option<StillOrigin>,
}

/// Whether `picture` shows nothing: every pixel transparent, or every
/// pixel the same colour. An animation is taken to show something.
fn flat(picture: &Picture) -> bool {
    if picture.frames().is_some_and(|frames| frames.len() > 1) {
        return false;
    }
    let rgba = picture.image().rgba();
    let pixels = rgba.as_chunks::<4>().0;
    let Some(first) = pixels.first() else {
        return true;
    };
    pixels.iter().all(|p| p[3] == 0) || pixels.iter().all(|p| p == first)
}

impl StillRecovery {
    fn new(kind: MediaKind) -> Self {
        Self {
            kind,
            started: false,
            pending: None,
            original_due: None,
            screenshot_due: None,
            original_failures: 0,
            screenshot_failures: 0,
            blanks: 0,
            shot: None,
            retakes: 0,
            empty: false,
            shown: None,
        }
    }

    fn due(&self, now: Instant) -> bool {
        self.pending.is_none()
            && (self.original_due.is_some_and(|due| due <= now)
                || self.screenshot_due.is_some_and(|due| due <= now))
    }
}

/// How long after a capture of an `<img>` came out one flat colour its
/// pixels are taken again, each time it does: then it shows nothing.
/// Once: taken in the viewport, a picture is seldom not painted yet, and
/// one that is flat for good (a slide out of its carousel's box) costs
/// one capture more, not many.
const BLANK_AGAIN: [Duration; 1] = [Duration::from_millis(600)];

/// The most times a picture's pixels are taken again because its box
/// had moved by the next reading.
const RETAKES: u8 = 2;

/// How long after Chrome's pixels were taken outside its viewport the
/// next such capture waits: a page that lays itself out again for the
/// capture says it changed within this (its ping is 50 ms late), and the
/// stills then wait for its reading.
const SHOT_SETTLE: Duration = Duration::from_millis(150);

/// How far from the view's top, in CSS pixels, a picture the browser put
/// off is asked for: about three views.
const WAKE_WITHIN: f64 = 2400.0;

/// The tallest band of the page captured at once for the stills in it,
/// in CSS pixels: about two views.
const SHOT_BAND: f64 = 1600.0;

/// Whether the box `rect` of the picture `node` lies under a fixed or
/// sticky layer of `page` that it is not in, as the layer is painted with
/// Chrome scrolled to `scroll`: a fixed layer keeps its place on screen;
/// a sticky one keeps to the top of the screen once scrolled past (its
/// containing block, which may end it sooner, is not known here).
fn under_a_layer(page: &Page, scroll: f64, node: NodeId, rect: &Rect) -> bool {
    use crate::model::Place;
    let read = page
        .media
        .iter()
        .find(|m| m.node == node)
        .map(|m| m.painted_rect());
    let layered = page.blocks.iter().any(|b| {
        b.node == node || matches!(b.kind, BlockKind::Media(i) if page.media[i].node == node)
    } && b.stack.layer.is_some());
    page.layers.iter().any(|layer| {
        // (A layer as tall as the screen is the page's own shell or a
        // dialog's backdrop, often transparent: not taken to hide all.)
        let tall = page.view_height > 0.0 && layer.rect.height >= 0.9 * page.view_height;
        if layer.place == Place::Off || tall || layer.rect.width <= 0.0 || layer.rect.height <= 0.0
        {
            return false;
        }
        // A picture in the layer is part of what it paints.
        let within = |r: &Rect| {
            r.x >= layer.rect.x - 1.0
                && r.y >= layer.rect.y - 1.0
                && r.right() <= layer.rect.right() + 1.0
                && r.bottom() <= layer.rect.bottom() + 1.0
        };
        if layered && read.is_some_and(|r| within(&r)) {
            return false;
        }
        let top = layer_top(page, layer, scroll);
        let painted = Rect::new(layer.rect.x, top, layer.rect.width, layer.rect.height);
        painted.x < rect.right()
            && rect.x < painted.right()
            && painted.y < rect.bottom()
            && rect.y < painted.bottom()
    })
}

/// Where `layer`'s top is painted, in the document's pixels, with Chrome
/// scrolled to `scroll`: a fixed layer keeps its place on screen; a
/// sticky one keeps to the top of the screen once scrolled past (its
/// containing block, which may end it sooner, is not known here); a
/// dialog in the page's flow, neither, scrolls with the page and stays
/// where it was read.
fn layer_top(page: &Page, layer: &crate::model::Layer, scroll: f64) -> f64 {
    if layer.fixed {
        layer.rect.y - page.scroll_y + scroll
    } else if layer.sticky {
        layer.rect.y.max(scroll)
    } else {
        layer.rect.y
    }
}

/// Where Chrome paints `media` with the page scrolled to `scroll`: a
/// picture in a fixed or sticky layer (a top bar's logo and icons) moves
/// with its layer, so its pixels are taken where the layer is painted
/// now, not where the page was read. (Taken where it was read, scrolled,
/// a sticky header's icons were the page's ground under them: one flat
/// colour, so nothing, and the bar's pictures were lost.)
fn painted_now(page: &Page, media: &Media, scroll: f64) -> Rect {
    let rect = media.painted_rect();
    let layer = page
        .blocks
        .iter()
        .find(|b| matches!(b.kind, BlockKind::Media(i) if page.media[i].node == media.node))
        .and_then(|b| b.stack.layer)
        .and_then(|l| page.layers.get(l))
        .filter(|l| l.place != crate::model::Place::Off);
    match layer {
        Some(layer) => {
            let dy = layer_top(page, layer, scroll) - layer.rect.y;
            Rect::new(rect.x, rect.y + dy, rect.width, rect.height)
        }
        None => rect,
    }
}

/// Where the page is scrolled so its viewport holds all of `band` for a
/// capture: where it is, when it holds it already; else with the band in
/// the viewport's middle, as far as the document's ends allow. `None`
/// when no scroll shows all of it (a band taller than the viewport, or
/// past the document's end).
fn scroll_to_show(metrics: &Metrics, band: &Rect) -> Option<f64> {
    let (top, height) = (metrics.scroll_y, metrics.viewport_height);
    if band.height > height {
        return None;
    }
    if band.y >= top && band.bottom() <= top + height {
        return Some(top);
    }
    let last = (metrics.content_height - height).max(0.0);
    let to = (band.y + band.height / 2.0 - height / 2.0)
        .clamp(0.0, last)
        .round();
    (band.y >= to && band.bottom() <= to + height).then_some(to)
}

/// The part of `rect` on the page, right of and below its origin, where
/// Chrome can capture it; `None` when none of it is.
fn on_page(rect: &Rect) -> Option<Rect> {
    let (x, y) = (rect.x.max(0.0), rect.y.max(0.0));
    let (width, height) = (rect.right() - x, rect.bottom() - y);
    (width > 0.0 && height > 0.0).then(|| Rect::new(x, y, width, height))
}

/// The smallest box that holds both.
fn union_of(a: &Rect, b: &Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect::new(
        x,
        y,
        a.right().max(b.right()) - x,
        a.bottom().max(b.bottom()) - y,
    )
}

/// The part of `image`, a capture of `band`, that is `rect`, as a PNG.
/// `None` when it is empty or cannot be encoded.
fn cut_png(image: &image::RgbaImage, band: &Rect, rect: &Rect) -> Option<Vec<u8>> {
    if band.width <= 0.0 || band.height <= 0.0 {
        return None;
    }
    let (sx, sy) = (
        f64::from(image.width()) / band.width,
        f64::from(image.height()) / band.height,
    );
    let x = (((rect.x - band.x) * sx).round().max(0.0) as u32).min(image.width());
    let y = (((rect.y - band.y) * sy).round().max(0.0) as u32).min(image.height());
    let width = ((rect.width.min(4000.0) * sx).round() as u32).min(image.width() - x);
    let height = ((rect.height.min(4000.0) * sy).round() as u32).min(image.height() - y);
    if width == 0 || height == 0 {
        return None;
    }
    let part = image::imageops::crop_imm(image, x, y, width, height).to_image();
    let mut bytes = Vec::new();
    part.write_to(
        &mut std::io::Cursor::new(&mut bytes),
        image::ImageFormat::Png,
    )
    .ok()?;
    Some(bytes)
}

fn retry_delay(failures: &mut u8) -> Duration {
    let delay = [
        Duration::from_millis(500),
        Duration::from_secs(2),
        Duration::from_secs(8),
        Duration::from_secs(30),
    ][usize::from((*failures).min(3))];
    *failures = failures.saturating_add(1);
    delay
}

/// Whether rs-rich-art can decode `bytes`: a format it recognises *and*
/// reads (PNG, JPEG, GIF, WebP). An SVG or an AVIF (which Chrome asks for,
/// and sites such as The Guardian serve it) gets a still of Chrome's pixels
/// instead; taken as decodable, it failed on the decoder thread and the
/// picture never came.
fn decodable(bytes: &[u8]) -> bool {
    // `image` decodes AVIF with `avif-native` (the `avif` feature), but its
    // `reading_enabled` answers for its encoder's feature: with the feature,
    // an AVIF file is decodable when its decoder opens it (a file it cannot
    // read still falls back to Chrome's pixels).
    image::guess_format(bytes).is_ok_and(|format| {
        format.reading_enabled()
            || cfg!(feature = "avif")
                && format == image::ImageFormat::Avif
                && image::ImageReader::with_format(std::io::Cursor::new(bytes), format)
                    .into_dimensions()
                    .is_ok()
    })
}

/// The bytes of a `data:` address's body (after `data:`), when it is
/// base64; at most 16 MiB.
pub(crate) fn data_bytes(data: &str) -> Option<Vec<u8>> {
    let (head, body) = data.split_once(',')?;
    if !head.ends_with(";base64") || body.len() > 22 << 20 {
        return None;
    }
    crate::cdp::base64_decode(body)
}

/// Unlike the legacy inline channel, every still job releases admission.
fn still_decoder() -> (Sender<Job>, Receiver<StillCompletion>) {
    let (send, jobs) = mpsc::channel::<Job>();
    let (done, decoded) = mpsc::channel();
    thread::spawn(move || {
        while let Ok((attempt, bytes)) = jobs.recv() {
            let picture =
                Picture::decode_animated_with(&bytes, &crate::pictures::page_limits()).ok();
            if done.send((attempt, picture)).is_err() {
                return;
            }
        }
    });
    (send, decoded)
}

/// Where a media region's picture comes from: a video's poster when it has
/// one (else what Chrome paints in its region), an image's source.
fn picture_source(media: &Media) -> &str {
    if media.kind == MediaKind::Video {
        &media.poster
    } else {
        &media.src
    }
}

/// The key of `media`'s still as it is now.
fn key_of(media: &Media) -> StillKey {
    (
        media.node,
        picture_source(media).to_string(),
        media.rect.width.round() as u64,
        media.rect.height.round() as u64,
        media.revision,
    )
}

#[cfg(test)]
fn run(
    engine: Box<dyn Engine>,
    commands: Receiver<(u64, Command)>,
    stop: &AtomicBool,
    update: &dyn Fn(Update),
) {
    run_with_source(engine, commands, stop, update, None, StillsTurn::default());
}

fn run_with_source(
    mut engine: Box<dyn Engine>,
    commands: Receiver<(u64, Command)>,
    stop: &AtomicBool,
    update: &dyn Fn(Update),
    source_update: Option<&dyn Fn(Update, Option<SourcePage>)>,
    turn: StillsTurn,
) {
    let (decode, decoded) = still_decoder();
    // The optional worker owns actual inline decoding. These channels keep
    // the controlled completion seam used by the document-lifecycle tests.
    let (decode_inline, _unused_inline_jobs) = mpsc::channel();
    let (_unused_inline_done, decoded_inline) = mpsc::channel();
    let inline_loader =
        crate::inline_resources::InlineResources::spawn(engine.optional_resources());
    let mut worker = Worker {
        engine,
        update,
        source_update,
        source: None,
        revisions: Revisions::new(),
        page: None,
        state: PageState::default(),
        dirty: None,
        last_read: None,
        refused: false,
        stills: HashMap::new(),
        pictures: HashMap::new(),
        decode,
        decoded,
        recovery: HashMap::new(),
        svg_accepted: HashMap::new(),
        outstanding: HashSet::new(),
        next_attempt: 0,
        inline: HashMap::new(),
        inline_asked: HashSet::new(),
        inline_loader: Some(inline_loader),
        decode_inline,
        decoded_inline,
        metrics: None,
        frames: Frames::default(),
        on_screen: HashSet::new(),
        intervals: HashMap::new(),
        last_frame: None,
        starved: false,
        scale: 1.0,
        scale_given: 1.0,
        area_given: None,
        view_width: None,
        view_at: None,
        shown_time: HashMap::new(),
        live: HashMap::new(),
        appended: HashSet::new(),
        settle: None,
        stills_pending: false,
        originals_pending: false,
        woken: HashSet::new(),
        peek: Peeks::default(),
        shot_outside: None,
        readings: 0,
        scroll_seen: None,
        scrolled_at: None,
        turn,
        pixel_scale: 1.0,
        screen_last: None,
        theatre: None,
        pixels: false,
        pixels_cast: false,
        screen_at: None,
        canvases: HashMap::new(),
        asked: None,
        tab_pages: Vec::new(),
        cast: CastWatch::default(),
        aside: Aside::default(),
    };
    let mut live_due = false;
    // Read once at the start, then whenever something says to.
    let mut read_now = true;
    let mut probed = Instant::now();
    loop {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let waited = worker.wait();
        let mut turn = crate::trace::Turn::start();
        match commands.recv_timeout(waited) {
            Ok((id, command)) => {
                let acts = matches!(
                    command,
                    Command::Act { .. }
                        | Command::Activate { .. }
                        | Command::Scroll(_)
                        | Command::Media { .. }
                        | Command::ClickAt { .. }
                        | Command::Point { .. }
                        | Command::Key(_)
                        | Command::Type(_)
                        | Command::Resize(_, _)
                );
                let result = worker.run_command(command).map_err(|r| worker.explain(r));
                update(Update::Done(id, result));
                // An action of ours reads again at once. Not in the pixel
                // view, whose frames show the page meanwhile: there the
                // reading is due as a page's own change is, and goes to
                // the reader's thread, so a scroll or a key typed is not
                // held for the hundreds of milliseconds a large page's
                // snapshot takes.
                if acts && worker.pixels && worker.page.is_some() {
                    worker.dirty.get_or_insert_with(Instant::now);
                } else {
                    read_now |= acts;
                }
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        turn.lap("command");
        worker.poll_events(&mut read_now, &mut live_due);
        let mut state = worker.engine.state(TabId(0));
        if let Some(address) = worker.error_address(&state.url) {
            state.url = address;
        }
        if state != worker.state {
            if worker.state.loading && !state.loading {
                read_now = true;
            }
            worker.state = state.clone();
            update(Update::State(state));
        }
        worker.take_decoded();
        turn.lap("state");
        if probed.elapsed() >= PLAYBACK {
            probed = Instant::now();
            worker.follow_playback();
        }
        turn.lap("playback");
        let due = worker.ping_due(Instant::now())
            || worker
                .settle
                .is_some_and(|(next, _, _)| Instant::now() >= next);
        // A reading the reader's thread finished: adopted, or refused.
        if worker.take_aside() == Some(true) {
            live_due = false;
        }
        // A reading the page pinged for, or a new document's settling one,
        // goes to the reader's thread when the engine has one: the frames go
        // on meanwhile. One asked for (navigation, an action) is read here.
        let aside = !read_now && due && worker.aside.out.is_some();
        if (read_now || due) && !aside {
            if crate::trace::on() {
                let why = if read_now {
                    "asked"
                } else if worker.dirty.is_some() {
                    "changed"
                } else {
                    "settling"
                };
                crate::trace::event("read_why", serde_json::json!({ "why": why }));
            }
            // A refused reading stays due, and is tried at the next tick.
            if !read_now && worker.read_aside() {
                // Out on the reader's thread, or refused at its start.
            } else {
                let began = Instant::now();
                let read = worker.read();
                worker.last_read = Some((Instant::now(), began.elapsed()));
                worker.refused = read.is_none();
                if read.is_some() {
                    read_now = false;
                    live_due = false;
                } else {
                    worker.dirty.get_or_insert_with(Instant::now);
                }
            }
        } else if live_due && worker.dirty.is_none() && worker.aside.out.is_none() {
            // The isolated world debounced it already: read the logs now.
            live_due = false;
            worker.read_live();
        }
        turn.lap("read");
        // Events can arrive during the synchronous model read too. Backends
        // also guard the final frame take atomically against their model scope.
        worker.poll_events(&mut read_now, &mut live_due);
        // A canvas can keep changing without a useful quiet period (for
        // example, a speed-test dial also updates its HTML readout every
        // animation frame). Keep polling canvases against the last published
        // layout while it is dirty; capture_model checks document and
        // viewport ownership atomically. Do not do this after a navigation
        // read was refused or is still due.
        if !read_now && worker.page.is_some() && !worker.pixels {
            worker.poll_canvases();
        }
        // Never capture old-model video or still media while a known
        // invalidation or refused snapshot waits.
        turn.lap("canvases");
        if worker.video_may_run(read_now) {
            worker.video();
        }
        turn.lap("video");
        // Stills wait for a model that no known change outdates; and,
        // while a video is cast, for a reading out on the reader's thread
        // to end: the page answers a still's calls only after the
        // snapshot, and the tab's frames would wait with them.
        if !read_now
            && worker.dirty.is_some()
            && worker.page.is_some()
            && worker.aside.out.is_none()
            && !worker.pixels
            && worker.originals_pending
        {
            // The page changed since it was read: the files it loaded are
            // read meanwhile, so a page that never rests gets its
            // pictures too.
            worker.capture_stills_with(Instant::now(), false);
        }
        if !read_now
            && worker.dirty.is_none()
            && worker.page.is_some()
            && !(worker.frames.on && worker.aside.out.is_some())
            // The pixel view draws Chrome's own frames: it needs no still,
            // and a still's capture would hold its frames (and move the
            // visible area under them).
            && !worker.pixels
            && (worker.stills_pending || worker.still_retry_due(Instant::now()))
        {
            worker.capture_stills_with(Instant::now(), true);
        }
        // A picture in view that the page has not loaded: the browser is
        // shown its place. Not with a reading out (it would read the page
        // there); a page that changed since it was read is shown it all
        // the same, as a box that moved a little is still in the place
        // shown, and a page that never rests would get none.
        if !read_now
            && worker.page.is_some()
            && worker.aside.out.is_none()
            && worker.peek_due(Instant::now())
        {
            worker.peek_pictures(Instant::now());
        }
        turn.lap("stills");
        // A sole fresh frame belongs to the model published for its document.
        // Keep it in the engine while an initial/navigation snapshot is refused.
        if worker.pixels && !read_now && worker.page.is_some() {
            worker.screen();
        }
        // Legacy engines cannot lend a concurrent reader. Preserve their
        // existing resource behavior, but only after text is published and
        // with one bounded fetch per turn. Chrome uses its independent CDP
        // reader and never takes this path.
        if let Some(((document, src), reply)) = worker
            .inline_loader
            .as_ref()
            .and_then(|l| l.take_resource_request())
        {
            let current = worker.page.as_ref().is_some_and(|p| p.document == document)
                && worker.inline_asked.contains(&src);
            let bytes = current
                .then(|| worker.engine.resource(TabId(0), &src).ok())
                .flatten();
            let _ = reply.send(bytes);
        }
        turn.lap("rest");
        turn.end(waited);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::FakeEngine;
    use std::io;

    fn recovery_worker<'a>(
        engine: FakeEngine,
        update: &'a dyn Fn(Update),
    ) -> (Worker<'a>, Receiver<Job>, Sender<StillCompletion>) {
        // Parts cut from a capture are not one flat colour.
        engine.state.lock().unwrap().textured = true;
        worker_of(Box::new(engine), update)
    }

    fn worker_of<'a>(
        engine: Box<dyn Engine>,
        update: &'a dyn Fn(Update),
    ) -> (Worker<'a>, Receiver<Job>, Sender<StillCompletion>) {
        let (decode, jobs) = mpsc::channel();
        let (done, decoded) = mpsc::channel();
        let (decode_inline, _inline_jobs) = mpsc::channel();
        let (_inline_done, decoded_inline) = mpsc::channel();
        let worker = Worker {
            engine,
            update,
            source_update: None,
            source: None,
            revisions: Revisions::new(),
            page: None,
            state: PageState::default(),
            dirty: None,
            last_read: None,
            refused: false,
            stills: HashMap::new(),
            pictures: HashMap::new(),
            decode,
            decoded,
            recovery: HashMap::new(),
            svg_accepted: HashMap::new(),
            outstanding: HashSet::new(),
            next_attempt: 0,
            inline: HashMap::new(),
            inline_asked: HashSet::new(),
            inline_loader: None,
            decode_inline,
            decoded_inline,
            metrics: None,
            frames: Frames::default(),
            on_screen: HashSet::new(),
            intervals: HashMap::new(),
            last_frame: None,
            starved: false,
            scale: 1.0,
            scale_given: 1.0,
            area_given: None,
            view_width: None,
            view_at: None,
            shown_time: HashMap::new(),
            live: HashMap::new(),
            appended: HashSet::new(),
            settle: None,
            stills_pending: false,
            originals_pending: false,
            woken: HashSet::new(),
            peek: Peeks::default(),
            shot_outside: None,
            readings: 0,
            scroll_seen: None,
            scrolled_at: None,
            // No limit with no video cast: what a turn of these tests
            // starts does not depend on the clock.
            turn: StillsTurn {
                idle: None,
                ..StillsTurn::default()
            },
            pixel_scale: 1.0,
            screen_last: None,
            theatre: None,
            pixels: false,
            pixels_cast: false,
            screen_at: None,
            canvases: HashMap::new(),
            asked: None,
            tab_pages: Vec::new(),
            cast: CastWatch::default(),
            aside: Aside::default(),
        };
        (worker, jobs, done)
    }

    fn recovery_engine(count: usize) -> FakeEngine {
        use crate::testing::PageBuilder;
        let engine = FakeEngine::from_dir(std::path::Path::new("tests/fixtures")).unwrap();
        let mut builder =
            PageBuilder::new("https://example.test/recovery", "recovery", 400.0, 800.0);
        for n in 0..count {
            builder.image(
                builder.body(),
                &format!("https://example.test/{n}.png"),
                "image",
                Rect::new(0.0, n as f64 * 20.0, 16.0, 16.0),
            );
        }
        {
            let mut state = engine.state.lock().unwrap();
            state.pages.insert("recovery".into(), builder.snapshot());
            state.current = Some("recovery".into());
        }
        engine
    }

    #[test]
    fn a_still_out_at_the_decoder_is_not_put_on_the_tab_that_came_in_front() {
        let engine = recovery_engine(1);
        let state = engine.state.clone();
        state
            .lock()
            .unwrap()
            .resources
            .insert("https://example.test/0.png".into(), recovery_png());
        let update = |_: Update| {};
        let (mut worker, jobs, done) = recovery_worker(engine, &update);
        worker.read().unwrap();
        let first = worker.page.as_ref().unwrap().document;
        worker.capture_stills_at(Instant::now());
        assert_eq!(worker.outstanding.len(), 1, "one still is at the decoder");
        // Another tab comes in front at the same address: the same
        // picture under the same key, in another document.
        worker
            .run_command(Command::TabShow {
                from: 1,
                tab: 2,
                url: "https://example.test/recovery".into(),
            })
            .unwrap();
        assert!(worker.page.is_none(), "the page left is not the tab's");
        // Nothing is started for a page not read yet.
        worker.capture_stills_at(Instant::now());
        assert_eq!(worker.outstanding.len(), 1);
        worker.read().unwrap();
        let second = worker.page.as_ref().unwrap().document;
        assert_ne!(first, second);
        assert!(worker.pictures.is_empty() && worker.recovery.is_empty());
        // The decoder finishes the first tab's picture now: it is not
        // this tab's, though its key is the same.
        let (_, _, _, origin) = complete_recovery(&jobs, &done);
        assert_eq!(origin, StillOrigin::Original);
        worker.take_decoded_at(Instant::now());
        assert!(worker.pictures.is_empty(), "the old tab's picture was kept");
        let page = worker.page.clone().unwrap();
        assert!(page.media.iter().all(|m| m.picture.is_none()));
        // This tab's own still arrives as any does.
        worker.capture_stills_at(Instant::now());
        complete_recovery(&jobs, &done);
        worker.take_decoded_at(Instant::now());
        let page = worker.page.clone().unwrap();
        assert!(page.media.iter().all(|m| m.picture.is_some()));
    }

    #[test]
    fn stills_wait_for_the_next_turn_while_a_video_is_cast() {
        // A busy page brings new pictures with each reading, and each
        // still's calls to a busy browser take 50 to 400 ms on the tab's
        // thread: eight a turn held a live stream's frames for seconds.
        let engine = recovery_engine(8);
        let state = engine.state.clone();
        {
            let mut state = state.lock().unwrap();
            for n in 0..8 {
                state
                    .resources
                    .insert(format!("https://example.test/{n}.png"), recovery_png());
            }
        }
        let update = |_: Update| {};
        let (mut worker, _jobs, _done) = recovery_worker(engine, &update);
        worker.read().unwrap();
        // The turn's time is up after any still while a video is cast,
        // and never while none is: what a turn starts is then the same
        // on a slow machine and a fast one.
        worker.turn = StillsTurn {
            cast: Some(Duration::ZERO),
            idle: None,
        };
        worker.frames.on = true;
        let now = Instant::now();
        worker.capture_stills_at(now);
        assert_eq!(state.lock().unwrap().resource_reads.len(), 1);
        assert!(worker.stills_pending, "the rest wait for the next turn");
        worker.capture_stills_at(now);
        assert_eq!(state.lock().unwrap().resource_reads.len(), 2);
        // With no video cast, a turn takes as many as it may.
        worker.frames.on = false;
        worker.capture_stills_at(now);
        assert_eq!(state.lock().unwrap().resource_reads.len(), 8);
        assert!(!worker.stills_pending);
    }

    #[test]
    fn a_capture_waits_for_the_next_turn_after_a_file_read_spent_the_time() {
        // A picture whose file cannot be read is captured from Chrome's
        // pixels instead. Read and captured in one turn, a busy browser
        // held a video's frames for both (300 to 800 ms): the capture
        // now waits for the next turn once the read spent the turn's time.
        let engine = recovery_engine(1);
        let state = engine.state.clone();
        let update = |_: Update| {};
        let (mut worker, _jobs, _done) = recovery_worker(engine, &update);
        worker.read().unwrap();
        worker.turn = StillsTurn {
            cast: Some(Duration::ZERO),
            idle: None,
        };
        worker.frames.on = true;
        let now = Instant::now();
        worker.capture_stills_at(now);
        assert_eq!(state.lock().unwrap().resource_reads.len(), 1);
        assert!(state.lock().unwrap().captures.is_empty());
        assert!(worker.stills_pending, "the capture waits for the next turn");
        // The next turn reads no file, and takes the capture.
        worker.capture_stills_at(now);
        assert_eq!(state.lock().unwrap().resource_reads.len(), 1);
        assert_eq!(state.lock().unwrap().captures.len(), 1);
        // With no video cast, both in one turn.
        let engine = recovery_engine(1);
        let state = engine.state.clone();
        let (mut worker, _jobs, _done) = recovery_worker(engine, &update);
        worker.read().unwrap();
        worker.turn = StillsTurn {
            cast: Some(Duration::ZERO),
            idle: None,
        };
        worker.capture_stills_at(now);
        assert_eq!(state.lock().unwrap().resource_reads.len(), 1);
        assert_eq!(state.lock().unwrap().captures.len(), 1);
    }

    fn recovery_png() -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(2, 2, image::Rgba([1, 2, 3, 255]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    fn recovery_two_tone_png() -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_fn(2, 2, |x, _| image::Rgba([1, 2, 3 + x as u8, 255]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    fn recovery_animation() -> Vec<u8> {
        let mut bytes = Vec::new();
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
            for color in [[255, 0, 0, 255], [0, 255, 0, 255]] {
                encoder
                    .encode_frame(image::Frame::from_parts(
                        image::RgbaImage::from_pixel(2, 2, image::Rgba(color)),
                        0,
                        0,
                        image::Delay::from_numer_denom_ms(100, 1),
                    ))
                    .unwrap();
            }
        }
        bytes
    }

    fn complete_recovery(jobs: &Receiver<Job>, done: &Sender<StillCompletion>) -> StillAttempt {
        let (id, bytes) = jobs.try_recv().unwrap();
        done.send((id.clone(), Picture::decode_animated(&bytes).ok()))
            .unwrap();
        id
    }

    fn assert_image_only(before: &Page, after: &Page) {
        assert_eq!(layout_key(before), layout_key(after));
        let clear = |page: &Page| {
            let mut page = page.clone();
            for media in &mut page.media {
                media.still = None;
                media.picture = None;
                // (What the pixels were may close a box: a blank still.)
                media.empty = false;
                // (And whether they are Chrome's own.)
                media.captured = false;
            }
            page
        };
        assert_eq!(
            clear(before),
            clear(after),
            "pixels must not alter geometry, actions or document"
        );
    }

    #[test]
    fn recovery_corrupt_accepted_png_has_decoder_completion() {
        let bytes: Arc<[u8]> = recovery_png()[..41].into();
        assert!(decodable(&bytes));
        assert!(Picture::decode_animated(&bytes).is_err());
        let engine = recovery_engine(1);
        let state = engine.state.clone();
        state
            .lock()
            .unwrap()
            .resources
            .insert("https://example.test/0.png".into(), bytes.to_vec());
        let update = |_: Update| {};
        let (mut worker, _jobs, done) = recovery_worker(engine, &update);
        let (decode, actual) = still_decoder();
        worker.decode = decode;
        let before = worker.read().unwrap();
        let now = Instant::now();
        worker.capture_stills_at(now);
        let completion = actual.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(completion.0.3, StillOrigin::Original);
        assert!(
            completion.1.is_none(),
            "actual decoder must complete rejected pixels too"
        );
        done.send(completion).unwrap();
        worker.take_decoded_at(now);
        assert!(worker.outstanding.is_empty());
        assert!(state.lock().unwrap().captures.is_empty());
        worker.capture_stills_at(now);
        let completion = actual.recv_timeout(Duration::from_secs(2)).unwrap();
        assert_eq!(completion.0.3, StillOrigin::Screenshot);
        assert!(completion.1.is_some());
        done.send(completion).unwrap();
        worker.take_decoded_at(now);
        assert!(worker.page.as_ref().unwrap().media[0].picture.is_some());
        assert_image_only(&before, worker.page.as_ref().unwrap());
        worker.capture_stills_at(now + Duration::from_secs(1000));
        let state = state.lock().unwrap();
        assert_eq!(
            state.resource_reads.len(),
            1,
            "corrupt originals do not poll"
        );
        assert_eq!(state.captures.len(), 1);
    }

    #[test]
    fn recovery_transient_original_upgrades_same_key_animation() {
        let engine = recovery_engine(1);
        let state = engine.state.clone();
        state.lock().unwrap().resource_steps.insert(
            "https://example.test/0.png".into(),
            [None, None, None, None, None, Some(recovery_animation())].into(),
        );
        let update = |_: Update| {};
        let pairs = std::cell::RefCell::new(Vec::new());
        let paired = |update: Update, source: Option<SourcePage>| {
            if let Update::Page(page) = update {
                let source = source.unwrap();
                assert!(Arc::ptr_eq(&page, source.page()));
                pairs.borrow_mut().push(source);
            }
        };
        let (mut worker, jobs, done) = recovery_worker(engine, &update);
        worker.source_update = Some(&paired);
        let before = worker.read().unwrap();
        let mut now = Instant::now();
        worker.capture_stills_at(now);
        complete_recovery(&jobs, &done);
        worker.take_decoded_at(now);
        let good = worker.page.clone().unwrap();
        assert!(good.media[0].picture.is_some());
        for (n, millis) in [500, 2000, 8000, 30000, 30000].into_iter().enumerate() {
            let due = now + Duration::from_millis(millis);
            assert_eq!(
                worker.recovery.values().next().unwrap().original_due,
                Some(due)
            );
            // Repeated snapshot reads and scroll-triggered batches never reset due.
            worker.read().unwrap();
            worker.capture_stills_at(due - Duration::from_nanos(1));
            assert_eq!(state.lock().unwrap().resource_reads.len(), n + 1);
            assert!(jobs.try_recv().is_err());
            assert!(!worker.still_retry_due(due - Duration::from_nanos(1)));
            assert!(worker.still_retry_due(due));
            worker.capture_stills_at(due);
            assert_eq!(state.lock().unwrap().resource_reads.len(), n + 2);
            assert_eq!(
                worker.page.as_ref().unwrap().media[0].picture,
                good.media[0].picture
            );
            assert_eq!(
                worker.page.as_ref().unwrap().media[0].still,
                good.media[0].still
            );
            now = due;
        }
        assert_eq!(
            state.lock().unwrap().captures.len(),
            1,
            "good fallback stays visible"
        );
        // A due original that is decoding owns the key; a later tick cannot duplicate it.
        worker.capture_stills_at(now + Duration::from_secs(1000));
        assert_eq!(state.lock().unwrap().resource_reads.len(), 6);
        let id = complete_recovery(&jobs, &done);
        assert_eq!(id.3, StillOrigin::Original);
        worker.take_decoded_at(now);
        let after = worker.page.as_ref().unwrap();
        assert_eq!(
            after.media[0]
                .picture
                .as_ref()
                .unwrap()
                .frames()
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            after.media[0].still.as_deref(),
            Some(recovery_animation().as_slice())
        );
        assert_image_only(&before, after);
        for pair in pairs.borrow().iter() {
            assert!(Arc::ptr_eq(&pairs.borrow()[0].relations, &pair.relations));
        }
        worker.capture_stills_at(now + Duration::from_secs(2000));
        assert!(jobs.try_recv().is_err());
        assert!(!worker.still_retry_due(now + Duration::from_secs(2000)));
        assert_eq!(
            state.lock().unwrap().resource_reads.len(),
            6,
            "successful original is final"
        );
    }

    #[test]
    fn recovery_failed_screenshot_capture_and_decode_back_off_without_original_polling() {
        let engine = recovery_engine(1);
        let state = engine.state.clone();
        {
            let mut state = state.lock().unwrap();
            state
                .resources
                .insert("https://example.test/0.png".into(), b"<svg/>".to_vec());
            state.capture_steps = [
                None,
                Some(recovery_png()[..41].to_vec()),
                None,
                // (Not one flat colour: that is taken again, as Chrome's
                // pixels of a picture it has not painted yet.)
                Some(recovery_two_tone_png()),
            ]
            .into();
        }
        let update = |_: Update| {};
        let (mut worker, jobs, done) = recovery_worker(engine, &update);
        worker.read().unwrap();
        let mut now = Instant::now();
        worker.capture_stills_at(now);
        assert!(jobs.try_recv().is_err());
        for (n, millis) in [500, 2000, 8000].into_iter().enumerate() {
            let due = now + Duration::from_millis(millis);
            assert_eq!(
                worker.recovery.values().next().unwrap().screenshot_due,
                Some(due)
            );
            worker.read().unwrap();
            worker.capture_stills_at(due - Duration::from_nanos(1));
            assert_eq!(state.lock().unwrap().captures.len(), n + 1);
            worker.capture_stills_at(due);
            assert_eq!(state.lock().unwrap().captures.len(), n + 2);
            if n != 1 {
                complete_recovery(&jobs, &done);
                worker.take_decoded_at(due);
            }
            now = due;
        }
        assert!(worker.page.as_ref().unwrap().media[0].picture.is_some());
        worker.capture_stills_at(now + Duration::from_secs(1000));
        assert_eq!(state.lock().unwrap().resource_reads.len(), 1);
        assert_eq!(state.lock().unwrap().captures.len(), 4);
    }

    #[test]
    fn a_load_that_ended_with_nothing_to_show_is_said_on_the_page() {
        let png = |pixel: &dyn Fn(u32) -> [u8; 4]| {
            let mut bytes = Vec::new();
            image::RgbaImage::from_fn(4, 4, |x, _| image::Rgba(pixel(x)))
                .write_to(
                    &mut std::io::Cursor::new(&mut bytes),
                    image::ImageFormat::Png,
                )
                .unwrap();
            bytes
        };
        let engine = recovery_engine(4);
        let state = engine.state.clone();
        {
            let mut state = state.lock().unwrap();
            let mut put = |n: u32, bytes: Vec<u8>| {
                state
                    .resources
                    .insert(format!("https://example.test/{n}.png"), bytes);
            };
            // One flat colour; all transparent; a picture.
            put(1, png(&|_| [40, 40, 40, 255]));
            put(2, png(&|x| [x as u8, 0, 0, 0]));
            put(3, png(&|x| [x as u8 * 60, 0, 0, 255]));
        }
        let update = |_: Update| {};
        let (mut worker, jobs, done) = recovery_worker(engine, &update);
        worker.read().unwrap();
        let now = Instant::now();
        let nodes: Vec<_> = worker
            .page
            .as_ref()
            .unwrap()
            .media
            .iter()
            .map(|m| m.node)
            .collect();
        // The first is broken: no longer loading, no picture.
        {
            let mut state = state.lock().unwrap();
            state.not_loaded.insert(nodes[0]);
            state.failed.insert(nodes[0]);
        }
        let empty = |worker: &Worker| -> Vec<bool> {
            worker
                .page
                .as_ref()
                .unwrap()
                .media
                .iter()
                .map(|m| m.empty)
                .collect()
        };
        assert_eq!(empty(&worker), [false; 4], "pending: nothing is known yet");
        worker.capture_stills_at(now);
        assert_eq!(empty(&worker), [true, false, false, false]);
        for _ in 0..3 {
            complete_recovery(&jobs, &done);
        }
        worker.take_decoded_at(now);
        assert_eq!(empty(&worker), [true, true, true, false]);
        // The broken one is not asked about again, and stays said after
        // the page is read again.
        let asked = state.lock().unwrap().resource_reads.len();
        worker.capture_stills_at(now + Duration::from_secs(1000));
        assert_eq!(state.lock().unwrap().resource_reads.len(), asked);
        worker.read().unwrap();
        assert_eq!(empty(&worker), [true, true, true, false]);
    }

    #[test]
    fn recovery_batch_failure_and_not_ready_sources_do_not_starve_later_media() {
        let engine = recovery_engine(20);
        let state = engine.state.clone();
        {
            let mut state = state.lock().unwrap();
            // The first eight are in one band: its one capture fails.
            state.capture_steps = std::iter::once(None).collect();
            state
                .resources
                .insert("https://example.test/16.png".into(), recovery_animation());
        }
        let update = |_: Update| {};
        let (mut worker, jobs, done) = recovery_worker(engine, &update);
        worker.read().unwrap();
        let now = Instant::now();
        let first = worker.page.as_ref().unwrap().media[0].node;
        state.lock().unwrap().not_loaded.insert(first);
        worker.capture_stills_at(now);
        assert_eq!(state.lock().unwrap().resource_reads.len(), 8);
        assert!(
            !state
                .lock()
                .unwrap()
                .resource_reads
                .iter()
                .any(|src| src.ends_with("/0.png"))
        );
        assert!(jobs.try_recv().is_err());
        assert!(worker.stills_pending);
        worker.capture_stills_at(now);
        assert_eq!(worker.outstanding.len(), 8);
        assert_eq!(state.lock().unwrap().resource_reads.len(), 16);
        worker.capture_stills_at(now);
        assert_eq!(
            state.lock().unwrap().resource_reads.len(),
            16,
            "full transport admits no work"
        );
        for _ in 0..8 {
            complete_recovery(&jobs, &done);
        }
        worker.take_decoded_at(now);
        worker.capture_stills_at(now);
        assert_eq!(state.lock().unwrap().resource_reads.len(), 19);
        for _ in 0..3 {
            complete_recovery(&jobs, &done);
        }
        worker.take_decoded_at(now);
        let last = worker.page.as_ref().unwrap().media.last().unwrap();
        assert!(last.picture.is_some(), "later ready source was reached");
        assert_eq!(worker.recovery.len(), 19);
        state.lock().unwrap().not_loaded.remove(&first);
        worker.capture_stills_at(now);
        complete_recovery(&jobs, &done);
        worker.take_decoded_at(now);
        assert_eq!(state.lock().unwrap().resource_reads.len(), 20);
        worker.capture_stills_at(now);
        assert!(jobs.try_recv().is_err());
        assert!(!worker.stills_pending, "nothing is immediately runnable");
        assert!(worker.outstanding.is_empty());
    }

    #[test]
    fn a_page_that_changed_gets_its_files_and_its_pixels_wait_for_a_reading() {
        // A page that never rests is always changed since its reading.
        // The files it loaded are a picture's own bytes wherever its box
        // went, so they are read meanwhile; Chrome's pixels of a box are
        // taken only of a model nothing outdates.
        let engine = recovery_engine(4);
        let state = engine.state.clone();
        {
            let mut state = state.lock().unwrap();
            for n in 0..2 {
                state
                    .resources
                    .insert(format!("https://example.test/{n}.png"), recovery_png());
            }
        }
        let update = |_: Update| {};
        let (mut worker, jobs, done) = recovery_worker(engine, &update);
        worker.read().unwrap();
        let now = Instant::now();
        worker.capture_stills_with(now, false);
        assert_eq!(state.lock().unwrap().resource_reads.len(), 4);
        assert!(state.lock().unwrap().captures.is_empty(), "no pixels yet");
        for _ in 0..2 {
            assert_eq!(complete_recovery(&jobs, &done).3, StillOrigin::Original);
        }
        assert!(jobs.try_recv().is_err());
        assert!(worker.stills_pending, "two wait for Chrome's pixels");
        assert!(!worker.originals_pending);
        worker.take_decoded_at(now);
        // Nothing more to read from files: another turn does nothing.
        worker.capture_stills_with(now, false);
        assert_eq!(state.lock().unwrap().resource_reads.len(), 4);
        // After a reading, the two are cut from one capture of their band.
        worker.capture_stills_at(now);
        assert_eq!(state.lock().unwrap().captures.len(), 1);
        for _ in 0..2 {
            assert_eq!(complete_recovery(&jobs, &done).3, StillOrigin::Screenshot);
        }
        worker.take_decoded_at(now);
        assert!(
            worker
                .page
                .as_ref()
                .unwrap()
                .media
                .iter()
                .all(|m| m.picture.is_some())
        );
        assert!(!worker.stills_pending);
    }

    #[test]
    fn a_picture_under_a_fixed_layer_is_not_taken_from_its_pixels() {
        // A bar fixed at the top of the viewport (an advert's slot) is
        // painted where it is on screen: Chrome's pixels of a picture
        // under it, as the page is scrolled now, are the bar's. They are
        // not the picture's, and are not taken; a picture clear of it is.
        use crate::testing::PageBuilder;
        let engine = FakeEngine::from_dir(std::path::Path::new("tests/fixtures")).unwrap();
        let state = engine.state.clone();
        let mut builder = PageBuilder::new("https://example.test/bar", "bar", 400.0, 800.0);
        let body = builder.body();
        let bar = builder.element(
            body,
            "DIV",
            &[],
            &[
                ("position", "fixed"),
                ("background-color", "rgb(237, 237, 237)"),
            ],
            Some(Rect::new(0.0, 0.0, 400.0, 100.0)),
        );
        builder.text(bar, "Advertisement", Rect::new(10.0, 4.0, 90.0, 14.0));
        for (n, y) in [(0, 40.0), (1, 2400.0)] {
            builder.image(
                body,
                &format!("https://example.test/{n}.png"),
                "image",
                Rect::new(40.0, y, 98.0, 98.0),
            );
        }
        {
            let mut state = state.lock().unwrap();
            state.pages.insert("bar".into(), builder.snapshot());
            state.current = Some("bar".into());
        }
        let update = |_: Update| {};
        let (mut worker, jobs, done) = recovery_worker(engine, &update);
        worker.read().unwrap();
        assert_eq!(worker.page.as_ref().unwrap().layers.len(), 1);
        let now = Instant::now();
        worker.capture_stills_at(now);
        let captures = state.lock().unwrap().captures.clone();
        assert!(!captures.is_empty());
        assert!(
            captures.iter().all(|r| r.y >= 100.0),
            "nothing under the bar is captured: {captures:?}"
        );
        while jobs
            .try_recv()
            .map(|(id, bytes)| {
                done.send((id, Picture::decode_animated(&bytes).ok()))
                    .unwrap();
            })
            .is_ok()
        {}
        worker.take_decoded_at(now);
        let shown: Vec<bool> = worker
            .page
            .as_ref()
            .unwrap()
            .media
            .iter()
            .map(|m| m.picture.is_some())
            .collect();
        assert_eq!(shown, [false, true]);
    }

    #[test]
    fn a_picture_in_a_sticky_or_fixed_bar_is_taken_where_the_bar_is_painted() {
        // A sticky header's icon read at the top of the page, with Chrome
        // scrolled 1500 px down since: the header is painted at 1500 now,
        // and what is at the icon's old place is the page's ground (one
        // flat colour, so no picture). Its pixels are taken at 1500 and
        // its place in the bar; a fixed bar's likewise; a picture in the
        // flow where it is.
        use crate::testing::PageBuilder;
        let mut builder = PageBuilder::new("https://example.test/bars", "bars", 400.0, 800.0);
        let body = builder.body();
        let mut pictures = Vec::new();
        for (position, y) in [("sticky", 0.0), ("fixed", 700.0)] {
            let bar = builder.element(
                body,
                "DIV",
                &[],
                &[("position", position)],
                Some(Rect::new(0.0, y, 400.0, 48.0)),
            );
            builder.text(bar, "Bar", Rect::new(60.0, y + 14.0, 30.0, 17.0));
            pictures.push(builder.image(
                bar,
                "https://example.test/icon.png",
                "",
                Rect::new(12.0, y + 12.0, 20.0, 20.0),
            ));
        }
        builder.image(
            body,
            "https://example.test/photo.png",
            "",
            Rect::new(12.0, 200.0, 200.0, 100.0),
        );
        let page = crate::model::build(&builder.snapshot(), &mut Revisions::new());
        assert_eq!(page.layers.len(), 2);
        let tops: Vec<f64> = page
            .media
            .iter()
            .map(|m| painted_now(&page, m, 1500.0).y)
            .collect();
        assert_eq!(tops, [1512.0, 2212.0, 200.0]);
        // Not scrolled: each where it was read.
        let tops: Vec<f64> = page
            .media
            .iter()
            .map(|m| painted_now(&page, m, 0.0).y)
            .collect();
        assert_eq!(tops, [12.0, 712.0, 200.0]);
    }

    #[test]
    fn a_picture_in_a_dialog_in_the_flow_is_taken_where_it_was_read() {
        // A dialog the source declares, not fixed and not sticky, is a
        // layer too, but it scrolls with the page: with Chrome scrolled
        // past its top, its picture is still where the page was read.
        // Taken as a sticky layer's, the capture moved down the page to
        // pixels that are not the picture's.
        use crate::testing::PageBuilder;
        let mut builder = PageBuilder::new("https://example.test/dialog", "dialog", 400.0, 800.0);
        let body = builder.body();
        let dialog = builder.element(
            body,
            "DIV",
            &[("role", "dialog")],
            &[],
            Some(Rect::new(0.0, 100.0, 400.0, 300.0)),
        );
        builder.text(dialog, "Notice", Rect::new(12.0, 110.0, 60.0, 17.0));
        builder.image(
            dialog,
            "https://example.test/photo.png",
            "",
            Rect::new(12.0, 140.0, 200.0, 100.0),
        );
        let page = crate::model::build(&builder.snapshot(), &mut Revisions::new());
        assert_eq!(page.layers.len(), 1);
        assert!(!page.layers[0].fixed && !page.layers[0].sticky);
        for scroll in [0.0, 250.0, 1500.0] {
            assert_eq!(painted_now(&page, &page.media[0], scroll).y, 140.0);
        }
    }

    #[test]
    fn no_capture_reaches_left_of_or_above_the_page() {
        // A carousel's cards to the left of the page (scrolled out of its
        // box) are in the same row as the ones shown. Chrome captures
        // nothing left of or above the page's origin: asked for a band
        // starting there, it starts its picture at the origin instead,
        // and every box cut from it would be cut from the wrong place.
        use crate::testing::PageBuilder;
        let engine = FakeEngine::from_dir(std::path::Path::new("tests/fixtures")).unwrap();
        let state = engine.state.clone();
        let mut builder = PageBuilder::new("https://example.test/row", "row", 400.0, 800.0);
        for (n, x) in [(0, -300.0), (1, 40.0), (2, 140.0)] {
            builder.image(
                builder.body(),
                &format!("https://example.test/{n}.png"),
                "image",
                Rect::new(x, 10.0, 16.0, 16.0),
            );
        }
        {
            let mut state = state.lock().unwrap();
            state.pages.insert("row".into(), builder.snapshot());
            state.current = Some("row".into());
        }
        let update = |_: Update| {};
        let (mut worker, jobs, done) = recovery_worker(engine, &update);
        worker.read().unwrap();
        assert_eq!(worker.page.as_ref().unwrap().media.len(), 3);
        let now = Instant::now();
        worker.capture_stills_at(now);
        let captures = state.lock().unwrap().captures.clone();
        assert!(!captures.is_empty());
        assert!(
            captures.iter().all(|r| r.x >= 0.0 && r.y >= 0.0),
            "{captures:?}"
        );
        while jobs
            .try_recv()
            .map(|(id, bytes)| {
                done.send((id, Picture::decode_animated(&bytes).ok()))
                    .unwrap();
            })
            .is_ok()
        {}
        worker.take_decoded_at(now);
        let shown: Vec<bool> = worker
            .page
            .as_ref()
            .unwrap()
            .media
            .iter()
            .map(|m| m.picture.is_some())
            .collect();
        assert_eq!(shown, [false, true, true]);
    }

    #[test]
    fn boxes_near_each_other_share_a_capture_and_far_ones_do_not() {
        use crate::testing::PageBuilder;
        let engine = FakeEngine::from_dir(std::path::Path::new("tests/fixtures")).unwrap();
        let state = engine.state.clone();
        let mut builder = PageBuilder::new("https://example.test/bands", "bands", 400.0, 800.0);
        // Three icons in one row, one 3000 pixels down the page.
        for (n, y) in [(0, 10.0), (1, 10.0), (2, 40.0), (3, 3000.0)] {
            builder.image(
                builder.body(),
                &format!("https://example.test/{n}.png"),
                "image",
                Rect::new(f64::from(n) * 30.0, y, 16.0, 16.0),
            );
        }
        {
            let mut state = state.lock().unwrap();
            state.pages.insert("bands".into(), builder.snapshot());
            state.current = Some("bands".into());
        }
        let update = |_: Update| {};
        let (mut worker, jobs, done) = recovery_worker(engine, &update);
        worker.read().unwrap();
        let now = Instant::now();
        worker.capture_stills_at(now);
        let captures = state.lock().unwrap().captures.clone();
        assert_eq!(captures.len(), 2, "{captures:?}");
        // The band holds the three, and no more than them.
        let band = captures
            .iter()
            .find(|r| r.y < 100.0)
            .expect("the row's band");
        assert_eq!(
            (band.x, band.y, band.width, band.height),
            (0.0, 10.0, 76.0, 46.0)
        );
        let alone = captures.iter().find(|r| r.y > 100.0).expect("the far one");
        assert_eq!((alone.width, alone.height), (16.0, 16.0));
        for _ in 0..4 {
            assert_eq!(complete_recovery(&jobs, &done).3, StillOrigin::Screenshot);
        }
        worker.take_decoded_at(now);
        assert!(
            worker
                .page
                .as_ref()
                .unwrap()
                .media
                .iter()
                .all(|m| m.picture.is_some())
        );
    }

    #[test]
    fn slow_captures_in_separate_bands_leave_the_rest_for_another_turn() {
        use crate::testing::PageBuilder;
        let engine = FakeEngine::from_dir(std::path::Path::new("tests/fixtures")).unwrap();
        let state = engine.state.clone();
        let mut builder = PageBuilder::new("https://example.test/far", "far", 400.0, 800.0);
        // Eight pictures, each in a band of its own.
        for n in 0..8 {
            builder.image(
                builder.body(),
                &format!("https://example.test/{n}.png"),
                "image",
                Rect::new(0.0, 10.0 + f64::from(n) * 3000.0, 16.0, 16.0),
            );
        }
        {
            let mut state = state.lock().unwrap();
            state.pages.insert("far".into(), builder.snapshot());
            state.current = Some("far".into());
        }
        let update = |_: Update| {};
        let (mut worker, jobs, done) = recovery_worker(engine, &update);
        worker.read().unwrap();
        // A busy browser: the turn's time for stills is up after any
        // capture.
        worker.turn = StillsTurn {
            cast: Some(Duration::ZERO),
            idle: None,
        };
        worker.frames.on = true;
        // A still's work a turn: its file's read (which fails: none is
        // served) or its capture, not eight captures in a row. The tab's
        // turn ends, and its commands and the video's frames are looked
        // at.
        let work = || {
            let state = state.lock().unwrap();
            state.captures.len() + state.resource_reads.len()
        };
        worker.capture_stills_at(Instant::now());
        assert_eq!(state.lock().unwrap().resource_reads.len(), 1);
        assert!(state.lock().unwrap().captures.is_empty());
        assert!(worker.stills_pending, "the rest are still wanted");
        // The turns after it take the rest, one call each.
        let mut turns = 1;
        while state.lock().unwrap().captures.len() < 8 && turns < 40 {
            let before = work();
            worker.capture_stills_at(Instant::now());
            assert_eq!(work(), before + 1);
            turns += 1;
        }
        assert_eq!(state.lock().unwrap().captures.len(), 8);
        assert_eq!(turns, 16);
        for _ in 0..8 {
            assert_eq!(complete_recovery(&jobs, &done).3, StillOrigin::Screenshot);
        }
    }

    #[test]
    fn a_put_off_picture_near_the_view_is_asked_for_once() {
        use crate::testing::PageBuilder;
        let engine = FakeEngine::from_dir(std::path::Path::new("tests/fixtures")).unwrap();
        let state = engine.state.clone();
        let mut builder = PageBuilder::new("https://example.test/lazy", "lazy", 400.0, 800.0);
        // One just under the browser's viewport, one far down the page.
        for (n, y) in [(0, 900.0), (1, 9000.0)] {
            builder.image(
                builder.body(),
                &format!("https://example.test/{n}.png"),
                "image",
                Rect::new(0.0, y, 160.0, 90.0),
            );
        }
        {
            let mut state = state.lock().unwrap();
            state.pages.insert("lazy".into(), builder.snapshot());
            state.current = Some("lazy".into());
        }
        let update = |_: Update| {};
        let (mut worker, jobs, _done) = recovery_worker(engine, &update);
        worker.read().unwrap();
        let (near, far) = {
            let page = worker.page.as_ref().unwrap();
            (page.media[0].node, page.media[1].node)
        };
        state.lock().unwrap().not_loaded.extend([near, far]);
        let now = Instant::now();
        worker.capture_stills_at(now);
        worker.capture_stills_at(now);
        assert_eq!(
            state.lock().unwrap().woken,
            [near],
            "once, and not the far one"
        );
        assert!(jobs.try_recv().is_err(), "nothing to decode yet");
        // It loaded: its file is read as any picture's.
        state.lock().unwrap().not_loaded.remove(&near);
        state
            .lock()
            .unwrap()
            .resources
            .insert("https://example.test/0.png".into(), recovery_png());
        worker.capture_stills_at(now);
        assert_eq!(jobs.try_recv().unwrap().0.3, StillOrigin::Original);
    }

    /// A page 12000 CSS pixels tall with a picture at each of `tops`, in
    /// a browser whose viewport is 600 tall: the worker that read it, the
    /// engine's state, the decoder's jobs and the pictures' nodes.
    fn peek_worker<'a>(
        tops: &[f64],
        update: &'a dyn Fn(Update),
    ) -> (
        Worker<'a>,
        Arc<Mutex<crate::testing::FakeState>>,
        Receiver<Job>,
        Vec<NodeId>,
    ) {
        use crate::testing::PageBuilder;
        let engine = FakeEngine::from_dir(std::path::Path::new("tests/fixtures")).unwrap();
        let state = engine.state.clone();
        let mut builder = PageBuilder::new("https://example.test/shelf", "shelf", 400.0, 12000.0);
        for (n, y) in tops.iter().enumerate() {
            builder.image(
                builder.body(),
                &format!("https://example.test/{n}.png"),
                "image",
                Rect::new(0.0, *y, 160.0, 90.0),
            );
        }
        {
            let mut state = state.lock().unwrap();
            state.pages.insert("shelf".into(), builder.snapshot());
            state.current = Some("shelf".into());
            state.viewport_height = 600.0;
        }
        let (mut worker, jobs, _done) = recovery_worker(engine, update);
        worker.read().unwrap();
        let nodes = worker
            .page
            .as_ref()
            .unwrap()
            .media
            .iter()
            .map(|m| m.node)
            .collect();
        (worker, state, jobs, nodes)
    }

    /// The scrolls the engine was asked for.
    fn scrolls(state: &Arc<Mutex<crate::testing::FakeState>>) -> Vec<f64> {
        state
            .lock()
            .unwrap()
            .actions
            .iter()
            .filter_map(|action| match action {
                PageAction::ScrollTo(y) => Some(*y),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_picture_in_view_under_the_browsers_fold_is_shown_to_the_browser() {
        // The page gives a picture its source only once the browser's
        // viewport reaches it: one the view shows under that viewport's
        // fold (the projection packs more of the page into a screen), and
        // one far down that the view does not show.
        let updates = std::cell::RefCell::new(Vec::new());
        let update = |u: Update| updates.borrow_mut().push(u);
        let (mut worker, state, jobs, nodes) = peek_worker(&[900.0, 9000.0], &update);
        let (near, far) = (nodes[0], nodes[1]);
        {
            let mut state = state.lock().unwrap();
            state.not_loaded.extend([near, far]);
            state.lazy.extend([(near, 900.0), (far, 9000.0)]);
        }
        let now = Instant::now();
        worker.capture_stills_at(now);
        assert!(jobs.try_recv().is_err(), "nothing to decode yet");
        assert!(!worker.peek_pictures(now), "the view shows neither yet");
        // The app says the view shows the near one, with no pixels.
        worker.run_command(Command::Pictures(vec![near])).unwrap();
        assert!(
            !worker.peek_pictures(Instant::now()),
            "the view rests first"
        );
        updates.borrow_mut().clear();
        let rested = Instant::now() + PEEK_REST;
        assert!(!worker.peek_pictures(rested), "the scroll is seen at rest");
        let rested = rested + PEEK_REST;
        assert!(worker.peek_pictures(rested));
        // The browser was shown its place and put back: the reading
        // position is where it was, and the app heard of no scroll.
        assert_eq!(scrolls(&state), [750.0, 0.0]);
        assert_eq!(state.lock().unwrap().scroll_y, 0.0);
        assert!(
            !updates
                .borrow()
                .iter()
                .any(|u| matches!(u, Update::Metrics(_))),
            "the app is told of no scroll"
        );
        {
            let state = state.lock().unwrap();
            assert!(!state.not_loaded.contains(&near), "the near one loaded");
            assert!(state.not_loaded.contains(&far), "the far one was left");
        }
        // Loaded, it is captured as any picture.
        state
            .lock()
            .unwrap()
            .resources
            .insert("https://example.test/0.png".into(), recovery_png());
        worker.capture_stills_at(rested);
        assert_eq!(jobs.try_recv().unwrap().0.3, StillOrigin::Original);
        // And the browser is shown nothing more.
        assert!(!worker.peek_pictures(rested + PEEK_AGAIN + PEEK_REST));
        assert_eq!(scrolls(&state).len(), 2);
    }

    #[test]
    fn a_picture_that_never_loads_stops_being_shown_to_the_browser() {
        let update = |_: Update| {};
        // One the page never gives a source, one whose load failed.
        let (mut worker, state, _jobs, nodes) = peek_worker(&[900.0, 2400.0], &update);
        let (never, failed) = (nodes[0], nodes[1]);
        {
            let mut state = state.lock().unwrap();
            state.not_loaded.extend([never, failed]);
            state.failed.insert(failed);
        }
        worker
            .run_command(Command::Pictures(vec![never, failed]))
            .unwrap();
        let mut now = Instant::now();
        let mut peeks = 0;
        for _ in 0..40 {
            now += PEEK_AGAIN + PEEK_REST;
            peeks += usize::from(worker.peek_pictures(now));
        }
        assert_eq!(peeks, usize::from(PEEKS), "then it is left as it is");
        // Each time to the one with no source, and back; never to the
        // one that failed.
        assert_eq!(scrolls(&state), [750.0, 0.0, 750.0, 0.0]);
        assert_eq!(state.lock().unwrap().scroll_y, 0.0);
    }

    #[test]
    fn many_pictures_under_the_fold_cost_a_few_peeks_each_of_one_viewport() {
        let update = |_: Update| {};
        // Forty down the page, none of which ever loads.
        let tops: Vec<f64> = (0..40).map(|n| 1000.0 + 200.0 * f64::from(n)).collect();
        let (mut worker, state, _jobs, nodes) = peek_worker(&tops, &update);
        state
            .lock()
            .unwrap()
            .not_loaded
            .extend(nodes.iter().copied());
        worker
            .run_command(Command::Pictures(nodes.clone()))
            .unwrap();
        let mut now = Instant::now();
        let mut turns = 0;
        // One peek a call at most, and the calls end.
        loop {
            now += PEEK_REST;
            let before = scrolls(&state).len();
            let peeked = worker.peek_pictures(now);
            assert_eq!(scrolls(&state).len() - before, if peeked { 2 } else { 0 });
            turns += 1;
            if turns > 400 {
                break;
            }
        }
        // Three fit in a viewport: fourteen places, each shown twice.
        let shown = scrolls(&state).len() / 2;
        assert!(shown <= 14 * usize::from(PEEKS), "{shown} peeks");
        assert!(shown >= 14, "{shown} peeks");
        assert_eq!(state.lock().unwrap().scroll_y, 0.0);
    }

    #[test]
    fn no_place_is_shown_while_frames_of_the_viewport_are_drawn() {
        let update = |_: Update| {};
        let (mut worker, state, _jobs, nodes) = peek_worker(&[900.0], &update);
        state.lock().unwrap().not_loaded.insert(nodes[0]);
        worker
            .run_command(Command::Pictures(nodes.clone()))
            .unwrap();
        let later = Instant::now() + PEEK_REST;
        // The pixel view draws the browser's own viewport.
        worker.pixels = true;
        assert!(!worker.peek_pictures(later));
        worker.pixels = false;
        // So does a video being cast.
        worker.frames.on = true;
        assert!(!worker.peek_pictures(later));
        worker.frames.on = false;
        assert!(scrolls(&state).is_empty());
        // One the browser's own viewport holds needs no peek either.
        let (mut worker, state, _jobs, nodes) = peek_worker(&[300.0], &update);
        state.lock().unwrap().not_loaded.insert(nodes[0]);
        worker.run_command(Command::Pictures(nodes)).unwrap();
        assert!(!worker.peek_pictures(Instant::now() + PEEK_REST));
        assert!(scrolls(&state).is_empty());
    }

    #[test]
    fn no_place_is_shown_while_the_browsers_scroll_is_on_its_way() {
        let update = |_: Update| {};
        let (mut worker, state, _jobs, nodes) = peek_worker(&[2900.0], &update);
        state.lock().unwrap().not_loaded.insert(nodes[0]);
        worker.run_command(Command::Pictures(nodes)).unwrap();
        // A wheel turn is animated: the scroll is somewhere new at each
        // look. A peek from there would put it back half way.
        let mut now = Instant::now();
        for y in [100.0, 200.0, 300.0] {
            now += PEEK_REST;
            state.lock().unwrap().scroll_y = y;
            assert!(!worker.peek_pictures(now), "at {y}");
        }
        assert!(scrolls(&state).is_empty());
        // At rest where it was last seen: shown, and put back there.
        now += PEEK_REST;
        assert!(worker.peek_pictures(now));
        assert_eq!(scrolls(&state), [2750.0, 300.0]);
    }

    /// A capture that is one flat colour, as Chrome's pixels of a picture
    /// it has not painted yet.
    fn blank_capture() -> Vec<u8> {
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(160, 90, image::Rgb([48, 52, 58]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        bytes.into_inner()
    }

    /// [`peek_worker`] with its decoder's other end, the pictures' files
    /// in a format that is not decoded: Chrome's pixels are taken.
    fn captured_worker<'a>(
        tops: &[f64],
        update: &'a dyn Fn(Update),
    ) -> (
        Worker<'a>,
        Arc<Mutex<crate::testing::FakeState>>,
        Receiver<Job>,
        Sender<StillCompletion>,
    ) {
        use crate::testing::PageBuilder;
        let engine = FakeEngine::from_dir(std::path::Path::new("tests/fixtures")).unwrap();
        let state = engine.state.clone();
        let mut builder = PageBuilder::new("https://example.test/shelf", "shelf", 400.0, 12000.0);
        for (n, y) in tops.iter().enumerate() {
            let src = format!("https://example.test/{n}.avif");
            builder.image(
                builder.body(),
                &src,
                "image",
                Rect::new(0.0, *y, 160.0, 90.0),
            );
            let mut state = state.lock().unwrap();
            state.resources.insert(src, b"not decoded here".to_vec());
        }
        {
            let mut state = state.lock().unwrap();
            state.pages.insert("shelf".into(), builder.snapshot());
            state.current = Some("shelf".into());
            state.viewport_height = 600.0;
        }
        let (mut worker, jobs, done) = recovery_worker(engine, update);
        worker.read().unwrap();
        (worker, state, jobs, done)
    }

    #[test]
    fn a_blank_capture_of_a_loaded_picture_is_taken_again() {
        let update = |_: Update| {};
        let (mut worker, state, jobs, done) = captured_worker(&[100.0], &update);
        // Chrome has the picture but has not painted it: its place is one
        // flat colour the first time.
        state
            .lock()
            .unwrap()
            .capture_steps
            .push_back(Some(blank_capture()));
        let now = Instant::now();
        worker.capture_stills_at(now);
        assert_eq!(complete_recovery(&jobs, &done).3, StillOrigin::Screenshot);
        worker.take_decoded_at(now);
        let media = worker.page.as_ref().unwrap().media[0].clone();
        assert!(
            media.picture.is_none() && media.still.is_none() && !media.empty,
            "a blank capture is not its picture, nor the end of it"
        );
        // Not before its time, then again: now Chrome has painted it.
        worker.capture_stills_at(now + BLANK_AGAIN[0] - Duration::from_millis(1));
        assert!(jobs.try_recv().is_err());
        worker.capture_stills_at(now + BLANK_AGAIN[0]);
        assert_eq!(complete_recovery(&jobs, &done).3, StillOrigin::Screenshot);
        worker.take_decoded_at(now + BLANK_AGAIN[0]);
        let media = worker.page.as_ref().unwrap().media[0].clone();
        assert!(media.picture.is_some() && media.captured && !media.empty);
        assert_eq!(state.lock().unwrap().captures.len(), 2);
    }

    #[test]
    fn a_picture_that_stays_blank_ends_empty_after_a_few_captures() {
        let update = |_: Update| {};
        let (mut worker, state, jobs, done) = captured_worker(&[100.0], &update);
        for _ in 0..8 {
            state
                .lock()
                .unwrap()
                .capture_steps
                .push_back(Some(blank_capture()));
        }
        let mut now = Instant::now();
        for _ in 0..8 {
            worker.capture_stills_at(now);
            if jobs
                .try_recv()
                .map(|job| done.send((job.0, Picture::decode_animated(&job.1).ok())))
                .is_ok()
            {
                worker.take_decoded_at(now);
            }
            now += Duration::from_secs(60);
        }
        // The first capture and one for each of BLANK_AGAIN, no more.
        assert_eq!(state.lock().unwrap().captures.len(), 1 + BLANK_AGAIN.len());
        assert!(worker.page.as_ref().unwrap().media[0].empty);
    }

    #[test]
    fn captures_outside_the_browsers_viewport_come_one_at_a_time() {
        let update = |_: Update| {};
        // One in the browser's viewport (600 tall), two under its fold,
        // too far apart for one capture.
        let (mut worker, state, jobs, _done) = captured_worker(&[100.0, 2000.0, 5000.0], &update);
        worker.metrics = Some(Metrics {
            scroll_y: 0.0,
            content_height: 12000.0,
            viewport_height: 600.0,
        });
        // A video is cast: its frames are of the viewport, so the page
        // is not scrolled for a still.
        worker.frames.on = true;
        worker.turn = StillsTurn {
            cast: None,
            idle: None,
        };
        let now = Instant::now();
        worker.capture_stills_at(now);
        // The one in view, and the nearest under the fold: a capture
        // there can make the page lay itself out again, so the next
        // waits for the page to say so.
        let taken = |state: &Arc<Mutex<crate::testing::FakeState>>| -> Vec<f64> {
            state.lock().unwrap().captures.iter().map(|r| r.y).collect()
        };
        assert_eq!(taken(&state), [100.0, 2000.0]);
        worker.capture_stills_at(now + SHOT_SETTLE - Duration::from_millis(1));
        assert_eq!(taken(&state).len(), 2, "not before the page had its time");
        worker.capture_stills_at(now + SHOT_SETTLE);
        assert_eq!(taken(&state), [100.0, 2000.0, 5000.0]);
        assert_eq!(jobs.try_iter().count(), 3);
    }

    #[test]
    fn a_still_outside_the_browsers_viewport_is_taken_with_the_page_scrolled_to_it() {
        let update = |_: Update| {};
        // Two in the browser's viewport (600 tall), two under its fold.
        let (mut worker, state, jobs, _done) =
            captured_worker(&[100.0, 300.0, 2000.0, 5000.0], &update);
        worker.metrics = Some(Metrics {
            scroll_y: 0.0,
            content_height: 12000.0,
            viewport_height: 600.0,
        });
        let now = Instant::now();
        worker.capture_stills_at(now);
        // Those the viewport holds are taken at once, where the page is.
        // A capture that scrolls the page waits until Chrome's scroll
        // has been seen at rest: a wheel turn in flight is not cut short.
        assert_eq!(state.lock().unwrap().shown.len(), 1);
        worker.capture_stills_at(now + PEEK_REST - Duration::from_millis(1));
        assert_eq!(state.lock().unwrap().shown.len(), 1);
        // The scroll moved meanwhile (the wheel's animation): not yet.
        state.lock().unwrap().scroll_y = 40.0;
        worker.capture_stills_at(now + PEEK_REST);
        assert_eq!(
            state.lock().unwrap().shown.len(),
            1,
            "the scroll is on its way"
        );
        state.lock().unwrap().scroll_y = 0.0;
        worker.capture_stills_at(now + 2 * PEEK_REST);
        assert_eq!(state.lock().unwrap().shown.len(), 1, "seen there only now");
        worker.run_command(Command::Pictures(vec![-1])).unwrap();
        // A scroll of ours starts the rest again.
        worker.run_command(Command::Wheel(0.0)).unwrap();
        worker.capture_stills_at(now + 3 * PEEK_REST);
        assert_eq!(
            state.lock().unwrap().shown.len(),
            1,
            "a wheel turn was just sent"
        );
        // (Pictures waiting for a peek, looked at every rest, hold no
        // capture back.)
        worker.peek_pictures(now + 4 * PEEK_REST);
        worker.capture_stills_at(now + 4 * PEEK_REST);
        // Those the viewport holds, in one capture where the page is;
        // each of the others with the page scrolled to it, in the
        // viewport's middle: no capture of what the viewport does not
        // hold, for which the page is laid out for a larger window.
        let shown: Vec<(f64, f64, f64)> = state
            .lock()
            .unwrap()
            .shown
            .iter()
            .map(|(region, to)| (region.y, region.height, *to))
            .collect();
        assert_eq!(
            shown,
            [
                (100.0, 290.0, 0.0),
                (2000.0, 90.0, 1745.0),
                (5000.0, 90.0, 4745.0)
            ]
        );
        assert_eq!(state.lock().unwrap().captures.len(), 3);
        assert_eq!(jobs.try_iter().count(), 4);
        // A picture taller than the viewport cannot be shown whole: it
        // is taken as before.
        assert_eq!(
            scroll_to_show(
                &worker.metrics.unwrap(),
                &Rect::new(0.0, 2000.0, 160.0, 700.0)
            ),
            None
        );
    }

    #[test]
    fn a_twin_of_a_picture_whose_file_was_at_the_decoder_is_read_again() {
        use crate::testing::PageBuilder;
        let update = |_: Update| {};
        let engine = FakeEngine::from_dir(std::path::Path::new("tests/fixtures")).unwrap();
        let state = engine.state.clone();
        let page = |wrapped: bool| {
            let mut builder =
                PageBuilder::new("https://example.test/shelf", "shelf", 400.0, 1200.0);
            let parent = if wrapped {
                builder.element(
                    builder.body(),
                    "DIV",
                    &[],
                    &[],
                    Some(Rect::new(0.0, 0.0, 400.0, 600.0)),
                )
            } else {
                builder.body()
            };
            builder.image(
                parent,
                "https://example.test/0.png",
                "image",
                Rect::new(0.0, 100.0, 160.0, 90.0),
            );
            builder.snapshot()
        };
        {
            let mut state = state.lock().unwrap();
            state
                .resources
                .insert("https://example.test/0.png".into(), recovery_two_tone_png());
            state.pages.insert("shelf".into(), page(false));
            state.current = Some("shelf".into());
        }
        let (mut worker, jobs, done) = recovery_worker(engine, &update);
        worker.read().unwrap();
        let now = Instant::now();
        worker.capture_stills_at(now);
        // Its file is at the decoder when the page replaces the element
        // with a twin: what comes back is under the old element's key,
        // and dropped. The twin's file is read and decoded in its turn.
        let old = jobs.try_recv().unwrap();
        state
            .lock()
            .unwrap()
            .pages
            .insert("shelf".into(), page(true));
        worker.read().unwrap();
        done.send((old.0, Picture::decode_animated(&old.1).ok()))
            .unwrap();
        worker.take_decoded_at(now);
        assert!(worker.page.as_ref().unwrap().media[0].picture.is_none());
        let later = Instant::now() + Duration::from_secs(1);
        worker.capture_stills_at(later);
        assert_eq!(complete_recovery(&jobs, &done).3, StillOrigin::Original);
        worker.take_decoded_at(later);
        assert!(worker.page.as_ref().unwrap().media[0].picture.is_some());
    }

    #[test]
    fn a_still_whose_box_moved_by_the_next_reading_is_taken_again() {
        use crate::testing::PageBuilder;
        let update = |_: Update| {};
        let (mut worker, state, jobs, done) = captured_worker(&[100.0], &update);
        let mut now = Instant::now();
        worker.capture_stills_at(now);
        complete_recovery(&jobs, &done);
        worker.take_decoded_at(now);
        assert_eq!(state.lock().unwrap().captures.len(), 1);
        // The page was moving when its pixels were taken: by the next
        // reading the picture's box is somewhere else, so what was taken
        // may not be the picture. It is taken again where the box is.
        let moved_to = |y: f64| {
            let mut builder =
                PageBuilder::new("https://example.test/shelf", "shelf", 400.0, 12000.0);
            builder.image(
                builder.body(),
                "https://example.test/0.avif",
                "image",
                Rect::new(0.0, y, 160.0, 90.0),
            );
            state
                .lock()
                .unwrap()
                .pages
                .insert("shelf".into(), builder.snapshot());
        };
        for (n, y) in [160.0, 220.0].into_iter().enumerate() {
            moved_to(y);
            worker.read().unwrap();
            // The picture shown stays until the new one comes.
            assert!(worker.page.as_ref().unwrap().media[0].picture.is_some());
            now += Duration::from_secs(1);
            worker.capture_stills_at(now);
            complete_recovery(&jobs, &done);
            worker.take_decoded_at(now);
            let captures = state.lock().unwrap().captures.clone();
            assert_eq!(captures.len(), n + 2);
            assert_eq!(captures[n + 1].y, y);
        }
        // Twice at most: a picture that moves at every reading (a
        // carousel) is not taken for ever.
        moved_to(280.0);
        worker.read().unwrap();
        worker.capture_stills_at(now + Duration::from_secs(1));
        assert!(jobs.try_recv().is_err());
        // And one that stays where it was taken is not taken again.
        let (mut worker, state, jobs, done) = captured_worker(&[100.0], &update);
        worker.capture_stills_at(now);
        complete_recovery(&jobs, &done);
        worker.take_decoded_at(now);
        worker.read().unwrap();
        worker.capture_stills_at(now + Duration::from_secs(1));
        assert!(jobs.try_recv().is_err());
        assert_eq!(state.lock().unwrap().captures.len(), 1);
    }

    #[test]
    fn a_picture_whose_element_is_replaced_by_a_twin_keeps_its_still() {
        use crate::testing::PageBuilder;
        let update = |_: Update| {};
        let (mut worker, state, jobs, done) = captured_worker(&[100.0, 300.0], &update);
        let now = Instant::now();
        worker.capture_stills_at(now);
        for _ in 0..2 {
            complete_recovery(&jobs, &done);
        }
        worker.take_decoded_at(now);
        let before = worker.page.clone().unwrap();
        assert!(before.media.iter().all(|m| m.picture.is_some()));
        let captures = state.lock().unwrap().captures.len();
        let reads = state.lock().unwrap().resource_reads.len();
        // The page renders its shelf again (as when a capture outside
        // the viewport resizes it): the same pictures, in new elements.
        let mut builder = PageBuilder::new("https://example.test/shelf", "shelf", 400.0, 12000.0);
        let shelf = builder.element(
            builder.body(),
            "DIV",
            &[],
            &[],
            Some(Rect::new(0.0, 0.0, 400.0, 600.0)),
        );
        for (n, y) in [100.0, 300.0].iter().enumerate() {
            let src = format!("https://example.test/{n}.avif");
            builder.image(shelf, &src, "image", Rect::new(0.0, *y, 160.0, 90.0));
        }
        state
            .lock()
            .unwrap()
            .pages
            .insert("shelf".into(), builder.snapshot());
        worker.read().unwrap();
        let after = worker.page.clone().unwrap();
        assert_eq!(after.media.len(), 2);
        for (old, new) in before.media.iter().zip(&after.media) {
            assert_ne!(old.node, new.node, "another element");
            assert_eq!(old.picture, new.picture, "with the first one's pixels");
            assert!(new.captured);
        }
        // And nothing is read or captured for them again: a capture
        // would have the page render the shelf once more, for ever.
        worker.capture_stills_at(now + Duration::from_secs(60));
        assert!(jobs.try_recv().is_err());
        assert_eq!(state.lock().unwrap().captures.len(), captures);
        assert_eq!(state.lock().unwrap().resource_reads.len(), reads);
    }

    #[test]
    fn a_part_of_a_capture_is_cut_at_its_scale() {
        // A capture of a 100 x 50 band at two device pixels a CSS pixel.
        let image =
            image::RgbaImage::from_fn(200, 100, |x, y| image::Rgba([x as u8, y as u8, 0, 255]));
        let band = Rect::new(10.0, 20.0, 100.0, 50.0);
        let png = cut_png(&image, &band, &Rect::new(30.0, 40.0, 16.0, 8.0)).unwrap();
        let part = image::load_from_memory(&png).unwrap().to_rgba8();
        assert_eq!((part.width(), part.height()), (32, 16));
        assert_eq!(part.get_pixel(0, 0).0, [40, 40, 0, 255]);
        // A box outside the capture is nothing.
        assert!(cut_png(&image, &band, &Rect::new(500.0, 40.0, 16.0, 8.0)).is_none());
        assert_eq!(
            union_of(&band, &Rect::new(0.0, 60.0, 20.0, 30.0)),
            Rect::new(0.0, 20.0, 110.0, 70.0)
        );
    }

    #[test]
    fn recovery_original_retry_honors_later_failed_screenshot_due() {
        let engine = recovery_engine(1);
        let state = engine.state.clone();
        state
            .lock()
            .unwrap()
            .capture_steps
            .push_back(Some(recovery_png()[..41].to_vec()));
        let update = |_: Update| {};
        let (mut worker, jobs, done) = recovery_worker(engine, &update);
        worker.read().unwrap();
        let now = Instant::now();
        worker.capture_stills_at(now);
        complete_recovery(&jobs, &done);
        worker.take_decoded_at(now + Duration::from_millis(100));
        worker.capture_stills_at(now + Duration::from_millis(500));
        assert_eq!(state.lock().unwrap().resource_reads.len(), 2);
        assert_eq!(
            state.lock().unwrap().captures.len(),
            1,
            "original retry cannot pull a failed fallback forward"
        );
        assert!(jobs.try_recv().is_err());
        worker.capture_stills_at(now + Duration::from_millis(599));
        assert_eq!(state.lock().unwrap().captures.len(), 1);
        worker.capture_stills_at(now + Duration::from_millis(600));
        assert_eq!(state.lock().unwrap().captures.len(), 2);
        assert_eq!(complete_recovery(&jobs, &done).3, StillOrigin::Screenshot);
        worker.take_decoded_at(now + Duration::from_millis(600));
    }

    #[test]
    fn recovery_unsupported_data_and_drawing_sources_keep_stable_fallbacks() {
        use crate::testing::PageBuilder;
        let engine = recovery_engine(0);
        let state = engine.state.clone();
        let mut builder = PageBuilder::new("https://example.test/recovery", "test", 400.0, 800.0);
        builder.image(
            builder.body(),
            "data:image/svg+xml;base64,PHN2Zy8+",
            "data",
            Rect::new(0.0, 0.0, 16.0, 16.0),
        );
        builder.image(
            builder.body(),
            "https://example.test/unsupported",
            "unsupported",
            Rect::new(0.0, 20.0, 16.0, 16.0),
        );
        builder.element(
            builder.body(),
            "SVG",
            &[],
            &[],
            Some(Rect::new(0.0, 40.0, 16.0, 16.0)),
        );
        {
            let mut state = state.lock().unwrap();
            state.pages.insert("recovery".into(), builder.snapshot());
            state.resources.insert(
                "https://example.test/unsupported".into(),
                b"<svg/>".to_vec(),
            );
        }
        let update = |_: Update| {};
        let (mut worker, jobs, done) = recovery_worker(engine, &update);
        worker.read().unwrap();
        let now = Instant::now();
        worker.capture_stills_at(now);
        for _ in 0..3 {
            assert_eq!(complete_recovery(&jobs, &done).3, StillOrigin::Screenshot);
        }
        worker.take_decoded_at(now);
        for millis in [0, 500, 2500, 10500, 40500, 70500] {
            worker.read().unwrap();
            worker.capture_stills_at(now + Duration::from_millis(millis));
            assert!(jobs.try_recv().is_err());
        }
        assert!(
            worker
                .page
                .as_ref()
                .unwrap()
                .media
                .iter()
                .all(|m| m.picture.is_some())
        );
        assert_eq!(state.lock().unwrap().resource_reads.len(), 1);
        // The three are near each other: one capture of their band.
        assert_eq!(state.lock().unwrap().captures.len(), 1);
    }

    #[test]
    fn recovery_failed_replacement_keeps_same_key_good_pixels() {
        let engine = recovery_engine(1);
        let state = engine.state.clone();
        state.lock().unwrap().resource_steps.insert(
            "https://example.test/0.png".into(),
            [None, Some(recovery_png()[..41].to_vec())].into(),
        );
        let update = |_: Update| {};
        let (mut worker, jobs, done) = recovery_worker(engine, &update);
        worker.read().unwrap();
        let now = Instant::now();
        worker.capture_stills_at(now);
        complete_recovery(&jobs, &done);
        worker.take_decoded_at(now);
        let good = worker.page.clone().unwrap();
        let due = now + Duration::from_millis(500);
        worker.capture_stills_at(due);
        complete_recovery(&jobs, &done); // actual decode rejects corrupt replacement
        worker.take_decoded_at(due);
        assert_eq!(worker.page.as_ref(), Some(&good));
        state.lock().unwrap().capture_steps.push_back(None);
        worker.capture_stills_at(due); // guarded fallback itself fails
        assert_eq!(worker.page.as_ref(), Some(&good));
        worker.read().unwrap();
        assert_eq!(worker.page.as_ref(), Some(&good));
        worker.capture_stills_at(due + Duration::from_millis(499));
        assert!(jobs.try_recv().is_err());
        worker.capture_stills_at(due + Duration::from_millis(500));
        complete_recovery(&jobs, &done);
        worker.take_decoded_at(due + Duration::from_millis(500));
        assert_image_only(&good, worker.page.as_ref().unwrap());
        assert_eq!(state.lock().unwrap().resource_reads.len(), 2);
    }

    fn recovery_svg_snapshot(change: &str, fill: &str) -> crate::engine::PageSnapshot {
        use crate::testing::PageBuilder;
        let url = if change == "document" {
            "https://other.test/page"
        } else {
            "https://example.test/recovery"
        };
        let mut builder = PageBuilder::new(url, "drawing", 400.0, 800.0);
        if change == "node" {
            builder.element(builder.body(), "BR", &[], &[], None);
        }
        if change != "removed" {
            let src = if change == "source" {
                "https://example.test/changed.png"
            } else {
                "https://example.test/drawing.png"
            };
            let kind = if change == "kind" { "IMG" } else { "SVG" };
            builder.element(
                builder.body(),
                kind,
                &[("src", src), ("fill", fill)],
                &[],
                Some(Rect::new(
                    0.0,
                    0.0,
                    if change == "width" { 20.0 } else { 16.0 },
                    if change == "height" { 20.0 } else { 16.0 },
                )),
            );
        }
        builder.snapshot()
    }

    #[test]
    fn recovery_accepted_svg_continuity_is_pruned_on_every_identity_change() {
        for change in [
            "revision", "source", "width", "height", "kind", "node", "document", "removed",
        ] {
            let engine = recovery_engine(0);
            let state = engine.state.clone();
            {
                let mut state = state.lock().unwrap();
                state
                    .pages
                    .insert("recovery".into(), recovery_svg_snapshot("", "red"));
                state
                    .resources
                    .insert("https://example.test/drawing.png".into(), recovery_png());
            }
            let update = |_: Update| {};
            let (mut worker, jobs, done) = recovery_worker(engine, &update);
            worker.read().unwrap();
            let now = Instant::now();
            worker.capture_stills_at(now);
            let owner = complete_recovery(&jobs, &done);
            worker.take_decoded_at(now);
            let good = worker.page.clone().unwrap();
            assert!(good.media[0].picture.is_some());
            assert_eq!(worker.svg_accepted[&owner.1.0].owner, owner);
            state
                .lock()
                .unwrap()
                .pages
                .insert("recovery".into(), recovery_svg_snapshot(change, "blue"));
            let next = worker.read().unwrap();
            if change == "revision" {
                assert_eq!(next.media[0].picture, good.media[0].picture);
                assert_eq!(next.media[0].still, good.media[0].still);
                assert_eq!(
                    worker.svg_accepted[&owner.1.0].owner, owner,
                    "display continuity keeps original provenance, not new-key success"
                );
            } else {
                assert!(
                    next.media
                        .iter()
                        .all(|m| m.picture.is_none() && m.still.is_none()),
                    "{change}"
                );
                assert!(worker.svg_accepted.is_empty(), "{change}");
            }
            assert!(worker.pictures.is_empty());
            assert!(worker.recovery.is_empty());
        }
    }

    #[test]
    fn recovery_svg_late_revision_cannot_change_accepted_fallback_or_current_pending() {
        let engine = recovery_engine(0);
        let state = engine.state.clone();
        {
            let mut state = state.lock().unwrap();
            state
                .pages
                .insert("recovery".into(), recovery_svg_snapshot("", "red"));
            state
                .resources
                .insert("https://example.test/drawing.png".into(), recovery_png());
        }
        let update = |_: Update| {};
        let (mut worker, jobs, done) = recovery_worker(engine, &update);
        worker.read().unwrap();
        let now = Instant::now();
        worker.capture_stills_at(now);
        let first = complete_recovery(&jobs, &done);
        worker.take_decoded_at(now);
        let good = worker.page.clone().unwrap();
        state.lock().unwrap().pages.insert(
            "recovery".into(),
            recovery_svg_snapshot("revision", "green"),
        );
        worker.read().unwrap();
        worker.capture_stills_at(now);
        let (late, bytes) = jobs.try_recv().unwrap();
        state
            .lock()
            .unwrap()
            .pages
            .insert("recovery".into(), recovery_svg_snapshot("revision", "blue"));
        worker.read().unwrap();
        worker.capture_stills_at(now);
        let (current, current_bytes) = jobs.try_recv().unwrap();
        done.send((late, Picture::decode_animated(&bytes).ok()))
            .unwrap();
        worker.take_decoded_at(now);
        assert_eq!(
            worker.page.as_ref().unwrap().media[0].picture,
            good.media[0].picture
        );
        assert_eq!(
            worker.page.as_ref().unwrap().media[0].still,
            good.media[0].still
        );
        assert_eq!(worker.svg_accepted[&first.1.0].owner, first);
        assert!(
            worker.pictures.is_empty(),
            "old data never becomes current-key success"
        );
        assert_eq!(
            worker.recovery[&current.1].pending.as_ref().unwrap().0,
            current.2
        );
        assert_eq!(worker.outstanding.len(), 1);
        done.send((
            current.clone(),
            Picture::decode_animated(&current_bytes).ok(),
        ))
        .unwrap();
        worker.take_decoded_at(now);
        assert_eq!(worker.svg_accepted[&first.1.0].owner, current);
        assert!(worker.pictures.contains_key(&current.1));
        assert_eq!(worker.svg_accepted.len(), 1);
    }

    #[test]
    fn recovery_late_same_key_completions_never_clear_a_new_attempt() {
        for newest_first in [false, true] {
            let engine = recovery_engine(1);
            let state = engine.state.clone();
            let original = state.lock().unwrap().pages["recovery"].clone();
            let update = |_: Update| {};
            let (mut worker, jobs, done) = recovery_worker(engine, &update);
            worker.read().unwrap();
            let now = Instant::now();
            worker.capture_stills_at(now);
            let (old, bytes) = jobs.try_recv().unwrap();
            // The same key reappears while its pruned old attempt is still in flight.
            state
                .lock()
                .unwrap()
                .pages
                .insert("recovery".into(), recovery_svg_snapshot("", "red"));
            worker.read().unwrap();
            state
                .lock()
                .unwrap()
                .pages
                .insert("recovery".into(), original);
            worker.read().unwrap();
            worker.capture_stills_at(now);
            let (new, _) = jobs.try_recv().unwrap();
            assert_eq!(old.1, new.1);
            assert_ne!(old.2, new.2);
            let picture = Picture::decode_animated(&bytes).unwrap();
            if newest_first {
                done.send((new.clone(), Some(picture.clone()))).unwrap();
            }
            done.send((
                old,
                Some(Picture::from_rgba(1, 1, vec![255, 0, 0, 255]).unwrap()),
            ))
            .unwrap();
            worker.take_decoded_at(now);
            if !newest_first {
                assert_eq!(
                    worker.outstanding.len(),
                    1,
                    "old completion releases no newer slot"
                );
                assert_eq!(
                    worker
                        .recovery
                        .values()
                        .next()
                        .unwrap()
                        .pending
                        .as_ref()
                        .unwrap()
                        .0,
                    new.2
                );
                assert!(worker.page.as_ref().unwrap().media[0].picture.is_none());
                done.send((new, Some(picture.clone()))).unwrap();
                worker.take_decoded_at(now);
            }
            assert_eq!(
                worker.page.as_ref().unwrap().media[0].picture.as_ref(),
                Some(&picture)
            );
            assert!(worker.outstanding.is_empty());
        }
    }

    #[test]
    fn recovery_churn_prunes_live_state_but_late_jobs_release_transport_once() {
        use crate::testing::PageBuilder;
        let engine = recovery_engine(1);
        let state = engine.state.clone();
        let update = |_: Update| {};
        let (mut worker, jobs, done) = recovery_worker(engine, &update);
        let now = Instant::now();
        let mut pending = Vec::new();
        let mut previous = None;
        for n in 0..12 {
            // Same node with a changed source/size; navigation reuses node IDs too.
            let url = if n < 6 {
                "https://example.test/recovery"
            } else {
                "https://example.test/navigation"
            };
            let mut builder = PageBuilder::new(url, "recovery", 400.0, 800.0);
            builder.image(
                builder.body(),
                &format!("https://example.test/{n}.png"),
                "image",
                Rect::new(0.0, 0.0, 16.0 + n as f64, 16.0),
            );
            state
                .lock()
                .unwrap()
                .pages
                .insert("recovery".into(), builder.snapshot());
            let page = worker.read().unwrap();
            assert!(page.media[0].picture.is_none());
            assert!(page.media[0].still.is_none());
            let key = key_of(&page.media[0]);
            if let Some(old) = previous {
                assert_ne!(old, key);
            }
            previous = Some(key);
            worker.capture_stills_at(now);
            pending.extend(jobs.try_iter());
            assert!(worker.recovery.len() <= 1);
            assert!(worker.stills.len() <= 1);
            assert!(worker.pictures.is_empty());
            assert!(worker.outstanding.len() <= 8);
        }
        assert_eq!(pending.len(), 8, "churn cannot queue unbounded old jobs");
        let (old, bytes) = pending.pop().unwrap();
        done.send((old.clone(), Picture::decode_animated(&bytes).ok()))
            .unwrap();
        worker.take_decoded_at(now);
        assert_eq!(worker.outstanding.len(), 7);
        worker.capture_stills_at(now);
        let (new, bytes) = jobs.try_recv().unwrap();
        assert_eq!(worker.outstanding.len(), 8);
        // A duplicate completion cannot make room a second time.
        done.send((old, None)).unwrap();
        worker.take_decoded_at(now);
        assert_eq!(worker.outstanding.len(), 8);
        done.send((new, Picture::decode_animated(&bytes).ok()))
            .unwrap();
        worker.take_decoded_at(now);
        assert!(worker.page.as_ref().unwrap().media[0].picture.is_some());
        for (id, bytes) in pending {
            done.send((id, Picture::decode_animated(&bytes).ok()))
                .unwrap();
        }
        worker.take_decoded_at(now);
        assert!(worker.outstanding.is_empty());
        state
            .lock()
            .unwrap()
            .pages
            .insert("recovery".into(), recovery_svg_snapshot("", "red"));
        worker.read().unwrap();
        worker.capture_stills_at(now);
        let (removed, bytes) = jobs.try_recv().unwrap();
        let builder = PageBuilder::new("https://example.test/recovery", "empty", 400.0, 800.0);
        state
            .lock()
            .unwrap()
            .pages
            .insert("recovery".into(), builder.snapshot());
        worker.read().unwrap();
        assert!(worker.recovery.is_empty());
        assert!(worker.stills.is_empty());
        assert!(worker.pictures.is_empty());
        done.send((removed, Picture::decode_animated(&bytes).ok()))
            .unwrap();
        worker.take_decoded_at(now);
        assert!(worker.outstanding.is_empty());
        assert!(worker.page.as_ref().unwrap().media.is_empty());
        assert!(worker.svg_accepted.is_empty());
    }

    #[test]
    fn source_publication_pairs_all_five_paths_and_reuses_passive_relations() {
        use crate::engine::{Frame, LiveRead, PageSnapshot, Playback};
        use crate::testing::PageBuilder;
        use std::{cell::RefCell, io};
        struct State {
            snapshot: PageSnapshot,
            text: &'static str,
            time: f64,
            interactive: bool,
            snapshots: usize,
        }
        struct Source(Arc<Mutex<State>>);
        impl crate::engine::sealed::Sealed for Source {}
        impl Engine for Source {
            fn resize(&mut self, _: u16, _: u16) -> io::Result<()> {
                Ok(())
            }
            fn open(&mut self, _: TabId, _: &str) -> io::Result<()> {
                Ok(())
            }
            fn history(&mut self, _: TabId, _: HistoryStep) -> io::Result<()> {
                Ok(())
            }
            fn state(&self, _: TabId) -> PageState {
                PageState::default()
            }
            fn snapshot(&mut self, _: TabId) -> io::Result<PageSnapshot> {
                let mut state = self.0.lock().unwrap();
                state.snapshots += 1;
                Ok(state.snapshot.clone())
            }
            fn capture(&mut self, _: TabId, _: Rect, _: Format) -> io::Result<Frame> {
                Err(io::Error::other("no capture"))
            }
            fn act(&mut self, _: TabId, _: &PageAction) -> io::Result<()> {
                Ok(())
            }
            fn events(&mut self) -> Vec<EngineEvent> {
                Vec::new()
            }
            fn resource(&mut self, _: TabId, _: &str) -> io::Result<Vec<u8>> {
                Ok(include_bytes!("../tests/fixtures/glow.png").to_vec())
            }
            fn playback(&mut self, _: TabId, _: NodeId) -> io::Result<Playback> {
                Ok(Playback {
                    paused: false,
                    time: self.0.lock().unwrap().time,
                    ready: 4,
                    ..Default::default()
                })
            }
            fn read_live(&mut self, _: TabId, _: NodeId, _: bool) -> io::Result<LiveRead> {
                let state = self.0.lock().unwrap();
                Ok(LiveRead {
                    order: vec![7],
                    fresh: vec![(7, serde_json::json!([{"t": state.text}]))],
                    first_shown: Some(7),
                    interactive: state.interactive,
                })
            }
        }
        let mut builder = PageBuilder::new("https://example.test/a", "source", 400.0, 400.0);
        let left = builder.element(builder.body(), "DIV", &[], &[], None);
        let right = builder.element(builder.body(), "DIV", &[], &[], None);
        let text = builder.text(left, "Words", Rect::new(0.0, 0.0, 100.0, 18.0));
        builder.image(
            builder.body(),
            "https://example.test/a.png",
            "image",
            Rect::new(0.0, 30.0, 100.0, 100.0),
        );
        builder.element(
            builder.body(),
            "VIDEO",
            &[("src", "https://example.test/a.webm")],
            &[],
            Some(Rect::new(0.0, 140.0, 100.0, 100.0)),
        );
        let log = builder.element(
            builder.body(),
            "DIV",
            &[("role", "log")],
            &[],
            Some(Rect::new(120.0, 30.0, 100.0, 100.0)),
        );
        let entry = builder.element(
            log,
            "DIV",
            &[],
            &[],
            Some(Rect::new(120.0, 30.0, 100.0, 18.0)),
        );
        builder.text(entry, "first", Rect::new(120.0, 30.0, 100.0, 18.0));
        let state = Arc::new(Mutex::new(State {
            snapshot: builder.snapshot(),
            text: "first",
            time: 0.0,
            interactive: false,
            snapshots: 0,
        }));
        let engine: Box<dyn Engine> = Box::new(Source(state.clone()));
        let updates = RefCell::new(Vec::new());
        let paired = |update: Update, source: Option<SourcePage>| {
            if let Update::Page(page) = update {
                let source = source.expect("every Page has its source");
                assert!(Arc::ptr_eq(&page, source.page()));
                updates.borrow_mut().push(source);
            } else {
                assert!(source.is_none());
            }
        };
        let legacy = |_: Update| panic!("source publication must use paired callback");
        let (decode, jobs) = mpsc::channel();
        let (done, decoded) = mpsc::channel();
        let (decode_inline, _inline_jobs) = mpsc::channel();
        let (_inline_done, decoded_inline) = mpsc::channel();
        let mut worker = Worker {
            engine,
            update: &legacy,
            source_update: Some(&paired),
            source: None,
            revisions: Revisions::new(),
            page: None,
            state: PageState::default(),
            dirty: None,
            last_read: None,
            refused: false,
            stills: HashMap::new(),
            pictures: HashMap::new(),
            decode,
            decoded,
            recovery: HashMap::new(),
            svg_accepted: HashMap::new(),
            outstanding: HashSet::new(),
            next_attempt: 0,
            inline: HashMap::new(),
            inline_asked: HashSet::new(),
            inline_loader: None,
            decode_inline,
            decoded_inline,
            metrics: None,
            frames: Frames::default(),
            on_screen: HashSet::new(),
            intervals: HashMap::new(),
            last_frame: None,
            starved: false,
            scale: 1.0,
            scale_given: 1.0,
            area_given: None,
            view_width: None,
            view_at: None,
            shown_time: HashMap::new(),
            live: HashMap::new(),
            appended: HashSet::new(),
            settle: None,
            stills_pending: false,
            originals_pending: false,
            woken: HashSet::new(),
            peek: Peeks::default(),
            shot_outside: None,
            readings: 0,
            scroll_seen: None,
            scrolled_at: None,
            turn: StillsTurn::default(),
            pixel_scale: 1.0,
            screen_last: None,
            theatre: None,
            pixels: false,
            pixels_cast: false,
            screen_at: None,
            canvases: HashMap::new(),
            asked: None,
            tab_pages: Vec::new(),
            cast: CastWatch::default(),
            aside: Aside::default(),
        };
        worker.read().unwrap();
        let first = updates.borrow()[0].clone();
        worker.read().unwrap();
        assert_eq!(updates.borrow().len(), 1, "identical read is silent");
        state.lock().unwrap().text = "changed live text";
        worker.read_live();
        assert_eq!(updates.borrow().len(), 2);
        assert_eq!(
            worker.page.as_ref().unwrap().logs[0].entries[0].text(),
            "changed live text"
        );
        state.lock().unwrap().time = 1.0;
        worker.follow_playback();
        assert_eq!(updates.borrow().len(), 3);
        worker.capture_stills();
        assert_eq!(updates.borrow().len(), 4);
        let (job, _) = jobs.try_recv().unwrap();
        done.send((
            job.clone(),
            Some(Picture::from_rgba(1, 1, vec![255, 0, 0, 255]).unwrap()),
        ))
        .unwrap();
        worker.take_decoded();
        assert_eq!(updates.borrow().len(), 5);
        for source in updates.borrow().iter() {
            assert!(Arc::ptr_eq(&first.relations, &source.relations));
        }
        state.lock().unwrap().snapshot.dom["documents"][0]["nodes"]["parentIndex"][text] =
            serde_json::json!(right);
        let before = worker.page.clone().unwrap();
        worker.read().unwrap();
        assert_eq!(
            updates.borrow().len(),
            6,
            "relationship-only read publishes"
        );
        let changed = updates.borrow().last().unwrap().clone();
        assert_eq!(changed.page(), &before);
        assert!(!first.same_relations(&changed));
        let control = builder.element(
            entry,
            "A",
            &[("href", "/guarded")],
            &[("display", "inline")],
            Some(Rect::new(120.0, 50.0, 100.0, 18.0)),
        );
        builder.text(
            control,
            "Guarded live action",
            Rect::new(120.0, 50.0, 100.0, 18.0),
        );
        let before_reads = {
            let mut state = state.lock().unwrap();
            state.snapshot = builder.snapshot();
            state.interactive = true;
            state.snapshots
        };
        worker.read_live();
        // The snapshot is due, as a ping's is: the loop reads it (on the
        // reader's thread when the engine has one), not this turn.
        assert_eq!(state.lock().unwrap().snapshots, before_reads);
        assert!(worker.dirty.is_some(), "interactive log asks for a reading");
        worker.read().unwrap();
        assert_eq!(
            state.lock().unwrap().snapshots,
            before_reads + 1,
            "interactive log takes a complete source snapshot"
        );
        assert_eq!(updates.borrow().len(), 7);
        let active = worker.page.as_ref().unwrap();
        assert_eq!(active.controls.len(), 1);
        assert!(active.check(&active.controls[0].binding(active)).is_ok());
        state.lock().unwrap().snapshot =
            PageBuilder::new("https://example.test/b", "new", 400.0, 400.0).snapshot();
        worker.read().unwrap();
        let nav = updates.borrow().last().unwrap().clone();
        assert_ne!(nav.page().document, first.page().document);
        done.send((
            job,
            Some(Picture::from_rgba(1, 1, vec![0, 255, 0, 255]).unwrap()),
        ))
        .unwrap();
        worker.take_decoded();
        assert_eq!(
            updates.borrow().len(),
            8,
            "stale decode cannot republish an old pair"
        );
    }

    #[test]
    fn video_captures_due_whole_regions_missing_from_fresh_or_quiet_screencasts() {
        use crate::{engine::Playback, testing::PageBuilder};
        use rich_embed::{FrameMeta, RgbFrame as Pixels, ScreencastFrame};
        use std::cell::RefCell;

        for (name, rect, fresh, visible, capture) in [
            (
                "contained",
                Rect::new(10.0, 10.0, 20.0, 20.0),
                true,
                true,
                false,
            ),
            (
                "below edge",
                Rect::new(10.0, 90.0, 20.0, 20.0),
                true,
                true,
                true,
            ),
            (
                "above edge",
                Rect::new(10.0, -10.0, 20.0, 20.0),
                true,
                true,
                true,
            ),
            (
                "right edge",
                Rect::new(90.0, 10.0, 20.0, 20.0),
                true,
                true,
                true,
            ),
            (
                "left edge",
                Rect::new(-10.0, 10.0, 20.0, 20.0),
                true,
                true,
                true,
            ),
            (
                "below viewport",
                Rect::new(10.0, 150.0, 20.0, 20.0),
                true,
                true,
                true,
            ),
            (
                "right of viewport",
                Rect::new(150.0, 10.0, 20.0, 20.0),
                true,
                true,
                true,
            ),
            (
                "quiet",
                Rect::new(10.0, 10.0, 20.0, 20.0),
                false,
                true,
                true,
            ),
            (
                "not presented",
                Rect::new(10.0, 90.0, 20.0, 20.0),
                true,
                false,
                false,
            ),
        ] {
            let dir = std::env::temp_dir().join(format!("tab-video-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let engine = FakeEngine::from_dir(&dir).unwrap();
            let state = engine.state.clone();
            let mut source = PageBuilder::new("https://example.test", "Video", 200.0, 200.0);
            source.element(
                source.body(),
                "VIDEO",
                &[("src", "movie.webm")],
                &[],
                Some(rect),
            );
            let mut page = crate::model::build(&source.snapshot(), &mut Revisions::new());
            assert_eq!(page.media.len(), 1, "{name}");
            let node = page.media[0].node;
            page.media[0].playback = Some(Playback {
                ready: 4,
                ..Playback::default()
            });
            let frame =
                ScreencastFrame::new(Pixels::new(100, 100, vec![7; 100 * 100 * 3]).unwrap(), {
                    let mut value = FrameMeta::default();
                    value.page_scale = 1.0;
                    value.device_width = 100.0;
                    value.device_height = 100.0;
                    value
                });
            {
                let mut state = state.lock().unwrap();
                state.screencast = true;
                if fresh {
                    state.frames.push(frame.clone());
                }
            }
            let delivered = RefCell::new(Vec::new());
            let update = |update| {
                if let Update::Frame(frame) = update {
                    delivered.borrow_mut().push(frame);
                }
            };
            let (decode, _jobs) = mpsc::channel();
            let (_done, decoded) = mpsc::channel();
            let (decode_inline, _inline_jobs) = mpsc::channel();
            let (_inline_done, decoded_inline) = mpsc::channel();
            let mut worker = Worker {
                engine: Box::new(engine),
                update: &update,
                source_update: None,
                source: None,
                revisions: Revisions::new(),
                page: Some(Arc::new(page)),
                state: PageState::default(),
                dirty: None,
                last_read: None,
                refused: false,
                stills: HashMap::new(),
                pictures: HashMap::new(),
                decode,
                decoded,
                recovery: HashMap::new(),
                svg_accepted: HashMap::new(),
                outstanding: HashSet::new(),
                next_attempt: 0,
                inline: HashMap::new(),
                inline_asked: HashSet::new(),
                inline_loader: None,
                decode_inline,
                decoded_inline,
                metrics: Some(Metrics {
                    scroll_y: 0.0,
                    viewport_height: 100.0,
                    content_height: 200.0,
                }),
                frames: Frames::default(),
                on_screen: if visible {
                    HashSet::from([node])
                } else {
                    HashSet::new()
                },
                intervals: HashMap::new(),
                last_frame: Some(Instant::now() - QUIET),
                starved: false,
                scale: 1.0,
                scale_given: 1.0,
                area_given: None,
                view_width: None,
                view_at: None,
                shown_time: HashMap::new(),
                live: HashMap::new(),
                appended: HashSet::new(),
                settle: None,
                stills_pending: false,
                originals_pending: false,
                woken: HashSet::new(),
                peek: Peeks::default(),
                shot_outside: None,
                readings: 0,
                scroll_seen: None,
                scrolled_at: None,
                turn: StillsTurn::default(),
                pixel_scale: 1.0,
                screen_last: None,
                theatre: None,
                pixels: false,
                pixels_cast: false,
                screen_at: None,
                canvases: HashMap::new(),
                asked: None,
                tab_pages: Vec::new(),
                cast: CastWatch::default(),
                aside: Aside::default(),
            };
            worker.frames.on = true;
            worker.video();
            assert_eq!(
                state.lock().unwrap().captures,
                if capture { vec![rect] } else { vec![] },
                "{name}"
            );
            assert_eq!(delivered.borrow().len(), usize::from(visible), "{name}");
            if visible {
                let frames = delivered.borrow();
                let pixels = &frames[0].pixels;
                assert_eq!((pixels.width(), pixels.height()), (20, 20), "{name}");
                let expected = if capture { [30, 90, 220] } else { [7; 3] };
                assert!(
                    pixels
                        .rgb()
                        .as_chunks::<3>()
                        .0
                        .iter()
                        // (The fake's capture has one pixel a shade off.)
                        .all(|p| [p[0], p[1], p[2] | 1]
                            == [expected[0], expected[1], expected[2] | 1]),
                    "{name}"
                );
            }
            // A fresh cast before the next slot cannot duplicate either path.
            worker.intervals.insert(node, Duration::from_secs(60));
            state.lock().unwrap().frames.push(frame);
            worker.video();
            assert_eq!(
                state.lock().unwrap().captures.len(),
                usize::from(capture),
                "{name}"
            );
            assert_eq!(delivered.borrow().len(), usize::from(visible), "{name}");
        }
    }

    #[test]
    fn the_screencast_is_of_the_playing_region_while_chrome_shows_all_of_it() {
        use crate::{engine::Playback, testing::PageBuilder};
        let dir = std::env::temp_dir().join(format!("tab-area-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let engine = FakeEngine::from_dir(&dir).unwrap();
        let state = engine.state.clone();
        {
            let mut state = state.lock().unwrap();
            state.scroll_y = 0.0;
            state.viewport_height = 600.0;
        }
        let rect = Rect::new(20.0, 100.0, 400.0, 225.0);
        let mut source = PageBuilder::new("https://example.test", "Video", 960.0, 2000.0);
        source.element(
            source.body(),
            "VIDEO",
            &[("src", "m.webm")],
            &[],
            Some(rect),
        );
        let mut page = crate::model::build(&source.snapshot(), &mut Revisions::new());
        let node = page.media[0].node;
        page.media[0].playback = Some(Playback {
            ready: 4,
            ..Playback::default()
        });
        let update = |_| {};
        let (mut worker, _jobs, _done) = recovery_worker(engine, &update);
        worker.page = Some(Arc::new(page));
        worker.on_screen.insert(node);
        worker.view_width = Some(960.0);
        // It plays wholly in Chrome's viewport: only its box is cast.
        worker.video();
        assert!(state.lock().unwrap().screencast);
        assert_eq!(state.lock().unwrap().screencast_area, Some(rect));
        // Again with nothing changed: the area is not asked for again.
        worker.video();
        assert_eq!(state.lock().unwrap().screencast_areas.len(), 1);
        // The page scrolled itself half past it: the whole viewport again,
        // once Chrome's view is looked at.
        state.lock().unwrap().scroll_y = 200.0;
        worker.view_at = Some(Instant::now() - PLAYBACK);
        worker.video();
        assert_eq!(state.lock().unwrap().screencast_area, None);
        // The pixel view shows the whole viewport.
        state.lock().unwrap().scroll_y = 0.0;
        worker.view_at = Some(Instant::now() - PLAYBACK);
        worker.video();
        assert_eq!(state.lock().unwrap().screencast_area, Some(rect));
        worker.set_pixels(true);
        assert_eq!(state.lock().unwrap().screencast_area, None);
        worker.set_pixels(false);
        // It stops: the screencast stops, of the viewport.
        worker.video();
        assert_eq!(state.lock().unwrap().screencast_area, Some(rect));
        worker.on_screen.clear();
        worker.video();
        assert!(!state.lock().unwrap().screencast);
        assert_eq!(state.lock().unwrap().screencast_area, None);
    }

    #[test]
    fn model_media_capture_waits_for_navigation_and_refused_snapshot_retry() {
        use crate::{
            engine::{Frame, HistoryStep, PageSnapshot},
            testing::PageBuilder,
        };
        use std::{io, sync::Arc};
        for refused in [false, true] {
            let current = Arc::new(AtomicBool::new(false));
            let published = Arc::new(std::sync::atomic::AtomicU64::new(0));
            let mut pages = Vec::new();
            let mut nodes = Vec::new();
            for host in ["a", "b"] {
                let mut p =
                    PageBuilder::new(&format!("https://{host}.test"), "Capture", 800.0, 640.0);
                let canvas = p.element(
                    p.body(),
                    "CANVAS",
                    &[],
                    &[],
                    Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
                );
                nodes.push(canvas as i64 + 1);
                pages.push(p.snapshot());
            }
            struct Source {
                current: Arc<AtomicBool>,
                published: Arc<std::sync::atomic::AtomicU64>,
                pages: Vec<PageSnapshot>,
                event: bool,
                refuse: bool,
                bytes: Vec<u8>,
            }
            impl crate::engine::sealed::Sealed for Source {}
            impl Engine for Source {
                fn resize(&mut self, _: u16, _: u16) -> io::Result<()> {
                    Ok(())
                }
                fn open(&mut self, _: TabId, _: &str) -> io::Result<()> {
                    Ok(())
                }
                fn history(&mut self, _: TabId, _: HistoryStep) -> io::Result<()> {
                    Ok(())
                }
                fn state(&self, _: TabId) -> PageState {
                    PageState::default()
                }
                fn snapshot(&mut self, _: TabId) -> io::Result<PageSnapshot> {
                    let b = self.current.load(Ordering::SeqCst);
                    if b && std::mem::take(&mut self.refuse) {
                        return Err(io::Error::other("renderer swapping"));
                    }
                    Ok(self.pages[usize::from(b)].clone())
                }
                fn capture(&mut self, _: TabId, _: Rect, format: Format) -> io::Result<Frame> {
                    if self.current.load(Ordering::SeqCst) {
                        assert_eq!(
                            self.published.load(Ordering::SeqCst),
                            2,
                            "B pixels captured under old model A"
                        );
                    }
                    Ok(Frame {
                        format,
                        bytes: self.bytes.clone(),
                    })
                }
                fn act(&mut self, _: TabId, _: &PageAction) -> io::Result<()> {
                    Ok(())
                }
                fn events(&mut self) -> Vec<EngineEvent> {
                    if self.current.load(Ordering::SeqCst) && !self.event {
                        self.event = true;
                        vec![EngineEvent::Navigated("https://b.test".into())]
                    } else {
                        Vec::new()
                    }
                }
            }
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::DynamicImage::new_rgb8(1, 1)
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            let source = Source {
                current: current.clone(),
                published: published.clone(),
                pages,
                event: false,
                refuse: refused,
                bytes: bytes.into_inner(),
            };
            let (send, receive) = mpsc::channel();
            send.send((
                1,
                Command::Regions {
                    on_screen: nodes,
                    intervals: Vec::new(),
                    scale: 1.0,
                },
            ))
            .unwrap();
            let stop = AtomicBool::new(false);
            run(Box::new(source), receive, &stop, &|update| match update {
                Update::Page(page) => {
                    if page.url == "https://a.test" {
                        published.store(1, Ordering::SeqCst);
                        current.store(true, Ordering::SeqCst);
                    } else if page.url == "https://b.test" {
                        published.store(2, Ordering::SeqCst);
                    }
                }
                Update::Frame(_) => {
                    assert_eq!(published.load(Ordering::SeqCst), 2);
                    stop.store(true, Ordering::SeqCst);
                }
                _ => {}
            });
            assert_eq!(published.load(Ordering::SeqCst), 2);
        }
    }

    /// A producer with a sole fresh B frame, including one refused model read.
    /// No Update callbacks are fabricated: the actual run loop emits all of them.
    #[test]
    fn fresh_screen_waits_for_initial_or_navigation_model() {
        use crate::engine::{Frame, HistoryStep, PageSnapshot};
        use crate::testing::feed_snapshot;
        use rich_embed::{RgbFrame as Pixels, ScreencastFrame};
        use std::io;
        struct Source {
            old: bool,
            refused: bool,
            on: bool,
            frame: Option<ScreencastFrame>,
            navigation: bool,
            during_read: bool,
        }
        impl crate::engine::sealed::Sealed for Source {}
        impl Engine for Source {
            fn resize(&mut self, _: u16, _: u16) -> io::Result<()> {
                Ok(())
            }
            fn open(&mut self, _: TabId, _: &str) -> io::Result<()> {
                Ok(())
            }
            fn history(&mut self, _: TabId, _: HistoryStep) -> io::Result<()> {
                Ok(())
            }
            fn state(&self, _: TabId) -> PageState {
                PageState::default()
            }
            fn snapshot(&mut self, _: TabId) -> io::Result<PageSnapshot> {
                if std::mem::take(&mut self.during_read) {
                    self.navigation = true;
                    return Ok(feed_snapshot("https://a.test", 1));
                }
                if self.old && !self.on {
                    return Ok(feed_snapshot("https://a.test", 1));
                }
                if self.refused {
                    self.refused = false;
                    return Err(io::Error::other("renderer swapping"));
                }
                Ok(feed_snapshot("https://b.test", 1))
            }
            fn capture(&mut self, _: TabId, _: Rect, _: Format) -> io::Result<Frame> {
                Err(io::Error::other("no regions"))
            }
            fn act(&mut self, _: TabId, _: &PageAction) -> io::Result<()> {
                Ok(())
            }
            fn set_screencast(&mut self, _: TabId, on: bool) -> io::Result<()> {
                self.on = on;
                self.navigation = on && self.old;
                Ok(())
            }
            fn screencast_frame(&mut self, _: TabId) -> Option<ScreencastFrame> {
                self.on.then(|| self.frame.take()).flatten()
            }
            fn events(&mut self) -> Vec<EngineEvent> {
                if std::mem::take(&mut self.navigation) {
                    vec![EngineEvent::Navigated("https://b.test".into())]
                } else {
                    vec![]
                }
            }
        }
        for (old, during_read) in [(false, false), (true, false), (false, true)] {
            for refused in [false, true] {
                let engine = Source {
                    old,
                    refused,
                    on: false,
                    navigation: false,
                    during_read,
                    frame: Some(ScreencastFrame::new(
                        Pixels::new(1, 1, vec![0, 0, 255]).unwrap(),
                        Default::default(),
                    )),
                };
                let (send, receive) = mpsc::channel();
                // Existing A is genuinely read before the navigation command.
                send.send((1, Command::Pixels(!old))).unwrap();
                let stop = AtomicBool::new(false);
                let updates = Mutex::new(Vec::new());
                run(Box::new(engine), receive, &stop, &|update| match update {
                    Update::Page(page) => {
                        updates.lock().unwrap().push(page.url.clone());
                        if page.url == "https://a.test" {
                            send.send((2, Command::Pixels(true))).unwrap();
                        }
                    }
                    Update::Screen(frame) => {
                        assert_eq!(frame.pixels.rgb(), [0, 0, 255]);
                        updates.lock().unwrap().push("screen B".into());
                        stop.store(true, Ordering::SeqCst);
                    }
                    _ => {}
                });
                let updates = updates.into_inner().unwrap();
                let expected = if old || during_read {
                    vec!["https://a.test", "https://b.test", "screen B"]
                } else {
                    vec!["https://b.test", "screen B"]
                };
                assert_eq!(
                    updates, expected,
                    "old={old}, refused={refused}, during_read={during_read}"
                );
            }
        }
    }

    #[test]
    fn old_decoder_completion_cannot_replace_new_document_image() {
        use crate::testing::PageBuilder;
        let dir = std::env::temp_dir().join(format!("tab-decoder-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let engine = FakeEngine::from_dir(&dir).unwrap();
        let state = engine.state.clone();
        for name in ["a", "b"] {
            let mut page = PageBuilder::new(
                &format!("https://example.test/{name}"),
                "test",
                400.0,
                400.0,
            );
            page.image(
                page.body(),
                "https://example.test/image.png",
                "image",
                Rect::new(0.0, 0.0, 100.0, 100.0),
            );
            state
                .lock()
                .unwrap()
                .pages
                .insert(name.into(), page.snapshot());
        }
        state.lock().unwrap().current = Some("a".into());
        let engine: Box<dyn Engine> = Box::new(engine);
        let update = |_: Update| {};
        let (decode, jobs) = mpsc::channel();
        let (done, decoded) = mpsc::channel();
        let (decode_inline, _inline_jobs) = mpsc::channel();
        let (_inline_done, decoded_inline) = mpsc::channel();
        let mut worker = Worker {
            engine,
            update: &update,
            source_update: None,
            source: None,
            revisions: Revisions::new(),
            page: None,
            state: PageState::default(),
            dirty: None,
            last_read: None,
            refused: false,
            stills: HashMap::new(),
            pictures: HashMap::new(),
            decode,
            decoded,
            recovery: HashMap::new(),
            svg_accepted: HashMap::new(),
            outstanding: HashSet::new(),
            next_attempt: 0,
            inline: HashMap::new(),
            inline_asked: HashSet::new(),
            inline_loader: None,
            decode_inline,
            decoded_inline,
            metrics: None,
            frames: Frames::default(),
            on_screen: HashSet::new(),
            intervals: HashMap::new(),
            last_frame: None,
            starved: false,
            scale: 1.0,
            scale_given: 1.0,
            area_given: None,
            view_width: None,
            view_at: None,
            shown_time: HashMap::new(),
            live: HashMap::new(),
            appended: HashSet::new(),
            settle: None,
            stills_pending: false,
            originals_pending: false,
            woken: HashSet::new(),
            peek: Peeks::default(),
            shot_outside: None,
            readings: 0,
            scroll_seen: None,
            scrolled_at: None,
            turn: StillsTurn::default(),
            pixel_scale: 1.0,
            screen_last: None,
            theatre: None,
            pixels: false,
            pixels_cast: false,
            screen_at: None,
            canvases: HashMap::new(),
            asked: None,
            tab_pages: Vec::new(),
            cast: CastWatch::default(),
            aside: Aside::default(),
        };
        worker.read().unwrap();
        worker.capture_stills();
        let (old_key, _) = jobs.try_recv().unwrap();
        state.lock().unwrap().current = Some("b".into());
        let page = worker.read().unwrap();
        assert!(page.media[0].picture.is_none());
        assert!(page.media[0].still.is_none());
        worker.capture_stills();
        let (new_key, _) = jobs.try_recv().unwrap();
        let old = Picture::from_rgba(1, 1, vec![255, 0, 0, 255]).unwrap();
        done.send((old_key, Some(old))).unwrap();
        worker.take_decoded();
        assert!(worker.page.as_ref().unwrap().media[0].picture.is_none());
        let new = Picture::from_rgba(2, 1, vec![0, 255, 0, 255, 0, 0, 255, 255]).unwrap();
        done.send((new_key, Some(new.clone()))).unwrap();
        worker.take_decoded();
        assert_eq!(
            worker.page.as_ref().unwrap().media[0].picture.as_ref(),
            Some(&new)
        );
    }

    #[test]
    fn same_document_svg_revisions_keep_only_previously_accepted_fallback() {
        use crate::testing::PageBuilder;
        for newest_first in [false, true] {
            let dir = std::env::temp_dir().join(format!("tab-revisions-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            let engine = FakeEngine::from_dir(&dir).unwrap();
            let state = engine.state.clone();
            for (name, color) in [("one", "red"), ("two", "green"), ("three", "blue")] {
                let mut page = PageBuilder::new("https://example.test/page", "test", 400.0, 400.0);
                page.element(
                    page.body(),
                    "SVG",
                    &[("fill", color)],
                    &[],
                    Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
                );
                state
                    .lock()
                    .unwrap()
                    .pages
                    .insert(name.into(), page.snapshot());
            }
            state.lock().unwrap().current = Some("one".into());
            let engine: Box<dyn Engine> = Box::new(engine);
            let update = |_: Update| {};
            let (decode, jobs) = mpsc::channel();
            let (done, decoded) = mpsc::channel();
            let (decode_inline, _inline_jobs) = mpsc::channel();
            let (_inline_done, decoded_inline) = mpsc::channel();
            let mut worker = Worker {
                engine,
                update: &update,
                source_update: None,
                source: None,
                revisions: Revisions::new(),
                page: None,
                state: PageState::default(),
                dirty: None,
                last_read: None,
                refused: false,
                stills: HashMap::new(),
                pictures: HashMap::new(),
                decode,
                decoded,
                recovery: HashMap::new(),
                svg_accepted: HashMap::new(),
                outstanding: HashSet::new(),
                next_attempt: 0,
                inline: HashMap::new(),
                inline_asked: HashSet::new(),
                inline_loader: None,
                decode_inline,
                decoded_inline,
                metrics: None,
                frames: Frames::default(),
                on_screen: HashSet::new(),
                intervals: HashMap::new(),
                last_frame: None,
                starved: false,
                scale: 1.0,
                scale_given: 1.0,
                area_given: None,
                view_width: None,
                view_at: None,
                shown_time: HashMap::new(),
                live: HashMap::new(),
                appended: HashSet::new(),
                settle: None,
                stills_pending: false,
                originals_pending: false,
                woken: HashSet::new(),
                peek: Peeks::default(),
                shot_outside: None,
                readings: 0,
                scroll_seen: None,
                scrolled_at: None,
                turn: StillsTurn::default(),
                pixel_scale: 1.0,
                screen_last: None,
                theatre: None,
                pixels: false,
                pixels_cast: false,
                screen_at: None,
                canvases: HashMap::new(),
                asked: None,
                tab_pages: Vec::new(),
                cast: CastWatch::default(),
                aside: Aside::default(),
            };
            worker.read().unwrap();
            worker.capture_stills();
            let (key_one, _) = jobs.try_recv().unwrap();
            state.lock().unwrap().current = Some("two".into());
            let page_two = worker.read().unwrap();
            assert!(page_two.media[0].picture.is_none());
            worker.capture_stills();
            let (key_two, _) = jobs.try_recv().unwrap();
            assert_ne!(key_one, key_two);
            let one = Picture::from_rgba(1, 1, vec![255, 0, 0, 255]).unwrap();
            let two = Picture::from_rgba(1, 1, vec![0, 255, 0, 255]).unwrap();
            if newest_first {
                done.send((key_two, Some(two.clone()))).unwrap();
                worker.take_decoded();
                done.send((key_one, Some(one))).unwrap();
                worker.take_decoded();
            } else {
                done.send((key_one, Some(one.clone()))).unwrap();
                worker.take_decoded();
                assert_eq!(
                    worker.page.as_ref().unwrap().media[0].picture.as_ref(),
                    None,
                    "an older revision cannot publish into the current key"
                );
                done.send((key_two, Some(two.clone()))).unwrap();
                worker.take_decoded();
            }
            assert_eq!(
                worker.page.as_ref().unwrap().media[0].picture.as_ref(),
                Some(&two)
            );
            state.lock().unwrap().current = Some("three".into());
            let page_three = worker.read().unwrap();
            assert_eq!(
                page_three.media[0].picture.as_ref(),
                Some(&two),
                "accepted SVG pixels remain visible during a content revision"
            );
        }
    }

    #[test]
    fn inline_decodes_are_scoped_to_the_document() {
        use crate::testing::PageBuilder;
        let dir = std::env::temp_dir().join(format!("tab-inline-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let engine = FakeEngine::from_dir(&dir).unwrap();
        let state = engine.state.clone();
        let src = "https://example.test/emote.png";
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([1, 2, 3, 255]),
        ))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
        state
            .lock()
            .unwrap()
            .resources
            .insert(src.into(), png.into_inner());
        for name in ["a", "b"] {
            let mut page = PageBuilder::new(
                &format!("https://example.test/{name}"),
                "test",
                400.0,
                400.0,
            );
            let log = page.element(
                page.body(),
                "DIV",
                &[("role", "log")],
                &[],
                Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
            );
            let entry = page.element(log, "DIV", &[], &[], Some(Rect::new(0.0, 0.0, 100.0, 20.0)));
            page.image(entry, src, "emote", Rect::new(0.0, 0.0, 16.0, 16.0));
            state
                .lock()
                .unwrap()
                .pages
                .insert(name.into(), page.snapshot());
        }
        state.lock().unwrap().current = Some("a".into());
        let engine: Box<dyn Engine> = Box::new(engine);
        let update = |_: Update| {};
        let (decode, _jobs) = mpsc::channel();
        let (_done, decoded) = mpsc::channel();
        let (decode_inline, inline_jobs) = mpsc::channel();
        let (inline_done, decoded_inline) = mpsc::channel();
        let mut worker = Worker {
            engine,
            update: &update,
            source_update: None,
            source: None,
            revisions: Revisions::new(),
            page: None,
            state: PageState::default(),
            dirty: None,
            last_read: None,
            refused: false,
            stills: HashMap::new(),
            pictures: HashMap::new(),
            decode,
            decoded,
            recovery: HashMap::new(),
            svg_accepted: HashMap::new(),
            outstanding: HashSet::new(),
            next_attempt: 0,
            inline: HashMap::new(),
            inline_asked: HashSet::new(),
            inline_loader: None,
            decode_inline,
            decoded_inline,
            metrics: None,
            frames: Frames::default(),
            on_screen: HashSet::new(),
            intervals: HashMap::new(),
            last_frame: None,
            starved: false,
            scale: 1.0,
            scale_given: 1.0,
            area_given: None,
            view_width: None,
            view_at: None,
            shown_time: HashMap::new(),
            live: HashMap::new(),
            appended: HashSet::new(),
            settle: None,
            stills_pending: false,
            originals_pending: false,
            woken: HashSet::new(),
            peek: Peeks::default(),
            shot_outside: None,
            readings: 0,
            scroll_seen: None,
            scrolled_at: None,
            turn: StillsTurn::default(),
            pixel_scale: 1.0,
            screen_last: None,
            theatre: None,
            pixels: false,
            pixels_cast: false,
            screen_at: None,
            canvases: HashMap::new(),
            asked: None,
            tab_pages: Vec::new(),
            cast: CastWatch::default(),
            aside: Aside::default(),
        };
        worker.read().unwrap();
        let (old_key, _) = inline_jobs.try_recv().expect("first inline job");
        state.lock().unwrap().current = Some("b".into());
        worker.read().unwrap();
        let (new_key, _) = inline_jobs
            .try_recv()
            .expect("new document requests same URL");
        let old = Picture::from_rgba(1, 1, vec![255, 0, 0, 255]).unwrap();
        inline_done.send((old_key, old)).unwrap();
        worker.take_decoded();
        assert!(
            !worker
                .page
                .as_ref()
                .unwrap()
                .inline_pictures
                .contains_key(src)
        );
        let new = Picture::from_rgba(1, 1, vec![0, 255, 0, 255]).unwrap();
        inline_done.send((new_key, new.clone())).unwrap();
        worker.take_decoded();
        assert_eq!(
            worker.page.as_ref().unwrap().inline_pictures.get(src),
            Some(&new)
        );
        state.lock().unwrap().current = Some("a".into());
        worker.read().unwrap();
        assert!(
            !worker
                .page
                .as_ref()
                .unwrap()
                .inline_pictures
                .contains_key(src)
        );
        assert!(inline_jobs.try_recv().is_ok());
        // Exercise the actual concurrent loader too. It can complete the
        // old document only after B is already authoritative. Green B
        // cannot arrive until take_decoded has consumed the stale result.
        let (started, entered) = mpsc::sync_channel(1);
        let (release, gate) = mpsc::sync_channel(1);
        let png = |rgba| {
            let mut bytes = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(2, 2, image::Rgba(rgba)))
                .write_to(&mut bytes, image::ImageFormat::Png)
                .unwrap();
            bytes.into_inner()
        };
        let red = png([255, 0, 0, 255]);
        let green = png([0, 255, 0, 255]);
        let mut first = true;
        worker.inline_loader = Some(crate::inline_resources::InlineResources::spawn(Some(
            Box::new(move |_| {
                if first {
                    first = false;
                    started.send(()).unwrap();
                    gate.recv().unwrap();
                    Ok(red.clone())
                } else {
                    Ok(green.clone())
                }
            }),
        )));
        worker.inline_asked.clear();
        worker.inline.clear();
        worker.read().unwrap();
        entered.recv_timeout(Duration::from_secs(2)).unwrap();
        state.lock().unwrap().current = Some("b".into());
        let document = worker.read().unwrap().document;
        release.send(()).unwrap();
        let end = Instant::now() + Duration::from_secs(2);
        loop {
            worker.take_decoded();
            let page = worker.page.as_ref().unwrap();
            assert_eq!(page.document, document);
            if let Some(p) = page.inline_pictures.get(src) {
                assert_eq!(
                    p.image().as_dynamic_image().to_rgba8().get_pixel(0, 0).0,
                    [0, 255, 0, 255]
                );
                break;
            }
            assert!(
                Instant::now() < end,
                "new document inline completion missing"
            );
            std::thread::yield_now();
        }
        // A long sequence of unique emotes must not turn the asked/source
        // maps into a history of every URL the document has ever used.
        worker.inline_loader = Some(crate::inline_resources::InlineResources::spawn(None));
        let mut page = (**worker.page.as_ref().unwrap()).clone();
        for n in 0..1024 {
            let next = format!("https://example.test/emote-{n}.png");
            for run in page.blocks.iter_mut().flat_map(|b| &mut b.runs).chain(
                page.logs
                    .iter_mut()
                    .flat_map(|l| l.entries.iter_mut().flat_map(|e| &mut e.runs)),
            ) {
                if let Some(picture) = &mut run.picture {
                    picture.src = next.clone();
                }
            }
            worker.dress_inline(&mut page);
            assert!(worker.inline.len() <= 1);
            assert!(worker.inline_asked.len() <= 1);
            assert!(worker.inline.keys().all(|src| src == &next));
            worker.inline.insert(
                next,
                Picture::from_rgba(1, 1, vec![0, 255, 0, 255]).unwrap(),
            );
        }
    }

    #[test]
    fn failed_inline_attempts_refill_unadmitted_sources_without_a_page_refresh() {
        assert_failed_inline_attempts_refill(false);
    }

    #[test]
    fn failed_legacy_inline_attempts_refill_unadmitted_sources_without_a_page_refresh() {
        assert_failed_inline_attempts_refill(true);
    }

    fn assert_failed_inline_attempts_refill(legacy: bool) {
        use crate::testing::PageBuilder;
        let dir = std::env::temp_dir().join(format!("tab-inline-refill-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let engine = FakeEngine::from_dir(&dir).unwrap();
        let mut builder = PageBuilder::new("https://example.test/static", "test", 400.0, 400.0);
        let log = builder.element(
            builder.body(),
            "DIV",
            &[("role", "log")],
            &[],
            Some(Rect::new(0.0, 0.0, 100.0, 100.0)),
        );
        for n in 0..200 {
            let entry =
                builder.element(log, "DIV", &[], &[], Some(Rect::new(0.0, 0.0, 100.0, 20.0)));
            builder.image(
                entry,
                &format!("https://example.test/{n}"),
                "emote",
                Rect::new(0.0, 0.0, 16.0, 16.0),
            );
        }
        {
            let mut state = engine.state.lock().unwrap();
            state.pages.insert("static".into(), builder.snapshot());
            state.current = Some("static".into());
        }
        let mut png = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::from_pixel(
            2,
            2,
            image::Rgba([1, 2, 3, 255]),
        ))
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
        let png = png.into_inner();
        // IHDR and the IDAT header expose dimensions without pixel data.
        let truncated = png[..41].to_vec();
        assert!(
            image::ImageReader::new(std::io::Cursor::new(&truncated))
                .with_guessed_format()
                .unwrap()
                .into_dimensions()
                .is_ok()
        );
        assert!(Picture::decode_animated(&truncated).is_err());
        let attempts = Arc::new(Mutex::new(HashMap::<String, usize>::new()));
        let observed = attempts.clone();
        let (started, entered) = mpsc::sync_channel(1);
        let (release, gate) = mpsc::sync_channel(1);
        let mut first = true;
        let mut read: Option<crate::engine::ResourceReader> = Some(Box::new(move |src| {
            *observed.lock().unwrap().entry(src.into()).or_default() += 1;
            if first && !legacy {
                first = false;
                started.send(()).unwrap();
                gate.recv().unwrap();
            }
            let n: usize = src.rsplit('/').next().unwrap().parse().unwrap();
            match n {
                199 => Ok(png.clone()),
                n if n % 3 == 0 => Err(std::io::Error::other("missing fixture")),
                n if n % 3 == 1 => Ok(b"invalid image format".to_vec()),
                _ => Ok(truncated.clone()),
            }
        }));
        let loader = crate::inline_resources::InlineResources::spawn(if legacy {
            None
        } else {
            read.take()
        });
        let engine: Box<dyn Engine> = Box::new(engine);
        let published = Mutex::new(Vec::new());
        let update = |update| {
            if let Update::Page(page) = update {
                published.lock().unwrap().push(page);
            }
        };
        let (decode, _jobs) = mpsc::channel();
        let (_done, decoded) = mpsc::channel();
        let (decode_inline, _inline_jobs) = mpsc::channel();
        let (_inline_done, decoded_inline) = mpsc::channel();
        let mut worker = Worker {
            engine,
            update: &update,
            source_update: None,
            source: None,
            revisions: Revisions::new(),
            page: None,
            state: PageState::default(),
            dirty: None,
            last_read: None,
            refused: false,
            stills: HashMap::new(),
            pictures: HashMap::new(),
            decode,
            decoded,
            recovery: HashMap::new(),
            svg_accepted: HashMap::new(),
            outstanding: HashSet::new(),
            next_attempt: 0,
            inline: HashMap::new(),
            inline_asked: HashSet::new(),
            inline_loader: Some(loader),
            decode_inline,
            decoded_inline,
            metrics: None,
            frames: Frames::default(),
            on_screen: HashSet::new(),
            intervals: HashMap::new(),
            last_frame: None,
            starved: false,
            scale: 1.0,
            scale_given: 1.0,
            area_given: None,
            view_width: None,
            view_at: None,
            shown_time: HashMap::new(),
            live: HashMap::new(),
            appended: HashSet::new(),
            settle: None,
            stills_pending: false,
            originals_pending: false,
            woken: HashSet::new(),
            peek: Peeks::default(),
            shot_outside: None,
            readings: 0,
            scroll_seen: None,
            scrolled_at: None,
            turn: StillsTurn::default(),
            pixel_scale: 1.0,
            screen_last: None,
            theatre: None,
            pixels: false,
            pixels_cast: false,
            screen_at: None,
            canvases: HashMap::new(),
            asked: None,
            tab_pages: Vec::new(),
            cast: CastWatch::default(),
            aside: Aside::default(),
        };
        worker.read().unwrap();
        if !legacy {
            entered.recv_timeout(Duration::from_secs(2)).unwrap();
        }
        let last = "https://example.test/199";
        assert!((128..=129).contains(&worker.inline_asked.len()));
        assert!(
            !worker.inline_asked.contains(last),
            "last source must initially be rejected"
        );
        assert_eq!(worker.page.as_ref().unwrap().logs[0].entries.len(), 200);
        let initial_publications = published.lock().unwrap().len();
        if !legacy {
            release.send(()).unwrap();
        }
        let end = Instant::now() + Duration::from_secs(3);
        loop {
            // Like run(), service one legacy request on the owner. No read(),
            // live log refresh, settling pass or other decode can refill here.
            if let Some(((document, src), reply)) = worker
                .inline_loader
                .as_ref()
                .unwrap()
                .take_resource_request()
            {
                assert_eq!(document, worker.page.as_ref().unwrap().document);
                assert!(worker.inline_asked.contains(&src));
                reply.send(read.as_mut().unwrap()(&src).ok()).unwrap();
            }
            worker.take_decoded();
            if let Some(picture) = worker.page.as_ref().unwrap().inline_pictures.get(last) {
                assert_eq!(
                    picture
                        .image()
                        .as_dynamic_image()
                        .to_rgba8()
                        .get_pixel(0, 0)
                        .0,
                    [1, 2, 3, 255]
                );
                break;
            }
            assert!(
                Instant::now() < end,
                "unadmitted valid source stranded (legacy={legacy}); attempts={}",
                attempts.lock().unwrap().len()
            );
            thread::yield_now();
        }
        assert_eq!(worker.inline_asked.len(), 200);
        let attempts = attempts.lock().unwrap();
        assert_eq!(attempts.len(), 200);
        assert!(
            attempts.values().all(|&n| n == 1),
            "failed sources are not retried"
        );
        let pages = published.lock().unwrap();
        assert_eq!(
            pages.len(),
            initial_publications + 1,
            "failure progress must not publish unchanged pages"
        );
        assert!(pages.last().unwrap().inline_pictures.contains_key(last));
        assert_eq!(pages.last().unwrap().logs[0].entries.len(), 200);
    }

    /// An engine whose page pings a change at every look and whose
    /// snapshot takes `cost`, counting the snapshots and their time.
    struct Busy {
        inner: FakeEngine,
        cost: Duration,
        spent: Arc<std::sync::Mutex<(u32, Duration)>>,
    }

    impl crate::engine::sealed::Sealed for Busy {}
    impl Engine for Busy {
        fn resize(&mut self, columns: u16, rows: u16) -> std::io::Result<()> {
            self.inner.resize(columns, rows)
        }
        fn open(&mut self, tab: TabId, url: &str) -> std::io::Result<()> {
            self.inner.open(tab, url)
        }
        fn history(&mut self, tab: TabId, step: HistoryStep) -> std::io::Result<()> {
            self.inner.history(tab, step)
        }
        fn state(&self, tab: TabId) -> PageState {
            self.inner.state(tab)
        }
        fn snapshot(&mut self, tab: TabId) -> std::io::Result<crate::engine::PageSnapshot> {
            thread::sleep(self.cost);
            let mut spent = self.spent.lock().unwrap();
            spent.0 += 1;
            spent.1 += self.cost;
            self.inner.snapshot(tab)
        }
        fn capture(
            &mut self,
            tab: TabId,
            region: Rect,
            format: Format,
        ) -> std::io::Result<crate::engine::Frame> {
            self.inner.capture(tab, region, format)
        }
        fn act(&mut self, tab: TabId, action: &PageAction) -> std::io::Result<()> {
            self.inner.act(tab, action)
        }
        fn events(&mut self) -> Vec<EngineEvent> {
            let mut events = self.inner.events();
            events.push(EngineEvent::Changed);
            events
        }
    }

    #[test]
    fn a_page_that_keeps_changing_is_read_at_most_a_quarter_of_the_time() {
        let snapshots = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
        let spent = Arc::new(std::sync::Mutex::new((0, Duration::ZERO)));
        let engine = Busy {
            inner: FakeEngine::from_dir(&snapshots).unwrap(),
            cost: Duration::from_millis(120),
            spent: spent.clone(),
        };
        let tab = Tab::spawn(Box::new(engine), |_| {});
        tab.send(Command::Open("https://fixture.example/second.html".into()));
        // Past the new document's settling, then a span of pings alone.
        thread::sleep(SETTLE_MAX + Duration::from_millis(200));
        let before = *spent.lock().unwrap();
        let span = Duration::from_secs(3);
        thread::sleep(span);
        let after = *spent.lock().unwrap();
        drop(tab);
        let reads = after.0 - before.0;
        let share = (after.1 - before.1).as_secs_f64() / span.as_secs_f64();
        // Read again and again (a ping is never dropped), but each reading
        // waits three times its cost: about a quarter of the time. Without
        // the wait it reads after each debounce, over half the time.
        assert!(reads >= 2, "{reads} readings");
        assert!(
            share < 0.4,
            "reading took {:.0}% of the time",
            share * 100.0
        );
    }

    #[test]
    fn pinged_readings_wait_for_their_cost_and_for_playing_video() {
        assert_eq!(ping_read_gap(Duration::from_millis(5), false), DEBOUNCE);
        assert_eq!(
            ping_read_gap(Duration::from_millis(300), false),
            Duration::from_millis(900)
        );
        assert_eq!(
            ping_read_gap(Duration::from_millis(50), true),
            READ_WHILE_PLAYING
        );
        assert_eq!(
            ping_read_gap(Duration::from_millis(500), true),
            Duration::from_millis(1500)
        );
        // A reading that cost seconds (the browser busy with a load)
        // holds the next no longer than the cap.
        assert_eq!(
            ping_read_gap(Duration::from_millis(1900), false),
            READ_GAP_MAX
        );
        assert_eq!(
            ping_read_gap(Duration::from_millis(1900), true),
            READ_GAP_MAX
        );
        let dir = std::env::temp_dir().join(format!("tab-ping-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let update = |_| {};
        let (mut worker, _jobs, _done) =
            recovery_worker(FakeEngine::from_dir(&dir).unwrap(), &update);
        let now = Instant::now();
        worker.dirty = Some(now - DEBOUNCE);
        assert!(worker.ping_due(now));
        // Just read at a cost of 200 ms: the ping waits 600 ms, a second
        // while the video's screencast runs.
        worker.last_read = Some((now, Duration::from_millis(200)));
        assert!(!worker.ping_due(now + Duration::from_millis(500)));
        assert!(worker.ping_due(now + Duration::from_millis(600)));
        worker.frames.on = true;
        assert!(!worker.ping_due(now + Duration::from_millis(900)));
        assert!(worker.ping_due(now + READ_WHILE_PLAYING));
    }

    #[test]
    fn video_frames_go_on_while_a_pinged_reading_waits() {
        let dir = std::env::temp_dir().join(format!("tab-ping-video-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let update = |_| {};
        let (mut worker, _jobs, _done) =
            recovery_worker(FakeEngine::from_dir(&dir).unwrap(), &update);
        assert!(!worker.video_may_run(false), "no model yet");
        worker.page = Some(Arc::new(Page::default()));
        assert!(worker.video_may_run(false));
        // The page pinged a change (a player's clock): frames go on.
        worker.dirty = Some(Instant::now());
        assert!(worker.video_may_run(false));
        // A reading asked for (navigation, an action) or refused: none.
        assert!(!worker.video_may_run(true));
        worker.refused = true;
        assert!(!worker.video_may_run(false));
        worker.refused = false;
        worker.pixels = true;
        assert!(!worker.video_may_run(false));
    }

    /// The watch fixture's snapshot in a fake engine, its video playing,
    /// read by a worker whose view shows the video.
    fn watch_worker<'a>(
        update: &'a dyn Fn(Update),
    ) -> (Worker<'a>, Arc<Mutex<crate::testing::FakeState>>, NodeId) {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
        let engine = FakeEngine::from_dir(&dir).unwrap();
        let state = engine.state.clone();
        let (mut worker, _jobs, _done) = recovery_worker(engine, update);
        worker.run_command(Command::Resize(120, 40)).unwrap();
        state
            .lock()
            .unwrap()
            .go("file:///noctiluca/fixtures/watch.html");
        let page =
            crate::model::build(&state.lock().unwrap().pages["watch"], &mut Revisions::new());
        let video = page
            .media
            .iter()
            .find(|m| m.kind == MediaKind::Video)
            .unwrap()
            .node;
        state.lock().unwrap().media.insert(
            video,
            crate::engine::Playback {
                ready: 4,
                ..crate::engine::Playback::default()
            },
        );
        worker.read().unwrap();
        worker.on_screen.insert(video);
        (worker, state, video)
    }

    /// A frame of the screencast's area as Chrome sends it, stamped `at`.
    fn area_frame(area: Rect, at: Option<f64>) -> rich_embed::ScreencastFrame {
        let (w, h) = (area.width.ceil() as u32, area.height.ceil() as u32);
        rich_embed::ScreencastFrame::new(
            rich_embed::RgbFrame::new(w, h, vec![7; (w * h * 3) as usize]).unwrap(),
            {
                let mut value = rich_embed::FrameMeta::default();
                value.scroll_x = area.x.floor();
                value.scroll_y = area.y.floor();
                value.page_scale = 1.0;
                value.device_width = f64::from(w);
                value.device_height = f64::from(h);
                value.timestamp = at;
                value
            },
        )
    }

    #[test]
    fn a_video_on_screen_that_starts_with_no_page_change_is_seen() {
        let update = |_| {};
        let (mut worker, state, video) = watch_worker(&update);
        let playing = |worker: &Worker<'_>| {
            let page = worker.page.as_ref().unwrap();
            let media = page.media.iter().find(|m| m.node == video).unwrap();
            media.playback.is_some_and(|p| !p.paused)
        };
        // The page was read with its video held.
        state.lock().unwrap().media.get_mut(&video).unwrap().paused = true;
        worker.read().unwrap();
        assert!(!playing(&worker));
        // The player starts it: no ping, no reading.
        state.lock().unwrap().media.get_mut(&video).unwrap().paused = false;
        // Every other look is skipped while nothing plays.
        worker.follow_playback();
        assert!(!playing(&worker));
        worker.follow_playback();
        // The reader's thread answers in a moment.
        let until = Instant::now() + Duration::from_secs(5);
        while !playing(&worker) && Instant::now() < until {
            worker.take_aside();
            thread::sleep(Duration::from_millis(5));
        }
        assert!(playing(&worker));
        // One the view does not show is not looked at.
        state.lock().unwrap().media.get_mut(&video).unwrap().paused = true;
        worker.read().unwrap();
        worker.on_screen.clear();
        state.lock().unwrap().media.get_mut(&video).unwrap().paused = false;
        worker.follow_playback();
        worker.follow_playback();
        thread::sleep(Duration::from_millis(100));
        worker.take_aside();
        assert!(!playing(&worker));
    }

    #[test]
    fn one_row_of_scrolling_keeps_a_playing_video_in_chromes_viewport() {
        let update = |_| {};
        let (mut worker, state, video) = watch_worker(&update);
        let rect = worker
            .page
            .as_ref()
            .unwrap()
            .media
            .iter()
            .find(|m| m.node == video)
            .unwrap()
            .rect;
        // It plays wholly in Chrome's viewport: only its box is cast.
        worker.video();
        let area = state.lock().unwrap().screencast_area;
        assert_eq!(area, Some(rect));
        // One row of `j`: Noctiluca follows with a wheel of a few rows'
        // CSS pixels, past the video's top.
        let wheel = 5.0 * f64::from(crate::cdp::CELL.1);
        assert!(wheel > rect.y);
        worker.run_command(Command::Wheel(wheel)).unwrap();
        let scroll_y = state.lock().unwrap().scroll_y;
        assert!(
            scroll_y <= rect.y && scroll_y > 0.0,
            "{scroll_y} for {rect:?}"
        );
        // The area stays, and its frames are cut: no screenshot.
        worker.view_at = Some(Instant::now() - PLAYBACK);
        worker.frames = Frames::default();
        state.lock().unwrap().frames.push(area_frame(rect, None));
        worker.video();
        let state = state.lock().unwrap();
        assert_eq!(state.screencast_area, Some(rect));
        assert!(state.captures.is_empty(), "{:?}", state.captures);
    }

    #[test]
    fn a_stalled_screencast_on_a_busy_page_starts_again_of_the_viewport() {
        let delivered = std::cell::Cell::new(0usize);
        let update = |update| {
            if matches!(update, Update::Frame(_)) {
                delivered.set(delivered.get() + 1);
            }
        };
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
        let engine = FakeEngine::from_dir(&dir).unwrap();
        let state = engine.state.clone();
        let (mut worker, _jobs, _done) = recovery_worker(engine, &update);
        worker.run_command(Command::Resize(120, 40)).unwrap();
        state
            .lock()
            .unwrap()
            .go("file:///noctiluca/fixtures/busy-stream.html");
        let page = crate::model::build(
            &state.lock().unwrap().pages["busy-stream"],
            &mut Revisions::new(),
        );
        let video = page
            .media
            .iter()
            .find(|m| m.kind == MediaKind::Video)
            .unwrap();
        let (node, rect) = (video.node, video.rect);
        state.lock().unwrap().media.insert(
            node,
            crate::engine::Playback {
                ready: 4,
                ..crate::engine::Playback::default()
            },
        );
        worker.read().unwrap();
        worker.on_screen.insert(node);
        let viewport = |state: &crate::testing::FakeState| {
            let (w, h) = (state.viewport_width as u32, state.viewport_height as u32);
            rich_embed::ScreencastFrame::new(
                rich_embed::RgbFrame::new(w, h, vec![7; (w * h * 3) as usize]).unwrap(),
                {
                    let mut value = rich_embed::FrameMeta::default();
                    value.scroll_y = state.scroll_y;
                    value.page_scale = 1.0;
                    value.device_width = f64::from(w);
                    value.device_height = f64::from(h);
                    value
                },
            )
        };
        // It plays, its area cast.
        worker.video();
        assert_eq!(state.lock().unwrap().screencast_area, Some(rect));
        state.lock().unwrap().frames.push(area_frame(rect, None));
        worker.video();
        assert_eq!(delivered.get(), 1);
        // The page lays itself out again and again; the cast sends nothing
        // more, and screenshots of the busy page fail.
        {
            let mut state = state.lock().unwrap();
            state.cast_stalled = true;
            state.capture_steps = std::iter::repeat_n(None, 1000).collect();
        }
        let start = Instant::now();
        while Instant::now() < start + STALL + Duration::from_millis(300) {
            let frame = viewport(&state.lock().unwrap());
            state.lock().unwrap().frames.push(frame);
            worker.video();
            thread::sleep(Duration::from_millis(30));
        }
        // It was started again, of the whole viewport, and draws again.
        let before = delivered.get();
        for _ in 0..5 {
            let frame = viewport(&state.lock().unwrap());
            state.lock().unwrap().frames.push(frame);
            worker.video();
            thread::sleep(crate::video::MIN_INTERVAL);
        }
        assert_eq!(state.lock().unwrap().screencast_area, None);
        assert!(state.lock().unwrap().screencast);
        assert!(delivered.get() > before, "no frame after the stall");
    }

    /// The frames handed on while the watch fixture's video plays and the
    /// page pings a change ten times a second, each reading taking 1 s,
    /// with the engine's reader or without (every reading on the tab's
    /// thread); and when the first slow reading began and ended. It runs
    /// until a frame has come after that reading, so the frames on both
    /// sides of it are there to compare.
    fn frames_around_a_slow_reading(with_reader: bool) -> (Vec<Instant>, (Instant, Instant)) {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/snapshots");
        let engine = FakeEngine::from_dir(&dir).unwrap();
        let state = engine.state.clone();
        {
            let mut state = state.lock().unwrap();
            state.with_reader = with_reader;
            state.go("file:///noctiluca/fixtures/watch.html");
        }
        let page =
            crate::model::build(&state.lock().unwrap().pages["watch"], &mut Revisions::new());
        let video = page
            .media
            .iter()
            .find(|m| m.kind == MediaKind::Video)
            .unwrap()
            .node;
        state.lock().unwrap().media.insert(
            video,
            crate::engine::Playback {
                ready: 4,
                ..crate::engine::Playback::default()
            },
        );
        let (send, frames) = mpsc::channel();
        let tab = Tab::spawn(Box::new(engine), move |update| {
            if let Update::Frame(_) = update {
                let _ = send.send(Instant::now());
            }
        });
        tab.send(Command::Resize(120, 40));
        tab.send(Command::Regions {
            on_screen: vec![video],
            intervals: Vec::new(),
            scale: 1.0,
        });
        let push_frame = |k: u32| {
            let mut state = state.lock().unwrap();
            let (w, h) = (state.viewport_width as u32, state.viewport_height as u32);
            state.frames.push(rich_embed::ScreencastFrame::new(
                rich_embed::RgbFrame::new(w, h, vec![k as u8; (w * h * 3) as usize]).unwrap(),
                {
                    let mut value = rich_embed::FrameMeta::default();
                    value.page_scale = 1.0;
                    value.device_width = f64::from(w);
                    value.device_height = f64::from(h);
                    value
                },
            ));
        };
        let deadline = Instant::now() + Duration::from_secs(20);
        let mut times: Vec<Instant> = Vec::new();
        let mut k = 0u32;
        // Frames flow first, with readings still free: the first reading,
        // at the start, is over once one is handed on.
        while times.is_empty() {
            assert!(Instant::now() < deadline, "no frame before the readings");
            push_frame(k);
            k += 1;
            thread::sleep(Duration::from_millis(33));
            times.extend(frames.try_iter());
        }
        // Then each reading takes far longer than a frame, so that what it
        // holds up shows over a slow machine's scheduling, and the page
        // pings changes until a frame has come after the first slow
        // reading ended.
        state.lock().unwrap().read_cost = Duration::from_millis(1000);
        let span = loop {
            assert!(Instant::now() < deadline, "no frame after a slow reading");
            push_frame(k);
            if k.is_multiple_of(3) {
                state.lock().unwrap().events.push(EngineEvent::Changed);
            }
            k += 1;
            thread::sleep(Duration::from_millis(33));
            times.extend(frames.try_iter());
            let first = state.lock().unwrap().slow_read_spans.first().copied();
            if let Some((began, ended)) = first
                && times.last().is_some_and(|t| *t > ended)
            {
                break (began, ended);
            }
        };
        drop(tab);
        (times, span)
    }

    #[test]
    fn a_slow_reading_does_not_stop_the_frames() {
        // On the reader's thread, a 1 s reading holds no frame: frames go
        // on being handed on while it runs.
        let (times, (began, ended)) = frames_around_a_slow_reading(true);
        let during = times.iter().filter(|t| **t > began && **t < ended).count();
        assert!(during >= 3, "{during} frames during the reading");
    }

    #[test]
    fn a_slow_reading_on_the_tabs_thread_stops_the_frames() {
        // Without a reader the same reading holds the frames for its length:
        // what the reader's thread is for. Frames came before it and after
        // it, and none while it ran.
        let (times, (began, ended)) = frames_around_a_slow_reading(false);
        let before = times.iter().rfind(|t| **t <= began);
        let after = times.iter().find(|t| **t >= ended);
        let during = times.iter().filter(|t| **t > began && **t < ended).count();
        assert_eq!(during, 0, "frames during the reading");
        let (Some(before), Some(after)) = (before, after) else {
            panic!("no frame before or after the reading");
        };
        let gap = *after - *before;
        assert!(gap >= Duration::from_millis(1000), "{gap:?}");
    }

    #[test]
    fn ended_tabs_leave_the_registry() {
        let dir = std::env::temp_dir().join(format!("noctiluca-tab-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let spawn = || Tab::spawn(Box::new(FakeEngine::from_dir(&dir).unwrap()), |_| {});
        // Fifty tabs made and dropped: each thread ends once its tab goes.
        for _ in 0..50 {
            drop(spawn());
        }
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let live = spawn();
            let ended = RUNNING
                .lock()
                .unwrap()
                .iter()
                .filter(|r| matches!(r.ended.try_recv(), Err(TryRecvError::Disconnected)))
                .count();
            drop(live);
            // The new spawn pruned every tab that had ended by then; give
            // the rest time to end, and look again.
            if ended == 0 && RUNNING.lock().unwrap().len() <= 8 {
                break;
            }
            assert!(Instant::now() < deadline, "ended tabs stay registered");
            thread::sleep(Duration::from_millis(20));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A chat as the isolated world reads it: each entry's key, revision
    /// and words; a read marks what it sends as sent, in the page, before
    /// its answer reaches the tab, and that answer can be lost (a call
    /// with no answer in time).
    #[derive(Default)]
    struct Chat {
        entries: Vec<(u64, u64, String)>,
        sent: HashMap<u64, u64>,
        /// The next read is taken in the page, and its answer lost.
        lose: bool,
        snapshot: Option<crate::engine::PageSnapshot>,
    }

    struct ChatEngine(Arc<Mutex<Chat>>);

    impl crate::engine::sealed::Sealed for ChatEngine {}
    impl Engine for ChatEngine {
        fn resize(&mut self, _: u16, _: u16) -> io::Result<()> {
            Ok(())
        }
        fn open(&mut self, _: TabId, _: &str) -> io::Result<()> {
            Ok(())
        }
        fn history(&mut self, _: TabId, _: HistoryStep) -> io::Result<()> {
            Ok(())
        }
        fn state(&self, _: TabId) -> PageState {
            PageState::default()
        }
        fn snapshot(&mut self, _: TabId) -> io::Result<crate::engine::PageSnapshot> {
            Ok(self.0.lock().unwrap().snapshot.clone().unwrap())
        }
        fn capture(&mut self, _: TabId, _: Rect, _: Format) -> io::Result<crate::engine::Frame> {
            Err(io::Error::other("no capture"))
        }
        fn act(&mut self, _: TabId, _: &PageAction) -> io::Result<()> {
            Ok(())
        }
        fn events(&mut self) -> Vec<EngineEvent> {
            Vec::new()
        }
        fn read_live(
            &mut self,
            _: TabId,
            _: NodeId,
            full: bool,
        ) -> io::Result<crate::engine::LiveRead> {
            let mut chat = self.0.lock().unwrap();
            if full {
                chat.sent.clear();
            }
            let mut read = crate::engine::LiveRead::default();
            let mut sent = HashMap::new();
            for (key, rev, words) in &chat.entries {
                read.order.push(*key);
                if chat.sent.get(key) != Some(rev) {
                    read.fresh.push((*key, serde_json::json!([{ "t": words }])));
                }
                sent.insert(*key, *rev);
            }
            chat.sent = sent;
            if std::mem::take(&mut chat.lose) {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Runtime.callFunctionOn: no answer in time",
                ));
            }
            Ok(read)
        }
    }

    fn chat_worker<'a>(
        update: &'a dyn Fn(Update),
        words: &[&str],
    ) -> (Worker<'a>, Arc<Mutex<Chat>>) {
        use crate::testing::PageBuilder;
        let mut builder = PageBuilder::new("https://example.test/chat", "chat", 400.0, 400.0);
        let log = builder.element(
            builder.body(),
            "DIV",
            &[("role", "log")],
            &[],
            Some(Rect::new(0.0, 0.0, 300.0, 200.0)),
        );
        let entry = builder.element(log, "DIV", &[], &[], Some(Rect::new(0.0, 0.0, 300.0, 18.0)));
        builder.text(entry, "from the snapshot", Rect::new(0.0, 0.0, 300.0, 18.0));
        let chat = Arc::new(Mutex::new(Chat {
            entries: words
                .iter()
                .enumerate()
                .map(|(i, w)| (i as u64 + 1, 0, w.to_string()))
                .collect(),
            snapshot: Some(builder.snapshot()),
            ..Chat::default()
        }));
        let (worker, _jobs, _done) = worker_of(Box::new(ChatEngine(chat.clone())), update);
        (worker, chat)
    }

    fn said(worker: &Worker) -> Vec<String> {
        worker.page.as_ref().unwrap().logs[0]
            .entries
            .iter()
            .map(crate::model::Entry::text)
            .collect()
    }

    #[test]
    fn an_edit_in_a_live_read_whose_answer_was_lost_still_comes() {
        // A read the page took but whose answer never came marked its
        // entries as sent: the tab reads the log whole next, so the line
        // edited meanwhile (a chat's "message deleted") comes, with no
        // new line to show the tab it was behind.
        let update = |_| {};
        let (mut worker, chat) = chat_worker(&update, &["ada: hi", "bea: hello"]);
        worker.read().unwrap();
        assert_eq!(said(&worker), ["ada: hi", "bea: hello"]);
        {
            let mut chat = chat.lock().unwrap();
            chat.entries[0] = (1, 1, "ada: <deleted>".into());
            chat.lose = true;
        }
        worker.read_live();
        assert_eq!(said(&worker), ["ada: hi", "bea: hello"]);
        worker.read_live();
        assert_eq!(said(&worker), ["ada: <deleted>", "bea: hello"]);
    }

    #[test]
    fn a_log_keeps_the_lines_the_page_drops_from_its_start() {
        // #892: a chat keeps its newest lines only in the page. Those it
        // drops stay in the log, to scroll up to and to hold a pause on,
        // through live reads and snapshots alike.
        let update = |_| {};
        let (mut worker, chat) = chat_worker(&update, &["one", "two", "three"]);
        worker.read().unwrap();
        {
            let mut chat = chat.lock().unwrap();
            chat.entries.remove(0);
            chat.entries.push((4, 0, "four".into()));
        }
        worker.read_live();
        assert_eq!(said(&worker), ["one", "two", "three", "four"]);
        {
            let mut chat = chat.lock().unwrap();
            chat.entries.drain(..2);
            chat.entries.push((5, 0, "five".into()));
        }
        worker.read().unwrap();
        assert_eq!(said(&worker), ["one", "two", "three", "four", "five"]);
        // Rendered anew (new nodes, new keys) with its oldest dropped: its
        // words line up, and the lines above stay.
        chat.lock().unwrap().entries = vec![(10, 0, "four".into()), (11, 0, "five".into())];
        worker.read_live();
        assert_eq!(said(&worker), ["one", "two", "three", "four", "five"]);
        // Other lines altogether: the page's.
        chat.lock().unwrap().entries = vec![(20, 0, "six".into()), (21, 0, "seven".into())];
        worker.read_live();
        assert_eq!(said(&worker), ["six", "seven"]);
    }
}
