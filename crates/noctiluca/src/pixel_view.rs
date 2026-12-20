//! The pixel view (#818): the page as Chrome paints it, pixel for pixel,
//! with the page model under it, so it is used as the text views are: the
//! default view where the terminal has a graphics protocol (`--pixels`,
//! `view = "pixels"`, or the `view.pixels` action elsewhere). The
//! projection stays one key away, and is the default where there are no
//! graphics: it works in every terminal, and a screen reader can read it.
//!
//! **Pixels.** Frames come from Chrome's screencast (`Page.startScreencast`,
//! the one the video regions use), at full scale while the view shows
//! ([`Command::Pixels`]). With Kitty graphics each is cut into tiles one
//! cell row high, kept by the document row they show (rs-rich-art's
//! [`ScrollTiler`]): the view scrolls by whole rows, so a scroll sends the
//! terminal only the rows that came into view, and every row still in
//! view keeps its picture. With Sixel or iTerm2's inline images, which
//! cannot move a picture already drawn, a frame is cut into tiles of
//! 8 x 4 cells ([`Tiler`]) and the tiles whose pixels changed are drawn
//! again. A frame the byte budget has no room for waits: the newest one
//! waiting is shown as soon as the budget lets it through, so the view
//! never rests on a stale frame.
//!
//! **The model underneath.** The page is still read, and its boxes are in
//! the document's pixels, as the frame is. So Noctiluca's own keys work
//! on the pixels: link hints are labels over the page where each control
//! is drawn; find scrolls to a match and labels it; a drag selects the
//! text of the boxes it crosses and copies it; a text field picked by a
//! hint or a click takes the keyboard until Esc ([`Browser::page_keys`]);
//! the status row says what has the focus. A click and the wheel go to
//! the page at their exact point ([`Command::Point`], to the pixel where
//! the terminal reports pixels).

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Instant;

use rich::Style;
use rich::cells::cell_len;
use rich::segment::Segment;
use rich_art::Raster;
use rich_art::graphics::CellPixels;
use rich_art::picture::{ByteBudget, Pacer, Pixels};
use rich_art::tiles::{ScrollTiler, Tile, Tiler};
use rich_intuituive::interact::{Button, Key, KeyCode, MouseKind};
use rich_intuituive::prelude::*;
use rich_intuituive::{ImageFit, ImageView};

use crate::app::{Browser, CHROME_ROWS, byte_budget};
use crate::cdp::CELL;
use crate::engine::Rect;
use crate::model::Page;
use crate::tab::Command;

/// Why the pixel view cannot show.
pub const NEEDS_GRAPHICS: &str = "The pixel view needs a graphics protocol (Kitty with Unicode \
     placeholders, iTerm2's inline images or Sixel): showing the projection. \
     --images kitty|iterm2|sixel asserts one.";

/// How wide a row tile is, in cells: a change in a row (a caret, a
/// video) sends only the tiles it touches.
const ROW_TILE_COLS: usize = 16;

/// How long frames taken between two rows wait for one on a row.
const BETWEEN_ROWS: std::time::Duration = std::time::Duration::from_millis(120);

/// How many rows a line scroll moves the view.
pub const LINE_ROWS: i64 = 3;

/// What the pixel view has sent, for the status bar and tests.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScreenStats {
    /// Source frames accepted by the tiler (not native displayed frames).
    pub frames: u64,
    /// Frames replaced while they waited: the byte budget had no room for
    /// them when they came, and a newer one came before it had. The
    /// newest one waiting is always shown.
    pub dropped: u64,
    /// Tiles sent, over every frame shown.
    pub tiles: u64,
    /// What the tiles sent were estimated to cost.
    pub bytes: u64,
}

/// The pixel view's state: its tilers, the pace frames keep within the
/// byte budget, the frame waiting for room, and what was sent.
#[derive(Debug)]
pub struct Screen {
    rows: ScrollTiler,
    grid: Tiler,
    pacer: Pacer,
    waiting: Option<Arc<rich_embed::ScreencastFrame>>,
    /// Since when the frames that came are between two rows.
    between: Option<Instant>,
    tiles: Vec<Tile>,
    /// What the tiles cost so far.
    pub stats: ScreenStats,
}

impl Default for Screen {
    fn default() -> Screen {
        Screen::new()
    }
}

/// How a frame is cut: for which protocol, into how many cells of what
/// size, and where the document is scrolled.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cut {
    /// The protocol the tiles are sent through.
    pub pixels: Pixels,
    /// The view's cells across.
    pub cols: usize,
    /// The view's cells down.
    pub rows: usize,
    /// The terminal's cell size in pixels.
    pub cell: CellPixels,
    /// How far down the document the frame was taken, in CSS pixels.
    pub scroll_y: f64,
}

impl Cut {
    /// The document row the frame's first row shows, and how many CSS
    /// pixels of it are scrolled off.
    fn row(&self) -> (i64, u32) {
        let height = f64::from(CELL.1);
        let y = self.scroll_y.max(0.0);
        let top = (y / height).floor();
        (top as i64, (y - top * height).round() as u32)
    }
}

impl Screen {
    /// A screen with nothing sent yet.
    pub fn new() -> Screen {
        Screen {
            rows: ScrollTiler::new(ROW_TILE_COLS),
            grid: Tiler::default(),
            pacer: Pacer::new(Pixels::Kitty, 1, 1),
            waiting: None,
            between: None,
            tiles: Vec::new(),
            stats: ScreenStats::default(),
        }
    }

    /// Take `frame`, cut as `cut` says, at `now`: how many tiles changed,
    /// or `None` when the budget has no room for a frame now (the tiles
    /// shown stay as they are).
    pub fn take(
        &mut self,
        frame: &Raster,
        cut: Cut,
        budget: &ByteBudget,
        now: Instant,
    ) -> Option<usize> {
        if !self.accept(cut, budget, now) {
            return None;
        }
        Some(self.update_tiles(frame, cut, now))
    }

    fn accept(&mut self, cut: Cut, budget: &ByteBudget, now: Instant) -> bool {
        self.pacer.resize(cut.cols, cut.rows);
        self.pacer.due(now, budget, 1.0)
    }

    fn update_tiles(&mut self, frame: &Raster, cut: Cut, now: Instant) -> usize {
        let (changed, bytes) = if cut.pixels == Pixels::Kitty {
            let (top, phase) = cut.row();
            let changed = self
                .rows
                .update(frame, cut.cols, cut.rows, cut.cell, top, phase);
            let bytes = self.rows.estimate(&changed, Pixels::Kitty, cut.cell);
            self.tiles = self.rows.tiles().to_vec();
            (changed.len(), bytes)
        } else {
            let changed = self.grid.update(frame, cut.cols, cut.rows);
            let bytes = self.grid.estimate(&changed, cut.pixels);
            self.tiles = self.grid.tiles().to_vec();
            (changed.len(), bytes)
        };
        self.pacer.sent(now, Some(bytes.max(1)));
        self.stats.frames += 1;
        self.stats.tiles += changed as u64;
        self.stats.bytes += bytes;
        changed
    }

    fn take_lazy(
        &mut self,
        cut: Cut,
        budget: &ByteBudget,
        now: Instant,
        convert: impl FnOnce() -> Option<Raster>,
    ) -> Option<usize> {
        if !self.accept(cut, budget, now) {
            return None;
        }
        let frame = convert()?;
        Some(self.update_tiles(&frame, cut, now))
    }

    /// The tiles, as shown.
    pub fn tiles(&self) -> Vec<Tile> {
        self.tiles.clone()
    }
}

/// A screencast frame's pixels as RGBA.
pub fn rgba(frame: &rich_embed::ScreencastFrame) -> Option<Raster> {
    let pixels = &frame.pixels;
    let size = (pixels.width() as usize)
        .checked_mul(pixels.height() as usize)?
        .checked_mul(3)?;
    let rgb = pixels.rgb().get(..size)?;
    let rgba = rgb
        .as_chunks::<3>()
        .0
        .iter()
        .flat_map(|&[r, g, b]| [r, g, b, u8::MAX])
        .collect();
    Raster::from_rgba(pixels.width(), pixels.height(), rgba)
}

/// The point of the viewport, in CSS pixels, at fractional cell `column`,
/// `row` of the view: Chrome lays the page out at [`CELL`] pixels a cell.
pub fn point(column: f32, row: f32) -> (f64, f64) {
    (
        f64::from(column.max(0.0)) * CELL.0 as f64,
        f64::from(row.max(0.0)) * CELL.1 as f64,
    )
}

/// Whether a key goes to the page while the page has the keyboard
/// ([`Browser::page_keys`]): all but those with Ctrl or Alt, and the F
/// keys, which stay Noctiluca's (to leave the view, the F1 list,
/// quitting). Esc goes to the page too, and gives the keyboard back.
pub fn passes(key: Key) -> bool {
    !key.modifiers.ctrl && !key.modifiers.alt && !matches!(key.code, KeyCode::F(_))
}

/// Whether the pixel view can show: a graphics protocol.
pub fn available(b: Browser) -> bool {
    b.pixels.get_untracked() != Pixels::Cells
}

/// Whether the pixel view is the first view where nothing says which:
/// where a scroll costs only the rows that came into view (Kitty's
/// placeholders). With Sixel or iTerm2's inline images every scroll draws
/// the whole page again, so there the projection stays the first view and
/// the pixel view is one key away.
pub fn is_default(pixels: Pixels) -> bool {
    pixels == Pixels::Kitty
}

/// Discard the last document or view's tiles and restart pacing.
pub(crate) fn invalidate(b: Browser) {
    let screen = b.screen.get_untracked();
    *screen.borrow_mut() = Screen::new();
    b.screen_tiles.set(Vec::new());
    b.screen_stats.set(ScreenStats::default());
    b.selection.set(None);
}

/// The terminal's cell size, as the tiles are cut for it: what it
/// reported, else the conventional guess.
fn cell_pixels() -> CellPixels {
    rich_intuituive::cell_pixels()
        .get_untracked()
        .map(|(w, h)| CellPixels::new(w.into(), h.into()))
        .unwrap_or_default()
}

/// A screencast frame for the pixel view: cut into tiles and shown, if
/// the view shows and the budget lets it through; else it waits
/// ([`retry`]).
pub fn frame(b: Browser, frame: &Arc<rich_embed::ScreencastFrame>) {
    if b.view.get_untracked() != crate::config::View::Pixels {
        return;
    }
    let (cols, rows) = b.viewport.get_untracked();
    let rows = rows.saturating_sub(CHROME_ROWS);
    // A frame can already be in the producer/UI queue when the view resizes.
    // Known source dimensions must match the new pixel-coordinate viewport;
    // legacy engines with unknown metadata retain their existing behavior.
    let expected = (
        u32::from(cols.max(20)) * CELL.0,
        u32::from(rows.max(5)) * CELL.1,
    );
    if (frame.meta.device_width > 0.0 && frame.meta.device_width != f64::from(expected.0))
        || (frame.meta.device_height > 0.0 && frame.meta.device_height != f64::from(expected.1))
    {
        return;
    }
    let cut = Cut {
        pixels: b.pixels.get_untracked(),
        cols: cols.into(),
        rows: rows.into(),
        cell: cell_pixels(),
        scroll_y: frame.meta.scroll_y,
    };
    let budget = byte_budget(b);
    let screen = b.screen.get_untracked();
    let mut screen = screen.borrow_mut();
    // A frame between two rows (the page animating its own scroll) shares
    // no row with what is shown: it waits a moment, so a run of them is
    // one frame drawn, not each one whole.
    let now = Instant::now();
    if cut.pixels == Pixels::Kitty && cut.row().1 != 0 && !screen.tiles.is_empty() {
        match screen.between {
            Some(since) if now.duration_since(since) >= BETWEEN_ROWS => {}
            Some(_) => {
                screen.waiting = Some(frame.clone());
                return;
            }
            None => {
                screen.between = Some(now);
                screen.waiting = Some(frame.clone());
                return;
            }
        }
    }
    screen.between = None;
    let began = crate::trace::start();
    let taken = screen.take_lazy(cut, &budget, Instant::now(), || rgba(frame));
    if crate::trace::on() {
        crate::trace::event(
            "pixel_frame",
            serde_json::json!({
                "scroll_y": frame.meta.scroll_y,
                "changed": taken,
                "tiles": screen.tiles.len(),
                "ms": crate::trace::ms(began),
            }),
        );
    }
    if taken.is_some() {
        screen.waiting = None;
        b.screen_tiles.set(screen.tiles());
        if b.screen_at.get_untracked() != frame.meta.scroll_y {
            b.screen_at.set(frame.meta.scroll_y);
        }
    } else {
        if screen.waiting.is_some() {
            screen.stats.dropped += 1;
        }
        screen.waiting = Some(frame.clone());
    }
    b.screen_stats.set(screen.stats);
}

/// Show the frame that waited for the byte budget, if it has room now.
/// The app calls it on a short tick while the view shows.
pub(crate) fn retry(b: Browser) {
    let waiting = b.screen.with_untracked(|s| s.borrow_mut().waiting.take());
    if let Some(waiting) = waiting {
        frame(b, &waiting);
    }
}

/// The view's height in CSS pixels.
fn view_height(b: Browser) -> f64 {
    let rows = b.viewport.get_untracked().1.saturating_sub(CHROME_ROWS);
    f64::from(rows) * f64::from(CELL.1)
}

/// Scroll the page so `y` CSS pixels are above the view, on a whole row
/// (`f64::MAX`: its bottom). One scroll is under way at a time: keys held
/// down move the target, and the next scroll goes to where it is by then,
/// so the view never lags behind a queue.
pub fn scroll_to(b: Browser, y: f64) {
    let height = f64::from(CELL.1);
    let y = if y == f64::MAX {
        y
    } else {
        (y.max(0.0) / height).round() * height
    };
    b.pixel_target.set(Some(y));
    if !b.pixel_scrolling.get_untracked() {
        send_scroll(b);
    }
}

fn send_scroll(b: Browser) {
    let Some(y) = b.pixel_target.get_untracked() else {
        return;
    };
    b.pixel_target.set(None);
    b.pixel_scrolling.set(true);
    if y != f64::MAX {
        b.chrome_y.set(y);
    }
    let id = b.send(Command::Scroll(y));
    b.after(id, move |_, _| {
        b.pixel_scrolling.set(false);
        send_scroll(b);
    });
}

/// Scroll the view by `rows` cell rows (up when negative).
pub fn scroll_by(b: Browser, rows: i64) {
    let from = b
        .pixel_target
        .get_untracked()
        .filter(|y| *y != f64::MAX)
        .unwrap_or_else(|| b.chrome_y.get_untracked());
    scroll_to(b, from + rows as f64 * f64::from(CELL.1));
}

/// A drag over the page: where it began and where it is, in the
/// document's CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Selection {
    /// Where the button went down.
    pub from: (f64, f64),
    /// Where the pointer is.
    pub to: (f64, f64),
    /// Whether the pointer moved off the cell it went down on.
    pub moved: bool,
}

impl Selection {
    fn rect(&self) -> Rect {
        let (x0, x1) = (self.from.0.min(self.to.0), self.from.0.max(self.to.0));
        let (y0, y1) = (self.from.1.min(self.to.1), self.from.1.max(self.to.1));
        Rect::new(x0, y0, (x1 - x0).max(1.0), (y1 - y0).max(1.0))
    }
}

fn crosses(a: &Rect, b: &Rect) -> bool {
    a.x < b.right() && b.x < a.right() && a.y < b.bottom() && b.y < a.bottom()
}

fn reading_order(a: &(Rect, String), b: &(Rect, String)) -> std::cmp::Ordering {
    (a.0.y, a.0.x)
        .partial_cmp(&(b.0.y, b.0.x))
        .unwrap_or(std::cmp::Ordering::Equal)
}

/// The blocks of `page` a selection crosses, in reading order: each
/// one's box and text.
pub fn selected(page: &Page, selection: &Selection) -> Vec<(Rect, String)> {
    let area = selection.rect();
    let mut found: Vec<(Rect, String)> = page
        .blocks
        .iter()
        .filter(|block| !block.stack.covered && !block.rect.is_empty())
        .filter(|block| crosses(&block.rect, &area))
        .map(|block| (block.rect, block.text()))
        .filter(|(_, text)| !text.trim().is_empty())
        .collect();
    found.sort_by(reading_order);
    found
}

/// The text a selection copies: its blocks' text, one a line.
pub fn selected_text(page: &Page, selection: &Selection) -> String {
    selected(page, selection)
        .into_iter()
        .map(|(_, text)| text.trim().to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Find's matches in the page: each block whose text holds `query`
/// (whatever its case), top to bottom, with the text from the match on.
pub fn matches(page: &Page, query: &str) -> Vec<(Rect, String)> {
    let needle = query.to_lowercase();
    if needle.is_empty() {
        return Vec::new();
    }
    let mut found: Vec<(Rect, String)> = page
        .blocks
        .iter()
        .filter(|block| !block.stack.covered && !block.rect.is_empty())
        .filter_map(|block| {
            let text = block.text();
            let lower = text.to_lowercase();
            let at = lower.find(&needle)?;
            // The same place in the text as written, where lower-casing
            // kept its length; else the whole text.
            let from = if lower.len() == text.len() && text.is_char_boundary(at) {
                at
            } else {
                0
            };
            Some((block.rect, text[from..].trim().to_string()))
        })
        .collect();
    found.sort_by(reading_order);
    found
}

/// Go to find's next match (or the one before): scroll it into view,
/// three rows from the top, and say which it is.
pub fn find_step(b: Browser, forward: bool, cx: &mut Ctx) {
    let found = b.page.with_untracked(|p| {
        let query = b.find.get_untracked().unwrap_or_default();
        p.as_ref().map(|p| matches(p, &query)).unwrap_or_default()
    });
    if found.is_empty() {
        cx.toast("[yellow]No matches.[/]");
        return;
    }
    let at = b.find_at.get_untracked();
    let next = match (forward, at) {
        (true, usize::MAX) => 0,
        (true, at) => (at + 1) % found.len(),
        (false, usize::MAX) => found.len() - 1,
        (false, at) => (at % found.len() + found.len() - 1) % found.len(),
    };
    b.find_at.set(next);
    let y = found[next].0.y;
    let shown = b.screen_at.get_untracked();
    if y < shown + f64::from(CELL.1) || y > shown + view_height(b) - 2.0 * f64::from(CELL.1) {
        scroll_to(b, y - 3.0 * f64::from(CELL.1));
    }
    b.say(format!("match {} of {}", next + 1, found.len()));
}

/// Whether `rect` of the document is in a fixed or sticky box of `page`
/// that stays where it is on screen: such a box moved with the view since
/// the page was read.
fn pinned(page: &Page, rect: &Rect) -> bool {
    let (x, y) = (rect.x + rect.width / 2.0, rect.y + rect.height / 2.0);
    page.layers.iter().any(|layer| {
        matches!(
            layer.place,
            crate::model::Place::Pinned | crate::model::Place::Docked
        ) && x >= layer.rect.x
            && x < layer.rect.right()
            && y >= layer.rect.y
            && y < layer.rect.bottom()
    })
}

/// The cell of the view where `rect` of the document is drawn now (its
/// top left corner), when that is in the view of `cols` x `rows` cells
/// whose first row is `top` CSS pixels down the document.
pub fn cell_of(
    page: &Page,
    rect: &Rect,
    top: f64,
    cols: usize,
    rows: usize,
) -> Option<(usize, usize)> {
    // A pinned box is where it was on screen when the page was read.
    let above = if pinned(page, rect) {
        page.scroll_y
    } else {
        top
    };
    let column = (rect.x / f64::from(CELL.0)).floor();
    let row = ((rect.y - above) / f64::from(CELL.1)).floor();
    // A box whose top is just above the view is labelled on the first row.
    let row = if row < 0.0 && rect.bottom() - above > f64::from(CELL.1) / 2.0 {
        0.0
    } else {
        row
    };
    (column >= 0.0 && row >= 0.0 && (column as usize) < cols && (row as usize) < rows)
        .then_some((column as usize, row as usize))
}

/// One label drawn over the pixels: its row and first column, its text
/// and its style.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Label {
    /// The view's row.
    pub row: usize,
    /// The view's first column of it.
    pub column: usize,
    /// What it says.
    pub text: String,
    /// Its style.
    pub style: &'static str,
}

/// The style of a hint's label, as the projection draws it.
const HINT: &str = "bold rgb(20,20,20) on rgb(255,214,10)";
/// The part of a hint's label already typed.
const HINT_TYPED: &str = "bold rgb(150,120,0) on rgb(255,214,10)";
/// Find's match.
const FOUND: &str = "bold rgb(20,20,20) on rgb(255,160,40)";
/// Selected text.
const SELECTED: &str = "reverse";

/// What the labels are made from.
#[derive(Clone, Copy, Debug)]
pub struct Marks<'a> {
    /// The link hints under way.
    pub hints: Option<&'a crate::app::Hints>,
    /// Find's query and which match is current.
    pub find: Option<(&'a str, usize)>,
    /// The drag's selection.
    pub selection: Option<Selection>,
}

/// The labels over the pixels of `page`, in a view of `cols` x `rows`
/// cells whose first row is `top` CSS pixels down the document: the text
/// a drag has selected, find's match, and the link hints.
pub fn labels(page: &Page, marks: &Marks<'_>, top: f64, cols: usize, rows: usize) -> Vec<Label> {
    let mut out: Vec<Label> = Vec::new();
    if let Some(selection) = marks.selection.filter(|s| s.moved) {
        for (rect, text) in selected(page, &selection) {
            let Some((column, row)) = cell_of(page, &rect, top, cols, rows) else {
                continue;
            };
            let width = ((rect.width / f64::from(CELL.0)).ceil() as usize)
                .max(8)
                .min(cols.saturating_sub(column).max(1));
            let height = ((rect.height / f64::from(CELL.1)).ceil() as usize).max(1);
            let lines = wrap(text.trim(), width);
            let cut = lines.len() > height;
            for (k, mut line) in lines.into_iter().take(height).enumerate() {
                if row + k >= rows {
                    break;
                }
                if cut && k + 1 == height {
                    line = crate::clean::truncate(&format!("{line}…"), width);
                }
                let pad = width.saturating_sub(cell_len(&line));
                out.push(Label {
                    row: row + k,
                    column,
                    text: format!("{line}{}", " ".repeat(pad)),
                    style: SELECTED,
                });
            }
        }
    }
    if let Some((query, at)) = marks.find.filter(|(_, at)| *at != usize::MAX) {
        let found = matches(page, query);
        if let Some((rect, text)) = found.get(at % found.len().max(1))
            && let Some((column, row)) = cell_of(page, rect, top, cols, rows)
        {
            let room = cols.saturating_sub(column).max(1);
            let shown: String = text.chars().take(query.chars().count().max(1)).collect();
            out.push(Label {
                row,
                column,
                text: crate::clean::truncate(&shown, room),
                style: FOUND,
            });
        }
    }
    if let Some(hints) = marks.hints {
        // Two controls on one cell (an icon in a link in a card) would
        // hide each other's label: a later one moves right, then down.
        let mut taken: Vec<(usize, usize, usize)> = Vec::new();
        for (label, index) in &hints.labels {
            if !label.starts_with(&hints.typed) {
                continue;
            }
            let Some(control) = page.controls.get(*index) else {
                continue;
            };
            let Some((mut column, mut row)) = cell_of(page, &control.rect, top, cols, rows) else {
                continue;
            };
            let width = cell_len(label);
            column = column.min(cols.saturating_sub(width));
            let clash = |column: usize, row: usize, taken: &[(usize, usize, usize)]| {
                taken
                    .iter()
                    .any(|(r, c, w)| *r == row && column < c + w + 1 && *c < column + width + 1)
            };
            let mut tries = 0;
            while clash(column, row, &taken) && tries < 6 {
                if column + 2 * width + 1 < cols && tries % 2 == 0 {
                    column += width + 1;
                } else if row + 1 < rows {
                    row += 1;
                }
                tries += 1;
            }
            if clash(column, row, &taken) {
                continue;
            }
            taken.push((row, column, width));
            let typed = hints.typed.len().min(label.len());
            if typed > 0 {
                out.push(Label {
                    row,
                    column,
                    text: label[..typed].to_string(),
                    style: HINT_TYPED,
                });
            }
            out.push(Label {
                row,
                column: column + cell_len(&label[..typed]),
                text: label[typed..].to_string(),
                style: HINT,
            });
        }
    }
    out
}

/// `text` in lines of at most `width` cells, broken at spaces where it
/// can be.
fn wrap(text: &str, width: usize) -> Vec<String> {
    let width = width.max(1);
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let mut word = word.to_string();
            loop {
                let used = cell_len(&line);
                let space = usize::from(used > 0);
                if used + space + cell_len(&word) <= width {
                    if space == 1 {
                        line.push(' ');
                    }
                    line.push_str(&word);
                    break;
                }
                if used > 0 {
                    lines.push(std::mem::take(&mut line));
                    continue;
                }
                // A word wider than the line: cut it.
                let mut head = String::new();
                let mut rest = String::new();
                for c in word.chars() {
                    if rest.is_empty() && cell_len(&format!("{head}{c}")) <= width {
                        head.push(c);
                    } else {
                        rest.push(c);
                    }
                }
                if head.is_empty() {
                    break;
                }
                lines.push(head);
                if rest.is_empty() {
                    break;
                }
                word = rest;
            }
        }
        lines.push(line);
    }
    lines
}

/// `segments`' cells from `start`, `width` of them.
fn columns(segments: &[Segment], start: usize, width: usize) -> Vec<Segment> {
    let mut out = Vec::new();
    let mut at = 0usize;
    let end = start.saturating_add(width);
    for segment in segments {
        let next = at.saturating_add(segment.cell_length());
        if next > start && at < end {
            let (_, right) = segment.split_cells(start.saturating_sub(at));
            let (part, _) = right.split_cells(end.min(next).saturating_sub(start.max(at)));
            out.push(part);
        }
        at = next;
        if at >= end {
            break;
        }
    }
    out
}

/// Each tile's lines, by picture id, with what they were drawn for: the
/// version, the tile's cells, the cell size and the colours.
type Drawn = (
    u32,
    (usize, usize),
    Option<(u16, u16)>,
    Option<rich::ColorSystem>,
    Vec<Vec<Segment>>,
);

/// What the status row says of the pixel view, as markup: who has the
/// keyboard, and what a hint or a click last used.
pub fn status(b: Browser) -> String {
    let leave = b
        .keymap
        .with(|k| crate::actions::keys_label(k, "view.pixels"));
    if b.page_keys.get() {
        let what = b.pixel_focus.get().unwrap_or_else(|| "the page".into());
        return format!(
            "[bold black on green] page keys [/] {} has the keyboard · [dim]Esc gives it back[/]",
            crate::clean::markup(&crate::clean::truncate(&what, 60))
        );
    }
    let mut parts = vec!["pixels".to_string()];
    if let Some(focus) = b.pixel_focus.get() {
        parts.push(crate::clean::markup(&crate::clean::truncate(&focus, 60)));
    }
    parts.push(format!(
        "[dim]{} projection[/]",
        crate::clean::markup(&leave)
    ));
    parts.join(" | ")
}

/// The control of `page` at the document point `x`, `y`: the smallest one
/// there.
pub fn control_at(page: &Page, x: f64, y: f64) -> Option<usize> {
    page.controls
        .iter()
        .enumerate()
        .filter(|(_, c)| !c.disabled && !c.rect.is_empty())
        .filter(|(_, c)| {
            x >= c.rect.x && x < c.rect.right() && y >= c.rect.y && y < c.rect.bottom()
        })
        .min_by(|a, b| {
            (a.1.rect.width * a.1.rect.height)
                .partial_cmp(&(b.1.rect.width * b.1.rect.height))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
        .map(|(i, _)| i)
}

/// A control of the page was used (a hint, a click): the status row says
/// which, and a text field takes the keyboard.
pub(crate) fn used(b: Browser, control: &crate::model::Control) {
    b.page_keys.set(control.role.is_text());
    b.pixel_focus.set(Some(crate::tab::describe(control)));
}

/// A click at the viewport point `x`, `y` (CSS pixels): it goes to the
/// page as a real click; a text field under it takes the keyboard, and
/// the status row says what was clicked.
fn click(b: Browser, x: f64, y: f64) {
    let top = b.screen_at.get_untracked();
    let hit = b.page.with_untracked(|page| {
        let page = page.as_ref()?;
        // A pinned box is at its place on screen, wherever the view is.
        let index = control_at(page, x, y + top).or_else(|| {
            control_at(page, x, y + page.scroll_y).filter(|i| pinned(page, &page.controls[*i].rect))
        })?;
        Some(page.controls[index].clone())
    });
    match hit {
        Some(control) => used(b, &control),
        None => {
            b.page_keys.set(false);
            b.pixel_focus.set(None);
        }
    }
    b.send(Command::Point { x, y });
}

/// The view: the tiles, through the terminal's graphics protocol, with
/// the labels over them; a click and the wheel go to the page, a drag
/// selects text.
pub fn view(b: Browser) -> Node {
    let drawn: RefCell<HashMap<u32, Drawn>> = RefCell::new(HashMap::new());
    leaf(move |console, width, height| {
        let (width, height) = (width as usize, height as usize);
        let pixels = b.pixels.get();
        let metrics = rich_intuituive::cell_pixels().get();
        let cell = metrics
            .map(|(w, h)| CellPixels::new(w.into(), h.into()))
            .unwrap_or_default();
        let mut tiles: Vec<Tile> = b
            .screen_tiles
            .get()
            .into_iter()
            .filter(|t| t.col + t.cols <= width && t.row + t.rows <= height)
            .map(|mut tile| {
                tile.picture = b.presentation.picture(&tile.picture);
                tile
            })
            .collect();
        tiles.sort_by_key(|t| (t.row, t.col));
        let view = ImageView::new().pixels(pixels).fit(ImageFit::Stretch);
        let mut drawn = drawn.borrow_mut();
        drawn.retain(|id, _| tiles.iter().any(|t| t.picture.id() == *id));
        let mut rows: Vec<Vec<Segment>> = vec![Vec::new(); height];
        let mut filled = vec![0usize; height];
        for tile in &tiles {
            let picture = &tile.picture;
            let fresh = drawn
                .get(&picture.id())
                .is_none_or(|(version, cells, was, color, _)| {
                    *version != picture.version()
                        || *cells != (tile.cols, tile.rows)
                        || *was != metrics
                        || *color != console.color_system()
                });
            if fresh {
                let lines = picture.lines_with_metrics(
                    console,
                    view,
                    tile.cols as u16,
                    tile.rows as u16,
                    cell,
                );
                drawn.insert(
                    picture.id(),
                    (
                        picture.version(),
                        (tile.cols, tile.rows),
                        metrics,
                        console.color_system(),
                        lines,
                    ),
                );
            }
            let (_, _, _, _, lines) = &drawn[&picture.id()];
            for (k, line) in lines.iter().enumerate().take(tile.rows) {
                let row = tile.row + k;
                if filled[row] < tile.col {
                    rows[row].push(Segment::new(" ".repeat(tile.col - filled[row]), None));
                }
                rows[row].extend(line.iter().cloned());
                filled[row] = tile.col + tile.cols;
            }
        }
        // The labels, over the pixels: each takes the cells it needs.
        let top = b.screen_at.get();
        let hints = b.hints.get();
        let find = b.find.get();
        let find_at = b.find_at.get();
        let marks = Marks {
            hints: hints.as_ref(),
            find: find.as_deref().map(|q| (q, find_at)),
            selection: b.selection.get(),
        };
        let over = b.page.with(|page| {
            page.as_ref()
                .map(|page| labels(page, &marks, top, width, height))
                .unwrap_or_default()
        });
        for label in over {
            let Some(row) = rows.get_mut(label.row) else {
                continue;
            };
            let text = crate::clean::truncate(&label.text, width.saturating_sub(label.column));
            let cells = cell_len(&text);
            if cells == 0 {
                continue;
            }
            if filled[label.row] < width {
                row.push(Segment::new(" ".repeat(width - filled[label.row]), None));
                filled[label.row] = width;
            }
            let mut next = columns(row, 0, label.column);
            next.push(Segment::new(text, Style::parse(label.style).ok()));
            next.extend(columns(row, label.column + cells, width));
            *row = next;
        }
        rows
    })
    .on_mouse(move |cx, mouse| {
        let (column, row) = mouse.precise();
        let (x, y) = point(column, row);
        let top = b.screen_at.get_untracked();
        match mouse.kind {
            MouseKind::Down(Button::Left) => {
                b.selection.set(Some(Selection {
                    from: (x, y + top),
                    to: (x, y + top),
                    moved: false,
                }));
                true
            }
            MouseKind::Drag(Button::Left) => {
                if let Some(mut selection) = b.selection.get_untracked() {
                    selection.to = (x, y + top);
                    selection.moved |= (selection.to.0 - selection.from.0).abs()
                        >= f64::from(CELL.0)
                        || (selection.to.1 - selection.from.1).abs() >= f64::from(CELL.1);
                    b.selection.set(Some(selection));
                }
                true
            }
            MouseKind::Up(Button::Left) => {
                match b.selection.get_untracked() {
                    Some(selection) if selection.moved => {
                        let text = b.page.with_untracked(|p| {
                            p.as_ref()
                                .map(|p| selected_text(p, &selection))
                                .unwrap_or_default()
                        });
                        if text.is_empty() {
                            b.selection.set(None);
                            b.say("No text there to select.");
                        } else {
                            let lines = text.lines().count();
                            cx.copy(text);
                            b.say(format!(
                                "copied {lines} line{} of the page's text · Esc clears",
                                if lines == 1 { "" } else { "s" }
                            ));
                        }
                    }
                    _ => {
                        b.selection.set(None);
                        click(b, x, y);
                    }
                }
                true
            }
            MouseKind::ScrollDown => {
                scroll_by(b, LINE_ROWS);
                true
            }
            MouseKind::ScrollUp => {
                scroll_by(b, -LINE_ROWS);
                true
            }
            _ => false,
        }
    })
    .flex(1)
    .name("pixels")
}

/// The state the browser keeps for the view.
pub fn state() -> Rc<RefCell<Screen>> {
    Rc::new(RefCell::new(Screen::new()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn cut(cols: usize, rows: usize, scroll_y: f64) -> Cut {
        Cut {
            pixels: Pixels::Kitty,
            cols,
            rows,
            cell: CellPixels::DEFAULT,
            scroll_y,
        }
    }

    #[test]
    fn unavailable_hint_names_the_protocols() {
        assert!(NEEDS_GRAPHICS.contains("Unicode placeholders"));
        assert!(NEEDS_GRAPHICS.contains("Sixel") && NEEDS_GRAPHICS.contains("--images"));
    }

    #[test]
    fn a_frame_the_budget_has_no_room_for_is_not_shown_yet() {
        let mut screen = Screen::new();
        let budget = ByteBudget::new(4 << 20);
        let white = Raster::filled(640, 256, [255, 255, 255, 255]);
        let now = Instant::now();
        // 80 x 16 cells in row tiles of 16 cells: five a row.
        assert_eq!(
            screen.take(&white, cut(80, 16, 0.0), &budget, now),
            Some(80)
        );
        // At once again: too soon for the budget's pace.
        assert_eq!(screen.take(&white, cut(80, 16, 0.0), &budget, now), None);
        // Later, the same frame: shown, and nothing changed.
        let later = now + Duration::from_secs(3);
        assert_eq!(
            screen.take(&white, cut(80, 16, 0.0), &budget, later),
            Some(0)
        );
        assert_eq!(screen.stats.frames, 2);
    }

    #[test]
    fn a_scroll_by_rows_sends_only_the_rows_that_came_into_view() {
        let mut screen = Screen::new();
        let budget = ByteBudget::new(64 << 20);
        // A document whose every row differs; the view is 32 x 8 cells.
        let page = |top: u32| {
            Raster::from_fn(256, 128, move |x, y| {
                let row = top + y / 16;
                [(row * 7) as u8, (x / 8) as u8, (row * 3) as u8, 255]
            })
        };
        let now = Instant::now();
        assert_eq!(
            screen.take(&page(0), cut(32, 8, 0.0), &budget, now),
            Some(16)
        );
        // Three rows down (54 CSS pixels): three rows of two tiles each.
        let later = now + Duration::from_secs(1);
        assert_eq!(
            screen.take(&page(3), cut(32, 8, 54.0), &budget, later),
            Some(6)
        );
        // With Sixel the same scroll draws every tile again.
        let mut sixel = Screen::new();
        let as_sixel = |scroll_y| Cut {
            pixels: Pixels::Sixel,
            ..cut(32, 8, scroll_y)
        };
        assert_eq!(sixel.take(&page(0), as_sixel(0.0), &budget, now), Some(8));
        assert_eq!(
            sixel.take(&page(3), as_sixel(54.0), &budget, later),
            Some(8)
        );
    }

    #[test]
    fn rejected_frame_does_not_convert_and_invalid_frame_is_not_sent() {
        let mut screen = Screen::new();
        let budget = ByteBudget::new(4 << 20);
        let now = Instant::now();
        let calls = std::cell::Cell::new(0);
        let convert = || {
            calls.set(calls.get() + 1);
            Some(Raster::filled(64, 64, [255; 4]))
        };
        let c = cut(8, 4, 0.0);
        assert!(screen.take_lazy(c, &budget, now, convert).is_some());
        assert!(screen.take_lazy(c, &budget, now, convert).is_none());
        assert_eq!(calls.get(), 1);
        assert_eq!(screen.stats.frames, 1);
        let later = now + Duration::from_secs(3);
        assert!(screen.take_lazy(c, &budget, later, || None).is_none());
        assert_eq!(screen.stats.frames, 1);
        assert!(screen.take_lazy(c, &budget, later, convert).is_some());
        assert_eq!(calls.get(), 2);
        assert_eq!(screen.stats.frames, 2);
    }

    #[test]
    fn keys_with_ctrl_or_alt_and_the_f_keys_stay_noctilucas() {
        let key = |name: &str| Key::parse(name).unwrap();
        assert!(passes(key("a")) && passes(key("enter")) && passes(key("shift+tab")));
        assert!(!passes(key("ctrl+q")) && !passes(key("alt+x")) && !passes(key("f1")));
        assert_eq!(point(2.5, 1.0), (2.5 * CELL.0 as f64, CELL.1 as f64));
    }

    #[test]
    fn the_first_view_is_pixels_only_where_a_scroll_is_cheap() {
        assert!(is_default(Pixels::Kitty));
        assert!(!is_default(Pixels::Sixel) && !is_default(Pixels::Iterm));
        assert!(!is_default(Pixels::Cells));
    }

    #[test]
    fn text_wraps_at_spaces_and_cuts_a_word_wider_than_the_line() {
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("abcdefghij k", 4), ["abcd", "efgh", "ij k"]);
        assert_eq!(wrap("a\nb", 4), ["a", "b"]);
    }

    #[test]
    fn a_frame_between_two_rows_names_its_row_and_phase() {
        assert_eq!(cut(8, 4, 0.0).row(), (0, 0));
        assert_eq!(cut(8, 4, 54.0).row(), (3, 0));
        assert_eq!(cut(8, 4, 61.0).row(), (3, 7));
    }
}
