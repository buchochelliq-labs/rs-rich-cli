//! Video in its region: frames of a playing `<video>`, cut from Chrome's
//! screencast, handed to the picture side to draw.
//!
//! - **Only while something plays on screen.** The tab turns Chrome's
//!   screencast on when a video plays in a region the view shows, and off
//!   when none does. It runs on demand: Chrome is kept one frame ahead
//!   of what is taken, so a take finds a fresh frame and Chrome encodes
//!   about as many as are used. Drawn as character art, a region asks for
//!   a scaled screencast: no more pixels than it is drawn in.
//! - **Cropped per region.** Each frame is the viewport; each playing
//!   region's rectangle is cut from it by the frame's own scroll position
//!   ([`ScreencastFrame::crop`]). A region Chrome's viewport does not hold
//!   (our scroll is in rows, Chrome's follows when the view rests) is
//!   captured on its own instead.
//! - **At most [`MAX_FPS`] a region, evenly spaced.** Frames are taken
//!   no faster than that, or than the app's pacing asks, on even slots a
//!   frame's time apart ([`Frames::next_due`] says when the next is due,
//!   so the tab wakes for it rather than on a coarse tick). How many of
//!   them reach the terminal, in which protocol, within the terminal's
//!   byte budget, is rs-rich-art's frame pacing ([`Pacer`]), which
//!   [`Pacing`] runs per region on the app's side; a fast terminal on
//!   this machine gets the full rate, an SSH link fewer frames, or a
//!   cheaper protocol.
//! - **On the source's clock.** Chrome stamps each screencast frame; a
//!   region's frames are shown on slots of the video's own frames, the
//!   pacing's spacing rounded up to a whole number of them (30, 15 or 10 a
//!   second of a 30 fps video, 24 or 12 of a 24 fps one), and a frame the
//!   page painted between two of the video's is not shown. After a stall
//!   the next frames keep their spacing rather than catch up. Frames the
//!   encoder cannot keep up with are not taken ([`take_every`]): frames
//!   are dropped at the tab, evenly, not later in turn.
//!
//! - **Encoded off the thread that draws.** A frame the pacing lets
//!   through in Kitty, iTerm2 or Sixel is encoded on [`Encoder`]'s thread
//!   before it is shown, so the painter finds its escape made and the keys
//!   never wait on it.
//!
//! Nothing here looks at a site: any `<video>` with a playing state is a
//! moving region.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use rich_art::picture::{ByteBudget, Pacer, Picture, PictureEncoding, PixelFormats, Pixels};
use rich_embed::ScreencastFrame;

use crate::engine::{NodeId, Rect};

/// The most frames a second a region is given: a ceiling, not a target.
/// The byte budget decides how many of them a terminal is sent.
pub const MAX_FPS: u32 = 30;

/// How far under its share a region is paced: what a frame costs is
/// learned from the frames before it, and one can cost more.
pub const HEADROOM: f64 = 0.1;

/// How long a moving region goes without a frame before its picture is
/// said to have stalled ([`Pacing::stalled`]).
pub const STALLED: Duration = Duration::from_secs(3);

/// The shortest time between two frames of one region.
pub const MIN_INTERVAL: Duration = Duration::from_millis(1000 / MAX_FPS as u64);

/// A frame of one playing region: its pixels, as Chrome painted them.
#[derive(Clone, Debug, PartialEq)]
pub struct VideoFrame {
    /// The video element.
    pub node: NodeId,
    /// The region's pixels (RGB).
    pub pixels: rich_embed::RgbFrame,
    /// Counts the region's frames from 1.
    pub seq: u64,
}

/// A region that may move: a video's node and rectangle, whether it plays
/// and whether the view shows it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Region {
    /// The video's node.
    pub node: NodeId,
    /// Where it is, in CSS pixels of the document.
    pub rect: Rect,
    /// Whether it plays.
    pub playing: bool,
    /// Whether the view shows it.
    pub on_screen: bool,
    /// How long the app's pacing wants between two of its frames; never
    /// less than [`MIN_INTERVAL`].
    pub interval: Option<Duration>,
}

impl Region {
    /// Whether it should have frames now.
    pub fn moving(&self) -> bool {
        self.playing && self.on_screen && !self.rect.is_empty()
    }
}

/// The frame side of a tab: which regions move, whether the screencast is
/// on, and each region's next frame.
#[derive(Debug, Default)]
pub struct Frames {
    /// Whether the screencast is on.
    pub on: bool,
    /// Each moving region's last frame.
    last: Vec<Last>,
    /// The last frame's number, over every region and every stop, so a
    /// region that moves again goes on from where it stopped: its painter
    /// side keeps the number it last drew.
    seq: u64,
}

/// A moving region's last frame: the slot it was taken for (frames keep
/// to slots a frame's time apart), when it was taken, and the spacing it
/// was due at; and, when the browser stamps its frames, the source's
/// clock ([`Source`]).
#[derive(Clone, Debug)]
struct Last {
    node: NodeId,
    slot: Instant,
    taken: Instant,
    every: Duration,
    source: Source,
}

/// What the frames' own timestamps say of a region's source: the stamp of
/// the last frame shown, the newest stamp seen, and the gaps between
/// stamps seen that are shorter than the spacing, which give its frame
/// rate.
///
/// A frame is shown when it is at least the spacing on from the last one
/// on the source's clock, the spacing rounded up to a whole number of the
/// source's frames once their rate is known (give or take a quarter of a
/// frame): every one
/// of a 24 fps video at 30 a second (not every fourth twice), every other
/// one of a 30 fps video at 20 a second (15 evenly, not a mix of one and
/// two). A frame the page painted before the source's next (its player's
/// clock moved) still shows the last one, and is not shown.
///
/// The browser sends a frame only once the last is taken, so the gaps seen
/// are no shorter than the tab's own spacing unless frames came faster
/// than it took them (it takes one a little before the spacing is up, and
/// finds it early): only those say what the source's rate is. A tab slow
/// to take frames never learns a rate slower than the source's from them.
#[derive(Clone, Debug, Default)]
struct Source {
    shown: Option<f64>,
    seen: Option<f64>,
    gaps: Vec<f64>,
}

/// How many gaps between stamps the source's rate is learned from.
const GAPS: usize = 15;

/// Frame rates a source commonly has: a learned period near one of them
/// is taken as it.
const RATES: [f64; 9] = [60.0, 50.0, 30.0, 25.0, 24.0, 20.0, 15.0, 12.0, 10.0];

impl Source {
    /// Note a frame stamped `ts` taken from the browser for a region shown
    /// every `every`.
    fn see(&mut self, ts: f64, every: Duration) {
        if let Some(seen) = self.seen {
            let gap = ts - seen;
            if gap > 0.004 && gap < every.as_secs_f64() * 1.05 {
                if self.gaps.len() == GAPS {
                    self.gaps.remove(0);
                }
                self.gaps.push(gap);
            }
        }
        self.seen = Some(ts);
    }

    /// The source's frame period in seconds, once learned: the median of
    /// the gaps, when most of them are within a tenth of it (a page's own
    /// paints between the source's frames make odd gaps), snapped to a
    /// common rate within 5%.
    fn period(&self) -> Option<f64> {
        if self.gaps.len() < 5 {
            return None;
        }
        let mut gaps = self.gaps.clone();
        gaps.sort_by(f64::total_cmp);
        let median = gaps[gaps.len() / 2];
        let near = gaps
            .iter()
            .filter(|g| (*g - median).abs() <= median * 0.1)
            .count();
        if near * 3 < gaps.len() * 2 {
            return None;
        }
        let snapped = RATES
            .iter()
            .map(|rate| 1.0 / rate)
            .find(|p| (median - p).abs() <= p * 0.05);
        Some(snapped.unwrap_or(median))
    }

    /// The spacing frames are shown at: `every` rounded up to a whole
    /// number of the source's frames once their rate is known.
    fn target(&self, every: Duration) -> Duration {
        match self.period() {
            Some(period) => {
                let frames = (every.as_secs_f64() / period - 0.02).ceil().max(1.0);
                Duration::from_secs_f64(period * frames)
            }
            None => every,
        }
    }

    /// Whether a frame stamped `ts` comes too soon after the last shown one
    /// on the source's clock: less than the spacing on, give or take a
    /// quarter of a source frame (of the spacing while their rate is not
    /// known), as the browser's stamps of one source's frames vary.
    fn early(&self, ts: f64, every: Duration) -> bool {
        let Some(shown) = self.shown else {
            return false;
        };
        let target = self.target(every).as_secs_f64();
        let slack = self.period().unwrap_or(every.as_secs_f64().min(target)) / 4.0;
        let gap = ts - shown;
        // A clock that went back far (a restarted stream): start again.
        gap > -0.5 && gap < target - slack
    }
}

/// The spacing `region`'s frames keep to.
fn every(region: &Region) -> Duration {
    region.interval.unwrap_or(MIN_INTERVAL).max(MIN_INTERVAL)
}

/// What [`Frames::plan`] asks the tab to do.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Plan {
    /// Turn the screencast on or off.
    pub screencast: Option<bool>,
    /// Regions that stopped moving.
    pub stopped: Vec<NodeId>,
    /// Whether a frame is due for some region now.
    pub due: bool,
}

impl Frames {
    /// What to do with `regions` at `now`.
    pub fn plan(&mut self, regions: &[Region], now: Instant) -> Plan {
        let moving: Vec<&Region> = regions.iter().filter(|r| r.moving()).collect();
        let mut plan = Plan::default();
        let want = !moving.is_empty();
        if want != self.on {
            self.on = want;
            plan.screencast = Some(want);
        }
        self.last.retain(|last| {
            let keep = moving.iter().any(|r| r.node == last.node);
            if !keep {
                plan.stopped.push(last.node);
            }
            keep
        });
        plan.due = moving.iter().any(|r| self.due(r, now));
        plan
    }

    /// Whether `region`'s next frame is due at `now` ([`wait`](Self::wait)).
    fn due(&self, region: &Region, now: Instant) -> bool {
        self.wait(region, now).is_zero()
    }

    /// How long until `region`'s next frame is due: zero when it is.
    ///
    /// - Stamped frames are shown by the source's clock, so the tab takes
    ///   one no sooner than a sixteenth of a slot before the slot after
    ///   the last was taken: after a stall, frames do not bunch up to
    ///   catch up, and each shown frame is checked against the source's
    ///   slots ([`Source::early`]).
    /// - Frames with no stamp keep to slots a frame's time apart: the next
    ///   slot has come (an eighth of a frame early is on time: the tab
    ///   wakes for it, give or take its clock), and half a frame has gone
    ///   since the last was taken.
    fn wait(&self, region: &Region, now: Instant) -> Duration {
        let every = every(region);
        let Some(last) = self.last.iter().find(|l| l.node == region.node) else {
            return Duration::ZERO;
        };
        let due = if last.source.shown.is_some() {
            let target = last.source.target(every);
            last.taken + target - target / 16
        } else {
            (last.slot + every - every / 8).max(last.taken + every / 2)
        };
        due.saturating_duration_since(now)
    }

    /// When `node`'s last frame was taken, if it has one.
    pub fn taken(&self, node: NodeId) -> Option<Instant> {
        self.last.iter().find(|l| l.node == node).map(|l| l.taken)
    }

    /// How long until a moving region's next frame is due, if any moves:
    /// how long the tab may sleep before it looks again.
    pub fn next_due(&self, regions: &[Region], now: Instant) -> Option<Duration> {
        regions
            .iter()
            .filter(|r| r.moving())
            .map(|r| self.wait(r, now))
            .min()
    }

    /// Cut the due regions out of `frame`. Regions the frame does not hold
    /// come back in the second list, to capture on their own. A stamped
    /// frame that comes before its region's next slot on the source's
    /// clock is not cut for it: the region waits for the next.
    pub fn cut(
        &mut self,
        regions: &[Region],
        frame: Option<&ScreencastFrame>,
        now: Instant,
    ) -> (Vec<VideoFrame>, Vec<Region>) {
        let mut cut = Vec::new();
        let mut missing = Vec::new();
        let ts = frame.and_then(|f| f.meta.timestamp);
        for region in regions.iter().filter(|r| r.moving()) {
            if !self.due(region, now) {
                continue;
            }
            if let Some(ts) = ts
                && let Some(last) = self.last.iter_mut().find(|l| l.node == region.node)
            {
                last.source.see(ts, every(region));
                if last.source.early(ts, every(region)) {
                    continue;
                }
            }
            let r = region.rect;
            match frame.and_then(|f| f.crop(r.x, r.y, r.width, r.height)) {
                // Wholly in the frame: cut. Partly in: the rest is not
                // painted there, so it is captured as missing ones are.
                Some(pixels) if whole(&pixels, frame, r) => {
                    cut.push(self.stamp_every(region.node, every(region), pixels, now, ts));
                }
                _ => missing.push(*region),
            }
        }
        (cut, missing)
    }

    /// The number of a frame taken outside the regions' plan (a live
    /// canvas's capture): after every frame numbered so far, so the
    /// painter side never takes it for an older one.
    pub fn number(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    /// A frame of `node` taken some other way (a capture of its region).
    pub fn stamp(
        &mut self,
        node: NodeId,
        pixels: rich_embed::RgbFrame,
        now: Instant,
    ) -> VideoFrame {
        let every = self
            .last
            .iter()
            .find(|l| l.node == node)
            .map_or(MIN_INTERVAL, |l| l.every);
        self.stamp_every(node, every, pixels, now, None)
    }

    /// A frame of `node`, due every `every`, taken at `now`: on the next
    /// slot when it is near, else (a first frame, a pause) on a new run of
    /// slots from now; with the browser's stamp `ts`, if it has one. A
    /// frame with no stamp (a capture) leaves the source's clock: the
    /// next stamped frame starts its slots again.
    fn stamp_every(
        &mut self,
        node: NodeId,
        every: Duration,
        pixels: rich_embed::RgbFrame,
        now: Instant,
        ts: Option<f64>,
    ) -> VideoFrame {
        self.seq += 1;
        let seq = self.seq;
        let at = |slot: Option<Instant>| match slot.map(|s| s + every) {
            Some(next) if now + every / 4 >= next && now < next + every => next,
            _ => now,
        };
        match self.last.iter_mut().find(|l| l.node == node) {
            Some(last) => {
                last.slot = at(Some(last.slot));
                last.taken = now;
                last.every = every;
                last.source.shown = ts;
            }
            None => {
                self.last.push(Last {
                    node,
                    slot: at(None),
                    taken: now,
                    every,
                    source: Source {
                        shown: ts,
                        seen: ts,
                        gaps: Vec::new(),
                    },
                });
            }
        }
        VideoFrame { node, pixels, seq }
    }
}

/// The part of the document the screencast need show: the one moving
/// region's box, when it is the only one and Chrome's viewport (`view`, in
/// the document's CSS pixels) holds all of it. Chrome then encodes, and
/// the tab decodes, that region's pixels rather than the whole
/// viewport's. `None`, the whole viewport, otherwise: no region moves,
/// several do (one frame cuts them all), the view is not known, or the
/// region is partly out of Chrome's viewport, which paints only what it
/// holds (the part out of it is captured on its own, as a frame of the
/// viewport tells).
pub fn screencast_area(regions: &[Region], view: Option<Rect>) -> Option<Rect> {
    let mut moving = regions.iter().filter(|r| r.moving());
    let region = moving.next()?;
    if moving.next().is_some() {
        return None;
    }
    let view = view?;
    let r = region.rect;
    // Half a pixel of slack: a box's edge and the viewport's round apart.
    let inside = r.x >= view.x - 0.5
        && r.y >= view.y - 0.5
        && r.right() <= view.right() + 0.5
        && r.bottom() <= view.bottom() + 0.5;
    inside.then_some(r)
}

/// The app's side of the frames: one live [`Picture`] per region (its
/// frames keep one id, so Kitty replaces the image it holds), drawn as
/// rs-rich-art's [`Pacer`] allows within the terminal's [`ByteBudget`].
///
/// - Every moving region gets an equal share of the budget. Regions off
///   screen get no frames (the tab sends none).
/// - The newest frame is offered first; one that is not due is dropped.
/// - What a frame cost is what the painter counted for its picture
///   ([`picture_bytes`]), taken when the next frame comes: a frame not
///   yet painted is counted at the pacer's estimate.
/// - When the share allows fewer than the budget's floor of frames a
///   second, the region steps down: Kitty, iTerm2, Sixel, then cells.
pub struct Pacing {
    formats: PixelFormats,
    /// The bytes a second the moving regions may cost in all.
    pub budget: ByteBudget,
    /// The protocol a new region starts at.
    pub start: Pixels,
    /// Other moving pictures sharing the budget (animated GIFs in view).
    pub others: usize,
    regions: HashMap<NodeId, Paced>,
    cell: rich_art::graphics::CellPixels,
}

impl std::fmt::Debug for Pacing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Pacing")
            .field("formats", &self.formats)
            .field("budget", &self.budget)
            .field("start", &self.start)
            .field("others", &self.others)
            .field("cell", &self.cell)
            .finish_non_exhaustive()
    }
}

/// One region's pacing.
struct Paced {
    pacer: Pacer,
    picture: Picture,
    /// The last frame given to the painter: when, and its picture's byte
    /// count then; settled at the next frame.
    pending: Option<(Instant, u64)>,
    /// Whether it moves now.
    moving: bool,
    /// The newest frame's count, so an older one is not shown after it.
    seq: u64,
    /// When its last frame came.
    came: Instant,
}

/// What counts a picture's bytes: the painter's counter in the app,
/// an encoder in a test.
pub type ByteCounter = fn(u32) -> u64;

impl Pacing {
    /// Pacing within `budget`, starting regions at `start`.
    pub fn new(budget: ByteBudget, start: Pixels) -> Pacing {
        Self::with_formats(budget, start, PixelFormats::all())
    }

    /// Pace only representations supported by this terminal.
    pub fn with_formats(budget: ByteBudget, start: Pixels, formats: PixelFormats) -> Pacing {
        Pacing {
            formats,
            budget,
            start,
            others: 0,
            regions: HashMap::new(),
            cell: rich_art::graphics::CellPixels::DEFAULT,
        }
    }

    /// Select the physical cell size used to estimate new frame costs.
    pub fn set_cell_pixels(&mut self, cell: rich_art::graphics::CellPixels) {
        self.cell = cell;
    }

    /// The protocol to start video at: character art over SSH unless the
    /// user asked for a protocol (`asked`), else what the terminal speaks.
    pub fn start_for(asked: Option<Pixels>, detected: Pixels) -> Pixels {
        match asked {
            Some(pixels) => pixels,
            None if crate::pictures::over_ssh() => Pixels::Cells,
            None => detected,
        }
    }

    /// Each moving region's share of the budget, which the other moving
    /// pictures share too.
    fn share(&self) -> f64 {
        1.0 / (self.moving() + self.others).max(1) as f64
    }

    /// How many regions move now.
    pub fn moving(&self) -> usize {
        self.regions.values().filter(|r| r.moving).count()
    }

    /// The share the pacer keeps to: [`HEADROOM`] under the region's
    /// share, since a frame can cost more than the frames before it.
    fn paced_share(&self) -> f64 {
        self.share() * (1.0 - HEADROOM)
    }

    /// Offer `frame`, for a region of `cols` x `rows` cells, at `now`.
    /// The picture to draw now when it is due, else `None`. `counted`
    /// says what the painter has sent of a picture so far.
    pub fn offer(
        &mut self,
        frame: &VideoFrame,
        cols: usize,
        rows: usize,
        now: Instant,
        counted: ByteCounter,
    ) -> Option<Picture> {
        let (w, h) = (frame.pixels.width(), frame.pixels.height());
        let rgba = frame.pixels.to_rgba();
        if !self.regions.contains_key(&frame.node) {
            let picture = Picture::from_rgba(w, h, rgba.clone())?;
            let pacer = Pacer::with_formats(self.start, cols, rows, self.formats);
            self.regions.insert(
                frame.node,
                Paced {
                    pacer,
                    picture,
                    pending: None,
                    moving: true,
                    seq: 0,
                    came: now,
                },
            );
        }
        let share = {
            let region = self.regions.get_mut(&frame.node)?;
            region.moving = true;
            region.came = now;
            region.pacer.resize(cols, rows);
            if frame.seq <= region.seq {
                return None;
            }
            self.paced_share()
        };
        let budget = self.budget;
        let region = self.regions.get_mut(&frame.node)?;
        // What the last frame cost, now that it was painted.
        if let Some((at, before)) = region.pending.take() {
            let spent = counted(region.picture.id()).saturating_sub(before);
            region.pacer.sent(at, (spent > 0).then_some(spent));
        }
        region.pacer.set_cell_pixels(self.cell);
        while region.pacer.settle(&budget, share) {}
        if region.seq > 0 && !region.pacer.due(now, &budget, share) {
            return None;
        }
        region.picture = region.picture.next_rgba(w, h, rgba)?;
        region.seq = frame.seq;
        region.pending = Some((now, counted(region.picture.id())));
        Some(region.picture.clone())
    }

    /// The region stopped moving; its last frame stays.
    pub fn still(&mut self, node: NodeId) {
        if let Some(region) = self.regions.get_mut(&node) {
            region.moving = false;
            region.pending = None;
        }
    }

    /// Whether `node` moves but its frames stopped coming: none for
    /// [`STALLED`] by `now`. The tab says when a region stops (paused, off
    /// screen); a moving one that gets no frames shows a picture that no
    /// longer follows the video.
    pub fn stalled(&self, node: NodeId, now: Instant) -> bool {
        self.regions
            .get(&node)
            .is_some_and(|r| r.moving && now.saturating_duration_since(r.came) >= STALLED)
    }

    /// Forget every region: a new document.
    pub fn clear(&mut self) {
        self.regions.clear();
    }

    /// Forget a region gone from the page.
    pub fn forget(&mut self, node: NodeId) {
        self.regions.remove(&node);
    }

    /// Forget regions that no longer occur on the current page.
    pub(crate) fn retain_regions(&mut self, nodes: &std::collections::HashSet<NodeId>) {
        self.regions.retain(|node, _| nodes.contains(node));
    }

    /// Whether `node` is a region it paces (it has had a frame since the
    /// document opened, and is not gone).
    pub fn has(&self, node: NodeId) -> bool {
        self.regions.contains_key(&node)
    }

    /// Whether this picture belongs to the current incarnation of a region.
    pub(crate) fn owns_picture(&self, node: NodeId, picture: &Picture) -> bool {
        self.regions
            .get(&node)
            .is_some_and(|region| region.picture.id() == picture.id())
    }

    /// The protocol `node`'s frames are drawn in now.
    pub fn pixels(&self, node: NodeId) -> Pixels {
        self.regions
            .get(&node)
            .map_or(self.start, |r| r.pacer.pixels())
    }

    /// The bytes `node`'s frames cost in the last two seconds.
    pub fn recent_bytes(&self, node: NodeId) -> u64 {
        self.regions
            .get(&node)
            .map_or(0, |r| r.pacer.recent_bytes())
    }

    /// The bytes a second `node` may spend: its share of the budget.
    pub fn cap(&self) -> f64 {
        self.budget.bytes_per_second as f64 * self.share()
    }

    /// How long the tab should wait between two frames of each moving
    /// region, so it cuts no frame the pacing would drop.
    pub fn intervals(&self) -> Vec<(NodeId, Duration)> {
        let share = self.paced_share();
        let mut out: Vec<(NodeId, Duration)> = self
            .regions
            .iter()
            .filter(|(_, r)| r.moving)
            .map(|(node, r)| {
                let fps = r.pacer.fps(&self.budget, share).max(0.1);
                (*node, Duration::from_secs_f64(1.0 / fps).max(MIN_INTERVAL))
            })
            .collect();
        out.sort_by_key(|(node, _)| *node);
        out
    }
}

/// How long the tab should wait between two frames of a region: what the
/// pacing asks (`paced`), or what a frame costs the encoder (`encode`)
/// with [`HEADROOM`], whichever is longer. Frames are then dropped in one
/// place, the tab, at an even rate ([`Frames`] rounds it to the source's
/// frames), not in turn by the pacing and the encoder's queue, which keeps
/// the newest of the frames that wait.
pub fn take_every(paced: Duration, encode: Option<Duration>) -> Duration {
    let encode = encode.map_or(Duration::ZERO, |e| e.mul_f64(1.0 + HEADROOM));
    paced.max(encode).max(MIN_INTERVAL)
}

/// A frame to encode: its region's picture, the protocol and the cells it
/// is drawn in.
#[derive(Clone, Debug)]
pub struct Job {
    /// The region's node.
    pub node: NodeId,
    /// The frame.
    pub picture: Picture,
    /// The protocol it is drawn with.
    pub pixels: Pixels,
    /// Its width in cells.
    pub cols: usize,
    /// Its height in cells.
    pub rows: usize,
}

/// Video frames encoded off the thread that draws: each [`Job`]'s escape
/// is made ahead ([`Picture::prepare`]) on a thread of its own, and the
/// job handed to `done` once it is, so the painter finds it made. Only a
/// region's newest frame waits: one that comes while an older is waiting
/// takes its place.
///
/// A Sixel frame takes tens of milliseconds to encode and a Kitty one
/// several: on the thread that draws, that is time the keys and the rest
/// of the screen wait, every frame.
pub struct Encoder {
    queue: std::sync::Arc<(std::sync::Mutex<Queue>, std::sync::Condvar)>,
    /// What a frame of each region costs to encode lately, in the protocol
    /// it was last encoded in.
    costs: std::sync::Arc<std::sync::Mutex<HashMap<NodeId, (Pixels, Duration)>>>,
}

#[derive(Default)]
struct Queue {
    waiting: Vec<(Job, Option<(u16, u16)>)>,
    closed: bool,
}

impl Encoder {
    /// An encoder whose thread hands each job, encoded, to `done`. The
    /// thread ends when the encoder is dropped.
    pub fn spawn(done: impl Fn(Job) + Send + 'static) -> Encoder {
        Self::spawn_with_context(PictureEncoding::new(Default::default()), done)
    }

    /// Prepare with the same immutable encoding permissions as the painter.
    /// Each job's measured cell dimensions replace the context's default metrics.
    pub fn spawn_with_context(
        context: PictureEncoding,
        done: impl Fn(Job) + Send + 'static,
    ) -> Encoder {
        Self::spawn_encoding(context, None, done)
    }

    /// Prepare bound resources with exactly the presentation used by first paint.
    pub fn spawn_with_presentation(
        presentation: rich_intuituive::ImagePresentation,
        done: impl Fn(Job) + Send + 'static,
    ) -> Encoder {
        Self::spawn_encoding(
            presentation.encoding(Default::default()),
            Some(presentation),
            done,
        )
    }

    fn spawn_encoding(
        context: PictureEncoding,
        presentation: Option<rich_intuituive::ImagePresentation>,
        done: impl Fn(Job) + Send + 'static,
    ) -> Encoder {
        let queue = std::sync::Arc::new((
            std::sync::Mutex::new(Queue::default()),
            std::sync::Condvar::new(),
        ));
        let shared = queue.clone();
        let costs = std::sync::Arc::new(std::sync::Mutex::new(HashMap::new()));
        let measured = costs.clone();
        std::thread::spawn(move || {
            loop {
                let (mut job, metrics) = {
                    let (lock, ready) = &*shared;
                    let mut queue = lock.lock().unwrap_or_else(|e| e.into_inner());
                    while queue.waiting.is_empty() && !queue.closed {
                        queue = ready.wait(queue).unwrap_or_else(|e| e.into_inner());
                    }
                    if queue.closed {
                        return;
                    }
                    queue.waiting.remove(0)
                };
                if let Some(presentation) = presentation {
                    job.picture = presentation.picture(&job.picture);
                }
                let tracing = crate::trace::on();
                if tracing {
                    crate::trace::media(&format!(
                        "{{\"stage\":\"encoder_start\",\"decoded_bytes\":{}}}",
                        job.picture.image().as_dynamic_image().as_bytes().len()
                    ));
                }
                let at = crate::trace::start();
                let began = Instant::now();
                let cell = metrics
                    .filter(|&(w, h)| w > 0 && h > 0)
                    .map(|(w, h)| rich_art::graphics::CellPixels::new(w.into(), h.into()))
                    .unwrap_or_default();
                job.picture.prepare_with_context(
                    crate::pictures::view(job.pixels),
                    job.cols,
                    job.rows,
                    {
                        let mut value = context;
                        value.cell_pixels = cell;
                        value
                    },
                );
                {
                    // A moving average: one slow frame does not halve the rate.
                    let took = began.elapsed();
                    let mut costs = measured.lock().unwrap_or_else(|e| e.into_inner());
                    let cost = costs.entry(job.node).or_insert((job.pixels, took));
                    cost.1 = if cost.0 == job.pixels {
                        (cost.1 * 3 + took) / 4
                    } else {
                        took
                    };
                    cost.0 = job.pixels;
                }
                if tracing {
                    crate::trace::media(r#"{"stage":"encoder_done"}"#);
                }
                if crate::trace::on() {
                    crate::trace::event(
                        "encode",
                        serde_json::json!({"node": job.node, "ms": crate::trace::ms(at),
                            "pixels": format!("{:?}", job.pixels),
                            "cols": job.cols, "rows": job.rows}),
                    );
                }
                done(job);
            }
        });
        Encoder { queue, costs }
    }

    /// What a frame of `node` costs to encode in `pixels` lately, once one
    /// was.
    pub fn cost(&self, node: NodeId, pixels: Pixels) -> Option<Duration> {
        self.costs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&node)
            .filter(|(was, _)| *was == pixels)
            .map(|(_, cost)| *cost)
    }

    /// Discard frames still waiting after the owning document or view changes.
    /// An encode already executing may finish; its owner still validates delivery.
    pub fn clear_waiting(&self) {
        self.queue
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .waiting
            .clear();
    }

    /// Keep waiting frames only for regions present in the current model.
    pub fn retain_waiting(&self, nodes: &std::collections::HashSet<NodeId>) {
        self.queue
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .waiting
            .retain(|(job, _)| nodes.contains(&job.node));
    }

    /// Encode `job`, in place of any frame of its region still waiting.
    pub fn encode(&self, job: Job) {
        self.encode_with_metrics(job, None);
    }

    /// Prepare with the terminal's measured physical cell dimensions.
    pub fn encode_with_metrics(&self, job: Job, metrics: Option<(u16, u16)>) {
        let (lock, ready) = &*self.queue;
        let mut queue = lock.lock().unwrap_or_else(|e| e.into_inner());
        queue
            .waiting
            .retain(|(waiting, _)| waiting.node != job.node);
        queue.waiting.push((job, metrics));
        if crate::trace::on() {
            crate::trace::media(&format!(
                "{{\"stage\":\"encoder_queue\",\"waiting\":{},\"decoded_bytes\":{}}}",
                queue.waiting.len(),
                queue
                    .waiting
                    .iter()
                    .map(|(job, _)| job.picture.image().as_dynamic_image().as_bytes().len())
                    .sum::<usize>()
            ));
        }
        ready.notify_one();
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        let (lock, ready) = &*self.queue;
        lock.lock().unwrap_or_else(|e| e.into_inner()).closed = true;
        ready.notify_one();
    }
}

impl std::fmt::Debug for Encoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Encoder").finish_non_exhaustive()
    }
}

/// Whether `pixels`, cut from `frame` for `rect`, is all of `rect`: within
/// a pixel of its size at the frame's scale.
fn whole(pixels: &rich_embed::RgbFrame, frame: Option<&ScreencastFrame>, rect: Rect) -> bool {
    let Some(frame) = frame else {
        return false;
    };
    let device = if frame.meta.device_width > 0.0 {
        frame.meta.device_width
    } else {
        frame.pixels.width() as f64
    };
    let scale = frame.pixels.width() as f64 / device * frame.meta.page_scale.max(f64::MIN_POSITIVE);
    (pixels.width() as f64 + 1.5) >= rect.width * scale
        && (pixels.height() as f64 + 1.5) >= rect.height * scale
}

#[cfg(test)]
mod tests {
    use super::*;
    use rich_embed::{FrameMeta, RgbFrame as Rgb};

    fn frame(scroll_y: f64) -> ScreencastFrame {
        ScreencastFrame::new(Rgb::new(100, 100, vec![7; 100 * 100 * 3]).unwrap(), {
            let mut value = FrameMeta::default();
            value.scroll_y = scroll_y;
            value.page_scale = 1.0;
            value.device_width = 100.0;
            value.device_height = 100.0;
            value
        })
    }

    fn region(node: NodeId, y: f64, playing: bool, on_screen: bool) -> Region {
        Region {
            node,
            rect: Rect::new(10.0, y, 40.0, 20.0),
            playing,
            on_screen,
            interval: None,
        }
    }

    /// A tab's frame loop over a browser that paints `paints` (each when
    /// it comes, in seconds from the start, and its stamp), looking every
    /// millisecond until `until` except while `busy` (a reading holding
    /// the tab's thread), and only every 66 ms before `coarse`: when a frame is due, it takes the newest paint
    /// not yet taken and cuts it. Each frame cut: when, and its stamp.
    fn run_source(
        paints: &[(f64, f64)],
        interval: Option<Duration>,
        busy: Option<(f64, f64)>,
        coarse: f64,
        until: f64,
    ) -> Vec<(f64, f64)> {
        let start = Instant::now();
        let playing = [Region {
            interval,
            ..region(1, 10.0, true, true)
        }];
        let mut frames = Frames::default();
        let mut taken = 0;
        let mut shown = Vec::new();
        let mut t = 0.0;
        while t < until {
            t += 0.001;
            if busy.is_some_and(|(from, to)| (from..to).contains(&t)) {
                continue;
            }
            // A slow tab looks only every 66 ms until `coarse`.
            if t < coarse && !((t * 1000.0).round() as u64).is_multiple_of(66) {
                continue;
            }
            let now = start + Duration::from_secs_f64(t);
            if !frames.plan(&playing, now).due {
                continue;
            }
            let ready = paints.iter().take_while(|(at, _)| *at <= t).count();
            if ready <= taken {
                continue;
            }
            taken = ready;
            let mut paint = frame(0.0);
            paint.meta.timestamp = Some(1000.0 + paints[ready - 1].1);
            let (cut, _) = frames.cut(&playing, Some(&paint), now);
            if !cut.is_empty() {
                shown.push((t, paints[ready - 1].1));
            }
        }
        shown
    }

    /// The gaps between the frames cut after `after` seconds, in
    /// milliseconds.
    fn gaps(shown: &[(f64, f64)], after: f64) -> Vec<f64> {
        let times: Vec<f64> = shown
            .iter()
            .filter(|(t, _)| *t >= after)
            .map(|(t, _)| *t)
            .collect();
        times.windows(2).map(|w| (w[1] - w[0]) * 1000.0).collect()
    }

    fn stdev(xs: &[f64]) -> f64 {
        let mean = xs.iter().sum::<f64>() / xs.len() as f64;
        (xs.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / xs.len() as f64).sqrt()
    }

    /// A source of `fps` frames a second for `seconds`, each painted a
    /// millisecond or few after its time, and the page's own paints (its
    /// player's clock) about four times a second, half way between two of
    /// the source's frames.
    fn source(fps: f64, seconds: f64) -> Vec<(f64, f64)> {
        let mut paints: Vec<(f64, f64)> = (0..(fps * seconds) as usize)
            .map(|k| {
                let ts = k as f64 / fps;
                (ts + 0.001 * ((k * 7) % 4) as f64, ts)
            })
            .collect();
        let every = (fps / 4.0).round() as usize;
        paints.extend((0..(seconds * 4.0) as usize).map(|j| {
            let ts = ((j * every) as f64 + 0.5) / fps;
            (ts + 0.001, ts)
        }));
        paints.sort_by(|a, b| a.0.total_cmp(&b.0));
        paints
    }

    #[test]
    fn a_24_fps_source_is_shown_at_even_intervals() {
        let shown = run_source(&source(24.0, 4.0), None, None, 0.0, 4.0);
        let gaps = gaps(&shown, 0.5);
        let mean = gaps.iter().sum::<f64>() / gaps.len() as f64;
        assert!((mean - 1000.0 / 24.0).abs() < 1.0, "{mean}: {gaps:?}");
        assert!(stdev(&gaps) < 2.0, "{}: {gaps:?}", stdev(&gaps));
    }

    #[test]
    fn frames_do_not_bunch_after_a_stall() {
        let shown = run_source(&source(30.0, 3.0), None, Some((1.010, 1.210)), 0.0, 3.0);
        let after: Vec<f64> = gaps(&shown, 1.0);
        assert!(after.iter().any(|g| *g >= 190.0), "no stall: {after:?}");
        assert!(after.iter().all(|g| *g >= 30.0), "{after:?}");
        assert!(shown.iter().filter(|(t, _)| *t > 1.3).count() > 40);
    }

    #[test]
    fn a_tab_slow_to_take_frames_does_not_learn_a_slower_source() {
        // Busy for two seconds, the tab takes a 30 fps source's frames 66 ms
        // apart; once it is free, it takes all thirty again.
        let shown = run_source(&source(30.0, 4.0), None, None, 2.0, 4.0);
        let after: Vec<f64> = gaps(&shown, 2.5);
        let mean = after.iter().sum::<f64>() / after.len() as f64;
        assert!((mean - 1000.0 / 30.0).abs() < 2.0, "{mean}: {after:?}");
    }

    #[test]
    fn a_slower_pace_shows_every_other_source_frame_evenly() {
        // The pacing takes twenty a second of a 30 fps source: fifteen are
        // shown, two source frames apart each, not a mix of one and two.
        // A paint of the page shows the source's frame of its time.
        let paced = Some(Duration::from_millis(50));
        let shown = run_source(&source(30.0, 4.0), paced, None, 0.0, 4.0);
        let steps: Vec<i64> = shown
            .iter()
            .filter(|(t, _)| *t >= 0.5)
            .map(|(_, ts)| (ts * 30.0 + 1e-6).floor() as i64)
            .collect::<Vec<_>>()
            .windows(2)
            .map(|w| w[1] - w[0])
            .collect();
        assert!(steps.len() > 40, "{steps:?}");
        assert!(steps.iter().all(|s| *s == 2), "{steps:?}");
    }

    #[test]
    fn frames_go_on_at_one_even_rate_when_the_encoder_is_slower_than_the_source() {
        // A frame costs the encoder 45 ms; the source is 30 fps. The tab
        // takes them at a rate the encoder keeps up with: each is encoded,
        // none waits to be replaced, and each is two source frames on.
        let cost = Duration::from_millis(45);
        let every = take_every(MIN_INTERVAL, Some(cost));
        let shown = run_source(&source(30.0, 4.0), Some(every), None, 0.0, 4.0);
        // The encoder's queue: a frame that comes while one encodes waits,
        // and a newer one takes its place.
        let (mut busy, mut waiting, mut dropped, mut encoded) = (0.0, None, 0, Vec::new());
        for &(t, ts) in shown.iter().filter(|(t, _)| *t >= 0.5) {
            while let Some(w) = waiting.filter(|_| busy <= t) {
                encoded.push(w);
                busy = busy.max(t - 0.001) + cost.as_secs_f64();
                waiting = None;
            }
            if busy <= t {
                encoded.push(ts);
                busy = t + cost.as_secs_f64();
            } else {
                dropped += usize::from(waiting.is_some());
                waiting = Some(ts);
            }
        }
        assert_eq!(dropped, 0);
        let steps: Vec<i64> = encoded
            .windows(2)
            .map(|w| ((w[1] * 30.0 + 1e-6).floor() - (w[0] * 30.0 + 1e-6).floor()) as i64)
            .collect();
        assert!(steps.len() > 30, "{steps:?}");
        assert!(steps.iter().all(|s| *s == 2), "{steps:?}");
    }

    #[test]
    fn the_screencast_shows_only_the_region_when_one_plays_wholly_in_view() {
        let view = Some(Rect::new(0.0, 0.0, 960.0, 648.0));
        let one = [region(1, 10.0, true, true), region(2, 100.0, false, true)];
        assert_eq!(
            screencast_area(&one, view),
            Some(Rect::new(10.0, 10.0, 40.0, 20.0))
        );
        // Nothing plays, or it plays off screen.
        assert_eq!(screencast_area(&[region(1, 10.0, false, true)], view), None);
        assert_eq!(screencast_area(&[region(1, 10.0, true, false)], view), None);
        // Two play: the viewport's frame cuts both.
        let two = [region(1, 10.0, true, true), region(2, 100.0, true, true)];
        assert_eq!(screencast_area(&two, view), None);
        // Partly out of Chrome's viewport, below it or beside it.
        assert_eq!(screencast_area(&[region(1, 640.0, true, true)], view), None);
        let beside = Some(Rect::new(0.0, 0.0, 30.0, 648.0));
        assert_eq!(screencast_area(&one, beside), None);
        // Wholly in a view scrolled down to it; not known, the viewport.
        let scrolled = Some(Rect::new(0.0, 600.0, 960.0, 648.0));
        assert!(screencast_area(&[region(1, 640.0, true, true)], scrolled).is_some());
        assert_eq!(screencast_area(&one, None), None);
    }

    #[test]
    fn restricted_video_fallback_keeps_advancing_without_unavailable_codecs() {
        let formats = PixelFormats::cells().with(Pixels::Kitty);
        let mut pacing = Pacing::with_formats(ByteBudget::new(66_667), Pixels::Kitty, formats);
        let start = Instant::now();
        let mut last = None;
        for seq in 1..=5 {
            let frame = VideoFrame {
                node: 1,
                seq,
                pixels: Rgb::new(2, 2, vec![seq as u8; 12]).unwrap(),
            };
            let picture = pacing
                .offer(&frame, 40, 10, start + Duration::from_secs(seq), |_| 0)
                .unwrap();
            assert_eq!(pacing.pixels(1), Pixels::Cells);
            assert_eq!(
                picture
                    .image()
                    .as_dynamic_image()
                    .to_rgb8()
                    .get_pixel(0, 0)
                    .0,
                [seq as u8; 3]
            );
            assert_ne!(last, Some(picture.version()));
            last = Some(picture.version());
        }
    }

    #[test]
    fn a_moving_region_whose_frames_stop_is_said_to_stall() {
        let mut pacing = Pacing::new(ByteBudget::new(10_000_000), Pixels::Cells);
        let start = Instant::now();
        let frame = VideoFrame {
            node: 1,
            seq: 1,
            pixels: Rgb::new(2, 2, vec![9; 12]).unwrap(),
        };
        pacing.offer(&frame, 4, 2, start, |_| 0);
        assert!(!pacing.stalled(1, start + Duration::from_secs(1)));
        assert!(pacing.stalled(1, start + STALLED));
        // Stopped (paused, off screen): a still picture is not a stall.
        pacing.still(1);
        assert!(!pacing.stalled(1, start + STALLED));
        assert!(!pacing.stalled(2, start + STALLED));
    }

    #[test]
    fn bound_encoder_prepares_the_exact_public_view_resource() {
        let policy = rich_intuituive::ImagePresentation::new(
            Pixels::Kitty,
            rich_intuituive::KittyFeatures::default()
                .unicode_placeholders(true)
                .native_animation(false),
            PixelFormats::cells().with(Pixels::Kitty),
        );
        let (send, receive) = std::sync::mpsc::channel();
        let encoder = Encoder::spawn_with_presentation(policy, move |job| {
            send.send(job).unwrap();
        });
        let picture = Picture::from_rgba(2, 2, vec![255; 16]).unwrap();
        let id = picture.id();
        let cell = rich_art::graphics::CellPixels::new(10, 20);
        encoder.encode_with_metrics(
            Job {
                node: 1,
                picture,
                pixels: Pixels::Kitty,
                cols: 2,
                rows: 2,
            },
            Some((10, 20)),
        );
        let job = receive.recv_timeout(Duration::from_secs(5)).unwrap();
        let view = crate::pictures::view(Pixels::Kitty);
        assert!(
            job.picture
                .is_prepared_with_context(view, 2, 2, policy.encoding(cell))
        );
        let resource = job.picture.kitty_resource(view, 2, 2, true).unwrap();
        assert_ne!(resource.id(), id);
        let console = rich::Console::builder()
            .width(2)
            .color_system(Some(rich::ColorSystem::Truecolor))
            .build();
        let lines = job.picture.lines_with_metrics(&console, view, 2, 2, cell);
        assert_eq!(
            lines[0][0].style.as_ref().unwrap().color(),
            rich_art::kitty::id_color(resource.id(), true).as_ref()
        );
        let before = rich_art::picture::picture_bytes(id);
        let mut segments = Vec::new();
        for line in lines {
            segments.extend(line);
            segments.push(rich::Segment::line());
        }
        let source = policy.graphics();
        let placed = source.placements_with_metrics(
            &rich_ext::frame::Frame::from_segments(&segments),
            Some((10, 20)),
        );
        assert_eq!(placed.len(), 1);
        assert!(
            job.picture
                .is_prepared_with_context(view, 2, 2, policy.encoding(cell))
        );
        assert_eq!(rich_art::picture::picture_bytes(id), before);
        let output = placed[0].graphic.draw(0);
        assert!(output.contains(&format!("i={},", resource.id())));
        assert_eq!(
            rich_art::picture::picture_bytes(id) - before,
            output.len() as u64
        );
    }

    #[test]
    fn video_budget_uses_selected_metrics_before_the_first_write() {
        let mut pacing = Pacing::new(ByteBudget::new(10_000_000), Pixels::Kitty);
        let cell = rich_art::graphics::CellPixels::new(12, 24);
        pacing.set_cell_pixels(cell);
        let frame = VideoFrame {
            node: 1,
            seq: 1,
            pixels: Rgb::new(4, 4, vec![255; 48]).unwrap(),
        };
        let picture = pacing.offer(&frame, 4, 3, Instant::now(), |_| 0).unwrap();
        assert_eq!(
            pacing.regions[&1].pacer.bytes_per_frame() as u64,
            Pacer::estimate_with_metrics(Pixels::Kitty, 4, 3, cell)
        );
        let view = crate::pictures::view(Pixels::Kitty);
        assert!(picture.prepare_with_metrics(view, 4, 3, cell));
        let tag = rich_art::picture::PictureTag::new(
            picture.id(),
            picture.version(),
            4,
            3,
            0,
            Pixels::Kitty,
        )
        .fit(view.fit)
        .anchor(view.anchor);
        let bytes = picture
            .encode_tag_with_metrics(&tag, 0, 3, cell)
            .unwrap()
            .len() as u64;
        let pacer = &mut pacing.regions.get_mut(&1).unwrap().pacer;
        pacer.sent(Instant::now(), Some(bytes));
        assert_eq!(pacer.bytes_per_frame() as u64, bytes);
        assert!(picture.is_prepared_with_metrics(view, 4, 3, cell));
    }

    #[test]
    fn the_screencast_runs_only_while_a_region_plays_on_screen() {
        let mut frames = Frames::default();
        let now = Instant::now();
        let paused = [region(1, 10.0, false, true)];
        assert_eq!(frames.plan(&paused, now).screencast, None);
        let off_screen = [region(1, 10.0, true, false)];
        assert_eq!(frames.plan(&off_screen, now).screencast, None);
        let playing = [region(1, 10.0, true, true)];
        let plan = frames.plan(&playing, now);
        assert_eq!(plan.screencast, Some(true));
        assert!(plan.due);
        // Again: already on.
        assert_eq!(frames.plan(&playing, now).screencast, None);
        frames.cut(&playing, Some(&frame(0.0)), now);
        // Paused: off, and the region is still again.
        let plan = frames.plan(&paused, now);
        assert_eq!(plan.screencast, Some(false));
        assert_eq!(plan.stopped, vec![1]);
    }

    #[test]
    fn regions_are_cut_at_most_thirty_times_a_second() {
        let mut frames = Frames::default();
        let start = Instant::now();
        let playing = [region(1, 10.0, true, true)];
        let mut count = 0;
        // Offered a frame every 5 ms for two seconds.
        for tick in 0..400 {
            let now = start + Duration::from_millis(tick * 5);
            let (cut, missing) = frames.cut(&playing, Some(&frame(0.0)), now);
            assert!(missing.is_empty());
            count += cut.len();
        }
        assert!((59..=61).contains(&count), "{count}");
        // The pacing asks for two a second: four in 1.9 seconds (the fifth
        // is due at two, an eighth of a frame early at most).
        let mut frames = Frames::default();
        let slow = [Region {
            interval: Some(Duration::from_millis(500)),
            ..playing[0]
        }];
        let count: usize = (0..190)
            .map(|tick| {
                let now = start + Duration::from_millis(tick * 10);
                frames.cut(&slow, Some(&frame(0.0)), now).0.len()
            })
            .sum();
        assert_eq!(count, 4);
    }

    #[test]
    fn the_next_frame_is_due_on_its_slot() {
        let mut frames = Frames::default();
        let start = Instant::now();
        let playing = [region(1, 10.0, true, true)];
        let paused = [region(1, 10.0, false, true)];
        // Nothing moves: no wake. A new region is due at once.
        assert_eq!(frames.next_due(&paused, start), None);
        assert_eq!(frames.next_due(&playing, start), Some(Duration::ZERO));
        frames.cut(&playing, Some(&frame(0.0)), start);
        // Then a frame's time on, give or take an eighth of one.
        let wait = frames.next_due(&playing, start).unwrap();
        assert!(
            wait <= MIN_INTERVAL && wait >= MIN_INTERVAL * 7 / 8,
            "{wait:?}"
        );
        // Taken a little late, the next keeps to the slot: no drift.
        let late = start + MIN_INTERVAL + Duration::from_millis(3);
        assert_eq!(frames.cut(&playing, Some(&frame(0.0)), late).0.len(), 1);
        let wait = frames.next_due(&playing, late).unwrap();
        assert!(wait < MIN_INTERVAL - Duration::from_millis(2), "{wait:?}");
    }

    #[test]
    fn a_region_the_frame_does_not_hold_is_captured_on_its_own() {
        let mut frames = Frames::default();
        let now = Instant::now();
        let regions = [region(1, 10.0, true, true), region(2, 500.0, true, true)];
        let (cut, missing) = frames.cut(&regions, Some(&frame(0.0)), now);
        assert_eq!(cut.len(), 1);
        assert_eq!((cut[0].node, cut[0].seq), (1, 1));
        assert_eq!((cut[0].pixels.width(), cut[0].pixels.height()), (40, 20));
        assert_eq!(missing.len(), 1);
        assert_eq!(missing[0].node, 2);
        // Scrolled so it is half out: captured too, not cut short.
        let mut frames = Frames::default();
        let (cut, missing) = frames.cut(&regions[..1], Some(&frame(20.0)), now);
        assert!(cut.is_empty());
        assert_eq!(missing.len(), 1);
    }

    #[test]
    fn encoder_prepares_at_the_measured_cell_size() {
        let (send, done) = std::sync::mpsc::channel();
        let encoder = Encoder::spawn(move |job| drop(send.send(job)));
        let picture = Picture::from_rgba(8, 8, vec![255; 8 * 8 * 4]).unwrap();
        let view = crate::pictures::view(Pixels::Kitty);
        encoder.encode_with_metrics(
            Job {
                node: 1,
                picture: picture.clone(),
                pixels: Pixels::Kitty,
                cols: 4,
                rows: 2,
            },
            Some((10, 20)),
        );
        done.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(picture.is_prepared_with_metrics(
            view,
            4,
            2,
            rich_art::graphics::CellPixels::new(10, 20)
        ));
    }

    #[test]
    fn the_encoder_makes_the_escape_ahead_and_keeps_the_newest_waiting() {
        let (send, done) = std::sync::mpsc::channel();
        let encoder = Encoder::spawn(move |job| drop(send.send(job)));
        let first = Picture::from_rgba(8, 8, vec![9; 8 * 8 * 4]).unwrap();
        let job = |picture: &Picture| Job {
            node: 1,
            picture: picture.clone(),
            pixels: Pixels::Sixel,
            cols: 4,
            rows: 2,
        };
        encoder.encode(job(&first));
        let made = done.recv_timeout(Duration::from_secs(10)).unwrap();
        assert_eq!(made.picture, first);
        // Made with the region's view: what the painter asks for is it.
        let tag =
            rich_art::picture::PictureTag::new(first.id(), first.version(), 4, 2, 0, Pixels::Sixel)
                .fit(Some(rich_art::ImageFit::Cover))
                .anchor(rich_art::ImageAnchor::Center);
        assert!(first.encode_tag(&tag, 0, 2).is_some());
        // Frames of one region queued faster than they encode: the
        // newest reaches `done`, and the last one handed back is it.
        let frames: Vec<Picture> = (0..20u8)
            .scan(first.clone(), |last, k| {
                *last = last.next_rgba(8, 8, vec![k; 8 * 8 * 4])?;
                Some(last.clone())
            })
            .collect();
        for frame in &frames {
            encoder.encode(job(frame));
        }
        let mut last = None;
        while let Ok(job) = done.recv_timeout(Duration::from_millis(500)) {
            last = Some(job.picture);
        }
        assert_eq!(last.as_ref(), frames.last());
    }

    #[test]
    fn a_region_that_moves_again_goes_on_numbering() {
        let mut frames = Frames::default();
        let now = Instant::now();
        let playing = [region(1, 10.0, true, true)];
        let paused = [region(1, 10.0, false, true)];
        let mut last = 0;
        for _ in 0..3 {
            frames.plan(&playing, now);
            let (cut, _) = frames.cut(&playing, Some(&frame(0.0)), now);
            last = cut[0].seq;
            frames.plan(&paused, now);
        }
        // Paused and played again: the numbers go on, so the painter side,
        // which keeps the last it drew, takes the next frame.
        frames.plan(&playing, now);
        let (cut, _) = frames.cut(&playing, Some(&frame(0.0)), now);
        assert!(cut[0].seq > last, "{} after {last}", cut[0].seq);
    }
}
